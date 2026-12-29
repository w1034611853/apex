use image::{RgbImage, imageops};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io,
    sync::{Arc, Mutex, OnceLock},
};
use tract_onnx::prelude::*;

const MODEL_BYTES: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/ppocr_v5_mobile_det.packed.bin"));
const PACKED_MODEL_SIZE: usize = 1_372_481;
const PACKED_SHA256: [u8; 32] = [
    0xdc, 0x91, 0x8b, 0x8f, 0x54, 0xa6, 0x6f, 0xc3, 0x75, 0x96, 0x5c, 0xef, 0xa9, 0x5c, 0xb1, 0x06,
    0xec, 0x8d, 0x67, 0x59, 0xb4, 0xa8, 0x9c, 0x2e, 0xaf, 0x22, 0x42, 0xad, 0xfe, 0xc7, 0x9a, 0x9f,
];
const PACKED_TENSORS: usize = 46;
const BUCKETS: [(usize, usize); 3] = [(320, 96), (640, 256), (640, 384)];
const BINARIZE_THRESHOLD: f32 = 0.3;
const BOX_THRESHOLD: f32 = 0.5;
const UNCLIP_RATIO: f32 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextBox {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub confidence: f32,
}

struct Engine {
    proto: tract_onnx::pb::ModelProto,
    plans: Mutex<BTreeMap<(usize, usize), Arc<TypedSimplePlan>>>,
}

#[derive(Clone, Copy)]
struct Geometry {
    bucket: (usize, usize),
    resized: (usize, usize),
    scale: f32,
}

impl Engine {
    fn load() -> Result<Self, String> {
        if MODEL_BYTES.len() != PACKED_MODEL_SIZE {
            return Err("embedded PP-OCRv5 detector has an unexpected length".into());
        }
        if Sha256::digest(MODEL_BYTES)[..] != PACKED_SHA256[..] {
            return Err("embedded PP-OCRv5 detector failed SHA-256 validation".into());
        }
        Ok(Self {
            proto: crate::ppocr::unpack(MODEL_BYTES, PACKED_TENSORS)?,
            plans: Mutex::new(BTreeMap::new()),
        })
    }

    fn detect(&self, img: &RgbImage, max_height: usize) -> io::Result<Vec<TextBox>> {
        if img.width() == 0 || img.height() == 0 {
            return Ok(Vec::new());
        }
        let geometry = geometry(img, max_height);
        let (bucket_w, bucket_h) = geometry.bucket;
        let (resized_w, resized_h) = geometry.resized;
        let resized = imageops::resize(img, resized_w as u32, resized_h as u32, imageops::Triangle);
        let plane = bucket_w * bucket_h;
        let mut input = vec![0.0f32; 3 * plane];
        let mean = [0.485f32, 0.456, 0.406];
        let std = [0.229f32, 0.224, 0.225];
        for y in 0..resized_h {
            for x in 0..resized_w {
                let pixel = resized.get_pixel(x as u32, y as u32).0;
                let offset = y * bucket_w + x;
                for channel in 0..3 {
                    input[channel * plane + offset] =
                        (pixel[channel] as f32 / 255.0 - mean[channel]) / std[channel];
                }
            }
        }
        let tensor = Tensor::from_shape(&[1, 3, bucket_h, bucket_w], &input)
            .map_err(io::Error::other)?
            .into_tvalue();
        let mut plans = self
            .plans
            .lock()
            .map_err(|_| io::Error::other("detector plan lock"))?;
        if !plans.contains_key(&geometry.bucket) {
            let model = tract_onnx::onnx()
                .with_ignore_value_info(true)
                .with_ignore_output_shapes(true)
                .model_for_proto_model(&self.proto)
                .and_then(|model| {
                    model.with_input_fact(0, f32::fact([1, 3, bucket_h, bucket_w]).into())
                })
                .and_then(|model| model.into_optimized())
                .and_then(|model| model.into_runnable())
                .map_err(io::Error::other)?;
            plans.insert(geometry.bucket, model);
        }
        let plan = plans
            .get(&geometry.bucket)
            .ok_or_else(|| io::Error::other("missing detector plan"))?
            .clone();
        drop(plans);
        let output = plan.run(tvec!(tensor)).map_err(io::Error::other)?;
        if output.len() != 1 {
            return Err(io::Error::other(
                "PP-OCRv5 detector returned an unexpected output count",
            ));
        }
        let plain = output[0].try_as_plain_ram().map_err(io::Error::other)?;
        let values = plain.as_slice::<f32>().map_err(io::Error::other)?;
        if plain.shape() != [1, 1, bucket_h, bucket_w]
            || !values.iter().all(|value| value.is_finite())
        {
            return Err(io::Error::other(format!(
                "PP-OCRv5 detector returned invalid shape {:?}, expected [1, 1, {bucket_h}, {bucket_w}]",
                plain.shape()
            )));
        }
        Ok(postprocess(values, img.dimensions(), geometry))
    }
}

fn engine() -> io::Result<&'static Engine> {
    static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();
    match ENGINE.get_or_init(|| {
        if MODEL_BYTES.is_empty() {
            Err("embedded PP-OCRv5 detector is absent".into())
        } else {
            Engine::load()
        }
    }) {
        Ok(engine) => Ok(engine),
        Err(error) => Err(io::Error::other(error.clone())),
    }
}

pub fn available() -> bool {
    !MODEL_BYTES.is_empty() && engine().is_ok()
}

pub(crate) fn detect(img: &RgbImage, max_height: usize) -> io::Result<Vec<TextBox>> {
    engine()?.detect(img, max_height)
}

fn geometry(img: &RgbImage, max_height: usize) -> Geometry {
    let (width, height) = img.dimensions();
    let bucket = BUCKETS
        .into_iter()
        .filter(|(_, bucket_h)| *bucket_h <= max_height)
        .find(|(bucket_w, bucket_h)| width <= *bucket_w as u32 && height <= *bucket_h as u32)
        .or_else(|| {
            BUCKETS
                .into_iter()
                .filter(|(_, bucket_h)| *bucket_h <= max_height)
                .last()
        })
        .unwrap_or(BUCKETS[0]);
    let scale = (bucket.0 as f32 / width as f32).min(bucket.1 as f32 / height as f32);
    let resized = (
        ((width as f32 * scale).round() as usize).clamp(1, bucket.0),
        ((height as f32 * scale).round() as usize).clamp(1, bucket.1),
    );
    Geometry {
        bucket,
        resized,
        scale,
    }
}

fn postprocess(values: &[f32], original: (u32, u32), geometry: Geometry) -> Vec<TextBox> {
    let (bucket_w, _) = geometry.bucket;
    let (width, height) = geometry.resized;
    let mut visited = vec![false; width * height];
    let mut boxes = Vec::new();
    for start in 0..width * height {
        let (start_x, start_y) = (start % width, start / width);
        if visited[start] || values[start_y * bucket_w + start_x] < BINARIZE_THRESHOLD {
            continue;
        }
        visited[start] = true;
        let mut stack = vec![start];
        let mut count = 0usize;
        let mut confidence = 0.0f32;
        let (mut left, mut right) = (width, 0usize);
        let (mut top, mut bottom) = (height, 0usize);
        while let Some(index) = stack.pop() {
            let (x, y) = (index % width, index / width);
            count += 1;
            confidence += values[y * bucket_w + x];
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
            for dy in -1isize..=1 {
                for dx in -1isize..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let (nx, ny) = (x as isize + dx, y as isize + dy);
                    if nx < 0 || ny < 0 || nx >= width as isize || ny >= height as isize {
                        continue;
                    }
                    let next = ny as usize * width + nx as usize;
                    if !visited[next]
                        && values[ny as usize * bucket_w + nx as usize] >= BINARIZE_THRESHOLD
                    {
                        visited[next] = true;
                        stack.push(next);
                    }
                }
            }
        }
        let box_width = right - left + 1;
        let box_height = bottom - top + 1;
        confidence /= count as f32;
        if count < 6 || box_width.max(box_height) < 4 || confidence < BOX_THRESHOLD {
            continue;
        }
        let area = (box_width * box_height) as f32;
        let perimeter = 2.0 * (box_width + box_height) as f32;
        let delta = area * UNCLIP_RATIO / perimeter;
        let x = (left as f32 - delta).max(0.0) / geometry.scale;
        let y = (top as f32 - delta).max(0.0) / geometry.scale;
        let right = ((right + 1) as f32 + delta).min(width as f32) / geometry.scale;
        let bottom = ((bottom + 1) as f32 + delta).min(height as f32) / geometry.scale;
        let x = (x.floor() as u32).min(original.0);
        let y = (y.floor() as u32).min(original.1);
        let right = (right.ceil() as u32).min(original.0);
        let bottom = (bottom.ceil() as u32).min(original.1);
        if right > x && bottom > y {
            boxes.push(TextBox {
                x,
                y,
                width: right - x,
                height: bottom - y,
                confidence,
            });
        }
    }
    sort_reading_order(&mut boxes);
    boxes
}

fn sort_reading_order(boxes: &mut [TextBox]) {
    boxes.sort_by(|a, b| a.y.cmp(&b.y).then_with(|| a.x.cmp(&b.x)));
    let mut rows: Vec<Vec<TextBox>> = Vec::new();
    for item in boxes.iter().copied() {
        let center = item.y as f32 + item.height as f32 / 2.0;
        let row = rows.last_mut().filter(|row| {
            let row_center = row
                .iter()
                .map(|item| item.y as f32 + item.height as f32 / 2.0)
                .sum::<f32>()
                / row.len() as f32;
            let row_height = row.iter().map(|item| item.height).max().unwrap_or(1);
            (center - row_center).abs() <= row_height.max(item.height) as f32 * 0.6
        });
        if let Some(row) = row {
            row.push(item);
        } else {
            rows.push(vec![item]);
        }
    }
    let mut index = 0;
    for mut row in rows {
        row.sort_by_key(|item| item.x);
        for item in row {
            boxes[index] = item;
            index += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probability_components_filter_noise_and_use_reading_order() {
        let geometry = Geometry {
            bucket: (64, 32),
            resized: (64, 32),
            scale: 1.0,
        };
        let mut values = vec![0.0f32; 64 * 32];
        for y in 12..20 {
            for x in 30..42 {
                values[y * 64 + x] = 0.8;
            }
        }
        for y in 4..10 {
            for x in 4..20 {
                values[y * 64 + x] = 0.9;
            }
        }
        values[64 + 1] = 0.99;
        for y in 24..28 {
            for x in 4..12 {
                values[y * 64 + x] = 0.4;
            }
        }
        let boxes = postprocess(&values, (64, 32), geometry);
        assert_eq!(boxes.len(), 2);
        assert!(boxes[0].x < boxes[1].x);
        assert!(boxes[0].y < boxes[1].y);
        assert!(boxes.iter().all(|item| item.confidence >= 0.5));
    }

    #[test]
    fn detector_plan_cache_is_safe_for_concurrent_use() {
        if !available() {
            return;
        }
        let image = RgbImage::new(32, 16);
        std::thread::scope(|scope| {
            let mut threads = Vec::new();
            for _ in 0..4 {
                threads.push(scope.spawn(|| detect(&image, 96).unwrap()));
            }
            for thread in threads {
                assert!(thread.join().unwrap().is_empty());
            }
        });
        assert!(
            engine()
                .unwrap()
                .plans
                .lock()
                .unwrap()
                .contains_key(&(320, 96))
        );
    }

    #[test]
    fn absent_detector_fails_without_affecting_projection_ocr() {
        if available() {
            return;
        }
        assert!(detect(&RgbImage::new(32, 16), 96).is_err());
    }
}
