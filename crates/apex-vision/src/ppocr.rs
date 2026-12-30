use crate::{ppocr_det, summary_ocr::OcrBox};
use image::{GrayImage, RgbImage, imageops};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::{Arc, Mutex, OnceLock},
};
use tract_onnx::prelude::*;

const MODEL_BYTES: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/ppocr_v5_mobile_rec.packed.bin"));
const PACKED_MODEL_SIZE: usize = 4_509_351;
const PACKED_SHA256: [u8; 32] = [
    0xb5, 0x69, 0x8e, 0x24, 0x31, 0x26, 0x83, 0x70, 0x85, 0x38, 0x46, 0xe1, 0x58, 0x15, 0xcc, 0x2d,
    0xcd, 0x40, 0x93, 0xbc, 0x7b, 0x84, 0x6a, 0x15, 0x5a, 0x68, 0x4d, 0xdf, 0x23, 0xbe, 0xc3, 0x24,
];
const PACKED_TENSORS: usize = 41;
const DICTIONARY_SIZE: usize = 18_385;
const INPUT_HEIGHT: u32 = 48;
const STANDARD_WIDTHS: [usize; 5] = [96, 160, 224, 320, 480];
const MAX_INPUT_WIDTH: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OcrLayout {
    Screen,
    Card,
    LobbyPanel,
    HudStrip,
}

struct Engine {
    proto: tract_onnx::pb::ModelProto,
    dictionary: Vec<String>,
    plans: Mutex<BTreeMap<usize, Arc<TypedSimplePlan>>>,
}

impl Engine {
    fn load() -> Result<Self, String> {
        if MODEL_BYTES.len() != PACKED_MODEL_SIZE {
            return Err("embedded PP-OCRv5 model has an unexpected length".into());
        }
        if Sha256::digest(MODEL_BYTES)[..] != PACKED_SHA256[..] {
            return Err("embedded PP-OCRv5 model failed SHA-256 validation".into());
        }
        let proto = unpack(MODEL_BYTES, PACKED_TENSORS)?;
        let metadata = proto
            .metadata_props
            .iter()
            .find(|property| property.key == "character")
            .ok_or("PP-OCRv5 model has no character dictionary")?;
        let mut dictionary = Vec::with_capacity(DICTIONARY_SIZE);
        dictionary.push(String::new());
        dictionary.extend(metadata.value.lines().map(str::to_owned));
        dictionary.push(" ".into());
        if dictionary.len() != DICTIONARY_SIZE {
            return Err(format!(
                "PP-OCRv5 dictionary has {} entries, expected {DICTIONARY_SIZE}",
                dictionary.len()
            ));
        }
        Ok(Self {
            proto,
            dictionary,
            plans: Mutex::new(BTreeMap::new()),
        })
    }

    fn recognize(&self, img: &RgbImage) -> io::Result<(String, f32, f32)> {
        if img.width() == 0 || img.height() == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "empty OCR image",
            ));
        }
        let scaled_width = (img.width() as u64 * INPUT_HEIGHT as u64)
            .div_ceil(img.height() as u64)
            .min(MAX_INPUT_WIDTH as u64 + 1) as usize;
        if scaled_width > MAX_INPUT_WIDTH {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "OCR line exceeds the validated input width; split it at whitespace",
            ));
        }
        let bucket = STANDARD_WIDTHS
            .into_iter()
            .find(|width| *width >= scaled_width)
            .unwrap_or_else(|| scaled_width.div_ceil(32) * 32);
        let resized = imageops::resize(img, scaled_width as u32, INPUT_HEIGHT, imageops::Triangle);
        let mut input = vec![0.0f32; 3 * INPUT_HEIGHT as usize * bucket];
        let plane = INPUT_HEIGHT as usize * bucket;
        for y in 0..INPUT_HEIGHT {
            for x in 0..scaled_width {
                let [r, g, b] = resized.get_pixel(x as u32, y).0;
                let offset = y as usize * bucket + x;
                input[offset] = b as f32 / 127.5 - 1.0;
                input[plane + offset] = g as f32 / 127.5 - 1.0;
                input[plane * 2 + offset] = r as f32 / 127.5 - 1.0;
            }
        }
        let tensor = Tensor::from_shape(&[1, 3, INPUT_HEIGHT as usize, bucket], &input)
            .map_err(io::Error::other)?
            .into_tvalue();
        let mut plans = self
            .plans
            .lock()
            .map_err(|_| io::Error::other("OCR plan lock"))?;
        if !plans.contains_key(&bucket) {
            let model = tract_onnx::onnx()
                .with_ignore_value_info(true)
                .with_ignore_output_shapes(true)
                .model_for_proto_model(&self.proto)
                .and_then(|model| {
                    model
                        .with_input_fact(0, f32::fact([1, 3, INPUT_HEIGHT as usize, bucket]).into())
                })
                .and_then(|model| model.into_optimized())
                .and_then(|model| model.into_runnable())
                .map_err(io::Error::other)?;
            if plans.len() >= 8 {
                let removable = plans
                    .keys()
                    .find(|width| !STANDARD_WIDTHS.contains(width))
                    .copied();
                if let Some(width) = removable {
                    plans.remove(&width);
                }
            }
            if plans.len() < 8 || STANDARD_WIDTHS.contains(&bucket) {
                plans.insert(bucket, model);
            }
        }
        let plan = plans
            .get(&bucket)
            .ok_or_else(|| io::Error::other("missing OCR plan"))?
            .clone();
        drop(plans);
        let output = plan.run(tvec!(tensor)).map_err(io::Error::other)?;
        if output.len() != 1 {
            return Err(io::Error::other(
                "PP-OCRv5 returned an unexpected output count",
            ));
        }
        let plain = output[0].try_as_plain_ram().map_err(io::Error::other)?;
        let values = plain.as_slice::<f32>().map_err(io::Error::other)?;
        if plain.shape() != [1, bucket / 8, DICTIONARY_SIZE]
            || !values.iter().all(|value| value.is_finite())
        {
            return Err(io::Error::other(format!(
                "PP-OCRv5 returned invalid shape {:?}, expected [1, {}, {DICTIONARY_SIZE}]",
                plain.shape(),
                bucket / 8
            )));
        }
        let mut text = String::new();
        let mut confidences = Vec::new();
        let mut previous = 0usize;
        for row in values.chunks_exact(DICTIONARY_SIZE) {
            let (index, confidence) = row
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .ok_or_else(|| io::Error::other("empty CTC output row"))?;
            if index != previous && index != 0 {
                let character: &str = self.dictionary[index].as_str();
                text.push_str(character);
                confidences.push(*confidence);
            }
            previous = index;
        }
        let mean = if confidences.is_empty() {
            0.0
        } else {
            confidences.iter().sum::<f32>() / confidences.len() as f32
        };
        let minimum = if text.is_empty() {
            0.0
        } else {
            confidences.into_iter().fold(1.0f32, f32::min)
        };
        Ok((text, mean, minimum))
    }
}

fn engine() -> io::Result<&'static Engine> {
    static ENGINE: OnceLock<Result<Engine, String>> = OnceLock::new();
    match ENGINE.get_or_init(|| {
        if MODEL_BYTES.is_empty() {
            Err("embedded PP-OCRv5 model is absent".into())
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

#[derive(Clone, Copy, Debug, Default)]
pub struct PpOcrBackend;

struct ScoredBox {
    inner: OcrBox,
    confidence: f32,
}

trait ReadingOutput: Sized {
    fn push_reading(&mut self, inner: OcrBox, confidence: f32);
    fn split_off_readings(&mut self, at: usize) -> Self;
    fn append_readings(&mut self, readings: &mut Self);
    fn len_readings(&self) -> usize;
}

impl ReadingOutput for Vec<OcrBox> {
    fn push_reading(&mut self, inner: OcrBox, _: f32) {
        self.push(inner);
    }
    fn split_off_readings(&mut self, at: usize) -> Self {
        self.split_off(at)
    }
    fn append_readings(&mut self, readings: &mut Self) {
        self.append(readings);
    }
    fn len_readings(&self) -> usize {
        self.len()
    }
}

impl ReadingOutput for Vec<ScoredBox> {
    fn push_reading(&mut self, inner: OcrBox, confidence: f32) {
        self.push(ScoredBox { inner, confidence });
    }
    fn split_off_readings(&mut self, at: usize) -> Self {
        self.split_off(at)
    }
    fn append_readings(&mut self, readings: &mut Self) {
        self.append(readings);
    }
    fn len_readings(&self) -> usize {
        self.len()
    }
}

fn deduplicate_readings(readings: Vec<ScoredBox>) -> Vec<OcrBox> {
    let normalized = |text: &str| text.split_whitespace().collect::<String>().to_uppercase();
    let overlap = |a: &OcrBox, b: &OcrBox| {
        let width = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
        let height = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
        if width <= 0.0 || height <= 0.0 {
            return false;
        }
        let intersection = width * height;
        intersection / (a.w * a.h).min(b.w * b.h) >= 0.65
            || ((a.x + a.w / 2.0) - (b.x + b.w / 2.0)).abs() < 0.015
                && ((a.y + a.h / 2.0) - (b.y + b.h / 2.0)).abs() < 0.010
    };
    let mut kept: Vec<ScoredBox> = Vec::new();
    for reading in readings {
        if let Some(old) = kept.iter_mut().find(|old| {
            overlap(&old.inner, &reading.inner)
                && (normalized(&old.inner.text) == normalized(&reading.inner.text)
                    || reading.confidence > 0.0 && old.confidence > 0.0)
        }) {
            if reading.confidence > old.confidence {
                *old = reading;
            }
        } else {
            kept.push(reading);
        }
    }
    kept.into_iter().map(|reading| reading.inner).collect()
}

fn reference_rect(img: &RgbImage, roi: [f32; 4]) -> Option<(u32, u32, u32, u32)> {
    let scale = img.height() as f32 / 1080.0;
    let center = img.width() as f32 / 2.0;
    let left = (center + (roi[0] - 960.0) * scale).round();
    let top = (roi[1] * scale).round();
    let right = (center + (roi[0] + roi[2] - 960.0) * scale).round();
    let bottom = ((roi[1] + roi[3]) * scale).round();
    if left < 0.0
        || top < 0.0
        || right > img.width() as f32
        || bottom > img.height() as f32
        || right <= left
        || bottom <= top
    {
        return None;
    }
    Some((
        left as u32,
        top as u32,
        (right - left) as u32,
        (bottom - top) as u32,
    ))
}

impl PpOcrBackend {
    pub fn recognize(&self, img: &RgbImage) -> io::Result<(String, f32, f32)> {
        engine()?.recognize(img)
    }

    pub fn detect_boxes(&self, img: &RgbImage) -> io::Result<Vec<ppocr_det::TextBox>> {
        ppocr_det::detect(img, 384)
    }

    fn read_detected(
        &self,
        img: &RgbImage,
    ) -> io::Result<Vec<(ppocr_det::TextBox, String, f32, f32)>> {
        let mut readings = Vec::new();
        for item in ppocr_det::detect(img, 256)? {
            if item.width == 0 || item.height == 0 {
                continue;
            }
            let crop = imageops::crop_imm(img, item.x, item.y, item.width, item.height).to_image();
            let Ok((text, mean, minimum)) = self.recognize(&crop) else {
                continue;
            };
            let text = text.trim().to_owned();
            if !text.is_empty() && mean >= 0.20 {
                readings.push((item, text, mean, minimum));
            }
        }
        Ok(readings)
    }

    pub fn recognize_layout(&self, img: &RgbImage, layout: OcrLayout) -> io::Result<Vec<OcrBox>> {
        if !available() {
            return Err(io::Error::other("embedded PP-OCRv5 model is absent"));
        }
        let (w, h) = img.dimensions();
        if w == 0 || h == 0 {
            return Ok(Vec::new());
        }
        let rect = |x: f32, y: f32, rw: f32, rh: f32| {
            (
                (x * w as f32) as u32,
                (y * h as f32) as u32,
                (rw * w as f32).ceil().min(w as f32) as u32,
                (rh * h as f32).ceil().min(h as f32) as u32,
            )
        };
        let regions = match layout {
            OcrLayout::Card | OcrLayout::LobbyPanel | OcrLayout::HudStrip => {
                vec![(0, 0, w, h)]
            }
            OcrLayout::Screen => vec![
                rect(0.28, 0.0, 0.44, 0.14),
                rect(0.34, 0.14, 0.32, 0.28),
                rect(0.02, 0.14, 0.60, 0.45),
                rect(0.015, 0.565, 0.30, 0.065),
                rect(0.35, 0.565, 0.30, 0.065),
                rect(0.68, 0.565, 0.30, 0.065),
            ],
        };
        let mut readings = Vec::new();
        for (x, y, width, height) in regions {
            if x >= w || y >= h {
                continue;
            }
            let width = width.min(w - x);
            let height = height.min(h - y);
            if width < 2 || height < 3 {
                continue;
            }
            let region = imageops::crop_imm(img, x, y, width, height).to_image();
            if y >= h / 2 {
                readings.retain(|old: &ScoredBox| {
                    let cx = (old.inner.x + old.inner.w / 2.0) * w as f32;
                    let cy = (old.inner.y + old.inner.h / 2.0) * h as f32;
                    !(x..x + width).contains(&(cx as u32))
                        || !(y..y + height).contains(&(cy as u32))
                });
            }
            self.recognize_region_scored(&region, (x, y), img.dimensions(), &mut readings)?;
        }
        let mut boxes = deduplicate_readings(readings);
        if layout == OcrLayout::Screen {
            for (roi, signed) in [
                ([842.0, 210.0, 108.0, 34.0], true),
                ([845.0, 294.0, 100.0, 23.0], false),
            ] {
                if let Some(item) = self.recognize_ranked_amount(img, roi, signed)? {
                    boxes.retain(|old| {
                        old.x + old.w <= item.x
                            || item.x + item.w <= old.x
                            || old.y + old.h <= item.y
                            || item.y + item.h <= old.y
                    });
                    boxes.push(item);
                }
            }
            crate::summary_ocr::reference_boxes(&mut boxes, img.dimensions());
            let ranked = crate::summary_ocr::ranked_progress(&boxes);
            let incomplete_next_tier = ranked
                && boxes.iter().any(|target| {
                    target.x > 0.48
                        && (0.32..0.44).contains(&target.y)
                        && apex_rank::major(&target.text).is_some()
                        && !boxes.iter().any(|item| {
                            (item.y - target.y).abs() < 0.016
                                && apex_rank::division(&item.text).is_some()
                        })
                });
            if incomplete_next_tier {
                if let Some((x, y, width, height)) =
                    reference_rect(img, [1040.0, 380.0, 260.0, 60.0])
                {
                    let crop = imageops::crop_imm(img, x, y, width, height).to_image();
                    boxes.retain(|old| old.x <= 0.48 || !(0.32..0.44).contains(&old.y));
                    let start = boxes.len();
                    let detected = self.read_detected(&crop).unwrap_or_default();
                    for (item, mut text, _, _) in detected {
                        if apex_rank::major(&text).is_some() && apex_rank::division(&text).is_none()
                        {
                            let margin = 8;
                            let left = item.x.saturating_sub(margin);
                            let top = item.y.saturating_sub(margin);
                            let right = (item.x + item.width + margin).min(crop.width());
                            let bottom = (item.y + item.height + margin).min(crop.height());
                            let expanded =
                                imageops::crop_imm(&crop, left, top, right - left, bottom - top)
                                    .to_image();
                            if let Ok((candidate, _, _)) = self.recognize(&expanded)
                                && (apex_rank::division(&candidate).is_some()
                                    || candidate.trim_end().ends_with('川'))
                            {
                                text = candidate;
                            }
                        }
                        boxes.push(OcrBox::normalized(
                            text,
                            [
                                (x + item.x) as f32,
                                (y + item.y) as f32,
                                item.width as f32,
                                item.height as f32,
                            ],
                            img.dimensions(),
                        ));
                    }
                    crate::summary_ocr::reference_boxes(&mut boxes[start..], img.dimensions());
                }
            } else if !ranked {
                let start = boxes.len();
                self.recognize_summary_cards(img, &mut boxes)?;
                crate::summary_ocr::reference_boxes(&mut boxes[start..], img.dimensions());
            }
        }
        boxes.sort_by(|a, b| {
            a.y.total_cmp(&b.y)
                .then_with(|| a.x.total_cmp(&b.x))
                .then_with(|| a.text.cmp(&b.text))
        });
        boxes.dedup_by(|a, b| {
            let duplicate = a.text == b.text
                && (a.x - b.x).abs() < 0.01
                && (a.y - b.y).abs() < 0.01
                && (a.w - b.w).abs() < 0.04
                && (a.h - b.h).abs() < 0.02;
            if duplicate && b.text.is_empty() {
                a.text = std::mem::take(&mut b.text);
            }
            duplicate
        });
        Ok(boxes)
    }

    fn read_candidate(&self, img: &RgbImage) -> io::Result<(String, f32)> {
        let rgb = self.recognize(img)?;
        if rgb.1 >= 0.80 {
            return Ok((rgb.0, rgb.1));
        }
        let gray = imageops::grayscale(img);
        let mask = GrayImage::from_fn(img.width(), img.height(), |x, y| {
            image::Luma([if gray.get_pixel(x, y)[0] > 100 {
                0
            } else {
                255
            }])
        });
        let masked = self.recognize(&image::DynamicImage::ImageLuma8(mask).into_rgb8())?;
        let mut best = if masked.1 > rgb.1 {
            (masked.0, masked.1)
        } else {
            (rgb.0, rgb.1)
        };
        if best.0.trim().is_empty() || best.1 < 0.45 {
            if let Ok(readings) = self.read_detected(img) {
                let count = readings.len();
                if count > 0 {
                    let confidence = readings.iter().map(|item| item.2).sum::<f32>() / count as f32;
                    let text = readings
                        .into_iter()
                        .map(|item| item.1)
                        .collect::<Vec<_>>()
                        .join(" ");
                    if confidence > best.1 {
                        best = (text, confidence);
                    }
                }
            }
        }
        Ok(best)
    }

    fn recognize_summary_cards(&self, img: &RgbImage, output: &mut Vec<OcrBox>) -> io::Result<()> {
        for left in [225.0, 755.0, 1285.0] {
            if let Some(rect) = reference_rect(img, [left, 325.0, 185.0, 36.0]) {
                let (x, y, width, height) = rect;
                let crop = imageops::crop_imm(img, x, y, width, height).to_image();
                let (text, mean) = self.read_candidate(&crop)?;
                let text = text.trim().to_owned();
                if !text.is_empty() && text.chars().count() <= 40 && mean >= 0.20 {
                    output.push(OcrBox::normalized(
                        text,
                        [x as f32, y as f32, width as f32, height as f32],
                        img.dimensions(),
                    ));
                }
            }
            for (label, label_y, value_y, kind) in [
                ("击杀 / 助攻 / 击倒", 404.0, 424.0, 0),
                ("造成伤害", 464.0, 487.0, 1),
                ("生存时间", 527.0, 550.0, 2),
            ] {
                let Some((x, y, width, height)) = reference_rect(img, [left, value_y, 140.0, 34.0])
                else {
                    continue;
                };
                let crop = imageops::crop_imm(img, x, y, width, height).to_image();
                let (text, mean) = self.read_candidate(&crop)?;
                let text = text.trim().to_owned();
                let valid = mean >= 0.30
                    && match kind {
                        0 => crate::summary_ocr::card_counts(&text).is_some(),
                        1 => crate::summary_ocr::card_damage(&text).is_some(),
                        _ => crate::summary_ocr::card_time(&text).is_some(),
                    };
                if !valid {
                    continue;
                }
                output.push(OcrBox::normalized(
                    text,
                    [x as f32, y as f32, width as f32, height as f32],
                    img.dimensions(),
                ));
                if let Some((lx, ly, lw, lh)) = reference_rect(img, [left, label_y, 175.0, 24.0]) {
                    output.push(OcrBox::normalized(
                        label.into(),
                        [lx as f32, ly as f32, lw as f32, lh as f32],
                        img.dimensions(),
                    ));
                }
            }
        }
        Ok(())
    }

    fn read_ranked_crop(&self, crop: &RgbImage, signed: bool) -> Option<String> {
        let gray = imageops::grayscale(crop);
        let read = |threshold: u8| {
            let mask = GrayImage::from_fn(crop.width(), crop.height(), |x, y| {
                image::Luma([if gray.get_pixel(x, y)[0] > threshold {
                    0
                } else {
                    255
                }])
            });
            self.recognize(&image::DynamicImage::ImageLuma8(mask).into_rgb8())
                .ok()
                .map(|result| result.0.trim().replace([' ', ',', '，'], ""))
                .filter(|text| {
                    if signed {
                        let number = text.replace(['−', '＋', '－'], "");
                        (text.starts_with('+') || text.starts_with('-') || text.starts_with('−'))
                            && number
                                .parse::<i64>()
                                .is_ok_and(|value| (-150..=1000).contains(&value))
                    } else {
                        let uppercase = text.to_ascii_uppercase();
                        let digits = uppercase.trim_end_matches("RP");
                        !digits.is_empty()
                            && digits.len() <= 6
                            && digits.bytes().all(|byte| byte.is_ascii_digit())
                    }
                })
        };
        let text = read(140)?;
        (read(180).as_deref() == Some(text.as_str())).then_some(text)
    }

    fn recognize_ranked_amount(
        &self,
        img: &RgbImage,
        roi: [f32; 4],
        signed: bool,
    ) -> io::Result<Option<OcrBox>> {
        let Some((x, y, width, height)) = reference_rect(img, roi) else {
            return Ok(None);
        };
        let crop = imageops::crop_imm(img, x, y, width, height).to_image();
        if let Some(text) = self.read_ranked_crop(&crop, signed) {
            return Ok(Some(OcrBox::normalized(
                text,
                [x as f32, y as f32, width as f32, height as f32],
                img.dimensions(),
            )));
        }
        let margin_x = width / 5 + 2;
        let margin_y = height / 3 + 2;
        let expanded_x = x.saturating_sub(margin_x);
        let expanded_y = y.saturating_sub(margin_y);
        let expanded_right = (x + width + margin_x).min(img.width());
        let expanded_bottom = (y + height + margin_y).min(img.height());
        let expanded = imageops::crop_imm(
            img,
            expanded_x,
            expanded_y,
            expanded_right - expanded_x,
            expanded_bottom - expanded_y,
        )
        .to_image();
        let Ok(detected) = ppocr_det::detect(&expanded, 256) else {
            return Ok(None);
        };
        for item in detected {
            let crop =
                imageops::crop_imm(&expanded, item.x, item.y, item.width, item.height).to_image();
            if let Some(text) = self.read_ranked_crop(&crop, signed) {
                return Ok(Some(OcrBox::normalized(
                    text,
                    [
                        (expanded_x + item.x) as f32,
                        (expanded_y + item.y) as f32,
                        item.width as f32,
                        item.height as f32,
                    ],
                    img.dimensions(),
                )));
            }
        }
        Ok(None)
    }

    #[cfg(test)]
    fn recognize_region(
        &self,
        img: &RgbImage,
        origin: (u32, u32),
        frame: (u32, u32),
        output: &mut Vec<OcrBox>,
    ) -> io::Result<()> {
        self.recognize_region_inner(img, origin, frame, output)
    }

    fn recognize_region_scored(
        &self,
        img: &RgbImage,
        origin: (u32, u32),
        frame: (u32, u32),
        output: &mut Vec<ScoredBox>,
    ) -> io::Result<()> {
        self.recognize_region_inner(img, origin, frame, output)
    }

    fn recognize_region_inner<T: ReadingOutput>(
        &self,
        img: &RgbImage,
        origin: (u32, u32),
        frame: (u32, u32),
        output: &mut T,
    ) -> io::Result<()> {
        let start = output.len_readings();
        let mut needs_detection = false;
        let rows = projection_runs(img, true);
        for (top, bottom) in rows {
            let line_height = bottom - top;
            if line_height < 3 || line_height > img.height() / 2 + 2 {
                continue;
            }
            let columns = projection_runs(
                &imageops::crop_imm(img, 0, top, img.width(), line_height).to_image(),
                false,
            );
            let column_count = columns.len();
            for (left, right) in columns {
                if right <= left + 1 {
                    needs_detection = true;
                    continue;
                }
                if column_count == 1 && right - left > line_height.saturating_mul(24) {
                    needs_detection = true;
                }
                let margin = (line_height / 8).clamp(1, 4);
                let x = left.saturating_sub(margin);
                let y = top.saturating_sub(margin);
                let right = (right + margin).min(img.width());
                let bottom = (bottom + margin).min(img.height());
                if right <= x
                    || bottom <= y
                    || (right - x) as u64 * INPUT_HEIGHT as u64
                        > MAX_INPUT_WIDTH as u64 * (bottom - y) as u64
                {
                    continue;
                }
                let crop = imageops::crop_imm(img, x, y, right - x, bottom - y).to_image();
                let (text, mean, minimum) = self.recognize(&crop)?;
                let text = text.trim().to_owned();
                if text.is_empty() || mean < 0.20 {
                    needs_detection = true;
                    continue;
                }
                if mean < 0.55 || minimum < 0.25 {
                    needs_detection = true;
                }
                let absolute = [
                    (origin.0 + x) as f32,
                    (origin.1 + y) as f32,
                    (right - x) as f32,
                    (bottom - y) as f32,
                ];
                output.push_reading(OcrBox::normalized(text, absolute, frame), mean);
            }
        }
        let mut primary = output.split_off_readings(start);
        if primary.len_readings() == 0 || needs_detection {
            let detected = self.read_detected(img).unwrap_or_default();
            if !detected.is_empty()
                && (primary.len_readings() == 0 || detected.len() >= primary.len_readings())
            {
                for (item, text, mean, _) in detected {
                    output.push_reading(
                        OcrBox::normalized(
                            text,
                            [
                                (origin.0 + item.x) as f32,
                                (origin.1 + item.y) as f32,
                                item.width as f32,
                                item.height as f32,
                            ],
                            frame,
                        ),
                        mean,
                    );
                }
            } else {
                output.append_readings(&mut primary);
            }
        } else {
            output.append_readings(&mut primary);
        }
        Ok(())
    }
}

impl crate::summary_ocr::OcrBackend for PpOcrBackend {
    fn recognize_text(&self, img: &RgbImage) -> io::Result<String> {
        let mut boxes = self.recognize_layout(img, OcrLayout::Screen)?;
        boxes.sort_by(|a, b| a.y.total_cmp(&b.y).then_with(|| a.x.total_cmp(&b.x)));
        Ok(boxes
            .into_iter()
            .map(|item| item.text)
            .collect::<Vec<_>>()
            .join("\n"))
    }

    fn recognize_username(&self, img: &RgbImage) -> io::Result<String> {
        self.recognize(img).map(|result| result.0)
    }

    fn recognize_layout(&self, img: &RgbImage, layout: OcrLayout) -> io::Result<Vec<OcrBox>> {
        PpOcrBackend::recognize_layout(self, img, layout)
    }

    fn read(&self, img: &image::GrayImage) -> io::Result<String> {
        self.recognize(&image::DynamicImage::ImageLuma8(img.clone()).into_rgb8())
            .map(|result| result.0)
    }

    fn full_frame(&self, img: &image::GrayImage) -> io::Result<String> {
        self.recognize_text(&image::DynamicImage::ImageLuma8(img.clone()).into_rgb8())
    }
}

fn projection_runs(img: &RgbImage, horizontal: bool) -> Vec<(u32, u32)> {
    let (major, minor) = if horizontal {
        (img.height(), img.width())
    } else {
        (img.width(), img.height())
    };
    let active = |index: u32| {
        let mut count = 0u32;
        for other in 0..minor {
            let (x, y) = if horizontal {
                (other, index)
            } else {
                (index, other)
            };
            let [r, g, b] = img.get_pixel(x, y).0;
            let high = r.max(g).max(b);
            let low = r.min(g).min(b);
            if low > 105 || high > 145 && high - low > 35 || r > 145 && g > 95 && b < 135 {
                count += 1;
            }
        }
        count >= if horizontal { 2 } else { 1 } && (!horizontal || count * 100 < minor * 72)
    };
    let gap = if horizontal {
        (img.height() / 360).clamp(1, 3)
    } else {
        (img.height() / 3).max(3)
    };
    let mut result = Vec::new();
    let mut index = 0;
    while index < major {
        if !active(index) {
            index += 1;
            continue;
        }
        let start = index;
        let mut last = index;
        index += 1;
        while index < major && index - last <= gap {
            if active(index) {
                last = index;
            }
            index += 1;
        }
        result.push((start, last + 1));
    }
    result
}

fn take_u32(bytes: &mut &[u8], label: &str) -> Result<usize, String> {
    if bytes.len() < 4 {
        return Err(format!("truncated packed model {label}"));
    }
    let (head, tail) = bytes.split_at(4);
    *bytes = tail;
    Ok(u32::from_le_bytes(head.try_into().unwrap()) as usize)
}

pub(crate) fn unpack(
    bytes: &[u8],
    packed_tensors: usize,
) -> Result<tract_onnx::pb::ModelProto, String> {
    let mut cursor = bytes;
    let proto_len = take_u32(&mut cursor, "protobuf length")?;
    let packed_count = take_u32(&mut cursor, "tensor count")?;
    if packed_count != packed_tensors || proto_len == 0 || proto_len > cursor.len() {
        return Err("packed model header is invalid".into());
    }
    let (proto_bytes, mut weights) = cursor.split_at(proto_len);
    let mut model = tract_onnx::onnx()
        .proto_model_for_read(&mut &proto_bytes[..])
        .map_err(|error| format!("invalid packed ONNX protobuf: {error}"))?;
    let graph = model.graph.as_mut().ok_or("packed model has no graph")?;
    let initializer_count = graph.initializer.len();
    let mut tensors: Vec<_> = graph.initializer.iter_mut().collect();
    let mut restored = BTreeSet::new();
    for _ in 0..packed_count {
        let index = take_u32(&mut weights, "tensor index")?;
        let scale_count = take_u32(&mut weights, "scale count")?;
        let quantized_count = take_u32(&mut weights, "quantized length")?;
        if index >= initializer_count || !restored.insert(index) {
            return Err("packed tensor index is out of bounds or duplicated".into());
        }
        let tensor: &mut tract_onnx::pb::TensorProto = tensors[index];
        if tensor.data_type != 1 || !matches!(tensor.dims.len(), 2 | 4) {
            return Err(format!(
                "packed tensor {index} is not an FP32 matrix or convolution"
            ));
        }
        if tensor.dims.iter().any(|dimension| *dimension <= 0) {
            return Err(format!("packed tensor {index} has an invalid shape"));
        }
        let elements = tensor.dims.iter().try_fold(1usize, |total, dimension| {
            total.checked_mul(*dimension as usize)
        });
        let expected_scales = if tensor.dims.len() == 4 {
            tensor.dims[0] as usize
        } else {
            tensor.dims[1] as usize
        };
        if elements != Some(quantized_count)
            || quantized_count < 1024
            || scale_count != expected_scales
            || scale_count == 0
            || quantized_count % scale_count != 0
        {
            return Err(format!("packed tensor {index} has inconsistent lengths"));
        }
        if !tensor.raw_data.is_empty() {
            return Err(format!("packed tensor {index} still contains FP32 data"));
        }
        let scale_bytes = scale_count
            .checked_mul(4)
            .ok_or("packed scale length overflow")?;
        if weights.len() < scale_bytes + quantized_count {
            return Err(format!("packed tensor {index} is truncated"));
        }
        let (scale_data, rest) = weights.split_at(scale_bytes);
        let (quantized, tail) = rest.split_at(quantized_count);
        weights = tail;
        let scales: Vec<f32> = scale_data
            .chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
            .collect();
        if scales
            .iter()
            .any(|scale| !scale.is_finite() || *scale <= 0.0)
        {
            return Err(format!("packed tensor {index} has an invalid scale"));
        }
        let output_len = quantized_count
            .checked_mul(4)
            .ok_or("restored tensor length overflow")?;
        tensor.raw_data.clear();
        tensor.raw_data.reserve(output_len);
        let channels = quantized_count / scale_count;
        for (position, value) in quantized.iter().enumerate() {
            let channel = if tensor.dims.len() == 4 {
                position / channels
            } else {
                position % scale_count
            };
            let restored = *value as i8 as f32 * scales[channel];
            tensor.raw_data.extend_from_slice(&restored.to_le_bytes());
        }
        if tensor.raw_data.len() != output_len {
            return Err(format!("packed tensor {index} restored an invalid length"));
        }
    }
    if !weights.is_empty() {
        return Err("packed model has trailing bytes".into());
    }
    Ok(model)
}

#[cfg(test)]
#[path = "ppocr_synthetic_tests.rs"]
mod synthetic_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacker_accepts_the_verified_embedding_when_present() {
        if !available() {
            return;
        }
        let model = unpack(MODEL_BYTES, PACKED_TENSORS).unwrap();
        assert_eq!(model.graph.unwrap().initializer.len(), 297);
    }

    #[test]
    fn unpacker_rejects_truncation_bad_headers_and_trailing_bytes() {
        if !available() {
            return;
        }
        for length in [0, 1, 4, 8, 100, MODEL_BYTES.len() - 1] {
            assert!(
                unpack(&MODEL_BYTES[..length], PACKED_TENSORS).is_err(),
                "length {length}"
            );
        }
        let mut trailing = MODEL_BYTES.to_vec();
        trailing.push(0);
        assert!(unpack(&trailing, PACKED_TENSORS).is_err());
        let mut count = MODEL_BYTES.to_vec();
        count[4..8].copy_from_slice(&0u32.to_le_bytes());
        assert!(unpack(&count, PACKED_TENSORS).is_err());
        let mut index = MODEL_BYTES.to_vec();
        let proto_len = u32::from_le_bytes(index[..4].try_into().unwrap()) as usize;
        index[proto_len + 8..proto_len + 12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(unpack(&index, PACKED_TENSORS).is_err());
    }

    #[test]
    fn overlapping_regions_keep_only_the_highest_confidence_reading() {
        let reading = |text: &str, y, confidence| ScoredBox {
            inner: OcrBox {
                text: text.into(),
                x: 0.10,
                y,
                w: 0.18,
                h: 0.025,
            },
            confidence,
        };
        let boxes = deduplicate_readings(vec![
            reading("MisakaMikoto008", 0.30093, 0.72),
            reading("misaka mikoto008", 0.30278, 0.91),
            reading("SpIkEN9Zzz", 0.30, 0.88),
        ]);
        assert_eq!(boxes.len(), 1);
        assert_eq!(boxes[0].text, "misaka mikoto008");

        let boxes = deduplicate_readings(vec![
            reading("xgboost", 0.30, 0.90),
            reading("xgboostcYowl", 0.301, 0.70),
        ]);
        assert_eq!(boxes.len(), 1);
        assert_eq!(boxes[0].text, "xgboost");
    }

    #[test]
    #[ignore = "requires APEX_ELIMINATION_JPEG"]
    fn real_elimination_banner_survives_layout_deduplication() {
        let img = image::open(std::env::var("APEX_ELIMINATION_JPEG").unwrap())
            .unwrap()
            .to_rgb8();
        let boxes = PpOcrBackend
            .recognize_layout(&img, OcrLayout::Screen)
            .unwrap();
        eprintln!("{boxes:#?}");
        assert!(boxes.iter().any(|b| b.text.contains("排名第")));
    }

    #[test]
    fn line_projection_respects_whitespace_columns() {
        let mut image = RgbImage::new(100, 20);
        for y in 5..12 {
            for x in (4..12).chain(20..30).chain(70..80) {
                image.put_pixel(x, y, image::Rgb([240; 3]));
            }
        }
        assert_eq!(projection_runs(&image, true), vec![(5, 12)]);
        let line = imageops::crop_imm(&image, 0, 5, 100, 7).to_image();
        assert_eq!(
            projection_runs(&line, false),
            vec![(4, 12), (20, 30), (70, 80)]
        );
    }
}
