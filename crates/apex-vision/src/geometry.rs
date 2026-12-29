use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AspectMode {
    #[default]
    Auto,
    Native,
    Native21x9,
    Stretch4x3,
    Stretch16x10,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BlackBars {
    pub top: u32,
    pub bottom: u32,
    pub left: u32,
    pub right: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameGeometry {
    pub frame_width: u32,
    pub frame_height: u32,
    pub aspect_mode: AspectMode,
    pub horizontal_stretch_factor: f32,
    pub black_bars: BlackBars,
}

impl FrameGeometry {
    pub fn new(frame_width: u32, frame_height: u32, aspect_mode: AspectMode) -> Self {
        let logical_aspect = match aspect_mode {
            AspectMode::Stretch4x3 => 4.0 / 3.0,
            AspectMode::Stretch16x10 => 16.0 / 10.0,
            AspectMode::Auto | AspectMode::Native | AspectMode::Native21x9 => 0.0,
        };
        let horizontal_stretch_factor = if frame_width == 0 || frame_height == 0 {
            1.0
        } else if logical_aspect > 0.0 {
            ((frame_width as f32 / frame_height as f32) / logical_aspect).max(1.0)
        } else {
            1.0
        };
        Self {
            frame_width,
            frame_height,
            aspect_mode,
            horizontal_stretch_factor,
            black_bars: BlackBars::default(),
        }
    }

    pub fn content_size(&self) -> (u32, u32) {
        (
            self.frame_width
                .saturating_sub(self.black_bars.left + self.black_bars.right),
            self.frame_height
                .saturating_sub(self.black_bars.top + self.black_bars.bottom),
        )
    }

    pub fn with_black_bars(mut self, black_bars: BlackBars) -> Self {
        self.black_bars = black_bars;
        self
    }

    pub fn from_frame(
        frame_rgb_or_luma: &[u8],
        frame_width: u32,
        frame_height: u32,
        aspect_mode: AspectMode,
    ) -> Self {
        let mut geometry = Self::new(frame_width, frame_height, aspect_mode);
        if aspect_mode == AspectMode::Auto {
            geometry.horizontal_stretch_factor =
                detect_horizontal_stretch(frame_rgb_or_luma, frame_width, frame_height);
        }
        geometry
    }
}

pub type PixelRoi = (u32, u32, u32, u32);

pub fn detect_black_bars(frame_rgb_or_luma: &[u8], width: u32, height: u32) -> Option<BlackBars> {
    let pixel_count = (width as usize).checked_mul(height as usize)?;
    if width < 16 || height < 16 {
        return Some(BlackBars::default());
    }
    let channels = if frame_rgb_or_luma.len() == pixel_count {
        1
    } else if frame_rgb_or_luma.len() == pixel_count.saturating_mul(3) {
        3
    } else {
        return None;
    };
    let luma = |x: u32, y: u32| {
        let offset = (y * width + x) as usize * channels;
        if channels == 1 {
            frame_rgb_or_luma[offset]
        } else {
            ((frame_rgb_or_luma[offset] as u32 * 77
                + frame_rgb_or_luma[offset + 1] as u32 * 150
                + frame_rgb_or_luma[offset + 2] as u32 * 29)
                >> 8) as u8
        }
    };
    let step_x = (width / 256).max(1);
    let step_y = (height / 256).max(1);
    let row_dark = |y: u32| {
        let mut highest = 0u32;
        let mut total = 0u64;
        let mut count = 0u64;
        for x in (0..width).step_by(step_x as usize) {
            let value = luma(x, y) as u32;
            highest = highest.max(value);
            total += value as u64;
            count += 1;
        }
        highest <= 24 && total <= count * 6
    };
    let column_dark = |x: u32| {
        let mut highest = 0u32;
        let mut total = 0u64;
        let mut count = 0u64;
        for y in (0..height).step_by(step_y as usize) {
            let value = luma(x, y) as u32;
            highest = highest.max(value);
            total += value as u64;
            count += 1;
        }
        highest <= 24 && total <= count * 6
    };
    if (0..height).step_by(step_y as usize).all(|y| row_dark(y)) {
        return None;
    }
    let top = (0..height / 2).take_while(|&y| row_dark(y)).count() as u32;
    let bottom = (0..height / 2)
        .take_while(|&y| row_dark(height - 1 - y))
        .count() as u32;
    let left = (0..width / 2).take_while(|&x| column_dark(x)).count() as u32;
    let right = (0..width / 2)
        .take_while(|&x| column_dark(width - 1 - x))
        .count() as u32;
    Some(BlackBars {
        top,
        bottom,
        left,
        right,
    })
}

#[derive(Default)]
pub struct BlackBarVotes {
    size: (u32, u32),
    bars: BlackBars,
    candidate: BlackBars,
    appear: u8,
    disappear: u8,
}

impl BlackBarVotes {
    pub fn vote(&mut self, frame_rgb_or_luma: &[u8], width: u32, height: u32) -> BlackBars {
        if self.size != (width, height) {
            *self = Self {
                size: (width, height),
                ..Self::default()
            };
        }
        let Some(observed) = detect_black_bars(frame_rgb_or_luma, width, height) else {
            self.appear = 0;
            self.disappear = 0;
            return self.bars;
        };
        if observed == self.bars {
            self.appear = 0;
            self.disappear = 0;
            return self.bars;
        }
        if observed == BlackBars::default() {
            self.appear = 0;
            self.disappear = self.disappear.saturating_add(1);
            if self.disappear >= 3 {
                self.bars = observed;
                self.disappear = 0;
            }
        } else {
            self.disappear = 0;
            if self.candidate == observed {
                self.appear = self.appear.saturating_add(1);
            } else {
                self.candidate = observed;
                self.appear = 1;
            }
            if self.appear >= 2 {
                self.bars = observed;
                self.appear = 0;
            }
        }
        self.bars
    }
}

pub fn detect_horizontal_stretch(frame_rgb_or_luma: &[u8], width: u32, height: u32) -> f32 {
    let Some(pixel_count) = (width as usize).checked_mul(height as usize) else {
        return 1.0;
    };
    if width < 32 || height < 32 {
        return 1.0;
    }
    let channels = if frame_rgb_or_luma.len() == pixel_count {
        1
    } else if frame_rgb_or_luma.len() == pixel_count.saturating_mul(3) {
        3
    } else {
        return 1.0;
    };
    let search_width = (width / 4).max(1);
    let search_height = (height * 2 / 5).max(1);
    let mut min = u8::MAX;
    let mut max = u8::MIN;
    for y in 0..search_height {
        for x in 0..search_width {
            let offset = (y * width + x) as usize * channels;
            let luma = if channels == 1 {
                frame_rgb_or_luma[offset]
            } else {
                ((frame_rgb_or_luma[offset] as u32 * 77
                    + frame_rgb_or_luma[offset + 1] as u32 * 150
                    + frame_rgb_or_luma[offset + 2] as u32 * 29)
                    >> 8) as u8
            };
            min = min.min(luma);
            max = max.max(luma);
        }
    }
    if max.saturating_sub(min) < 48 {
        return 1.0;
    }
    let threshold = min as u16 + (max - min) as u16 * 2 / 3;
    let bright = |x: u32, y: u32| {
        let offset = (y * width + x) as usize * channels;
        let luma = if channels == 1 {
            frame_rgb_or_luma[offset] as u16
        } else {
            ((frame_rgb_or_luma[offset] as u32 * 77
                + frame_rgb_or_luma[offset + 1] as u32 * 150
                + frame_rgb_or_luma[offset + 2] as u32 * 29)
                >> 8) as u16
        };
        luma > threshold
    };
    // The native ranked outline spans 244 x 216 at 1080p. Require
    // contrast along both ends of each rail, plus a visible right endpoint.
    let rails = |factor: f32| {
        let scale = height as f32 / 1080.;
        let column = |x: u32| (x as f32 * scale * factor).round() as u32;
        [52., 266.].into_iter().all(|y| {
            let y = (y * scale).round() as u32;
            (y - 2..=y + 2).any(|row| {
                let inside = if y < height / 8 {
                    row + height / 100
                } else {
                    row - height / 100
                };
                let edge = |x| bright(column(x), row) && !bright(column(x), inside);
                // Longer rails include the shorter candidate's sample points.
                (302..314)
                    .step_by(2)
                    .filter(|&x| bright(column(x), row))
                    .count()
                    <= 2
                    && [60, 222]
                        .into_iter()
                        .all(|x| (x..x + 64).step_by(4).filter(|&x| edge(x)).count() >= 13)
            })
        })
    };
    if height >= 360 && width as u64 * 9 == height as u64 * 16 {
        if rails(1.) {
            return 1.;
        }
        let narrow = rails(10. / 9.);
        let wide = rails(4. / 3.);
        if narrow || wide {
            return match (narrow, wide) {
                (true, false) => 10. / 9.,
                (false, true) => 4. / 3.,
                _ => 1.,
            };
        }
    }
    let mut visited = vec![false; (search_width * search_height) as usize];
    let mut best: Option<(u64, f32)> = None;
    for y in 0..search_height {
        for x in 0..search_width {
            let index = (y * search_width + x) as usize;
            if visited[index] || !bright(x, y) {
                continue;
            }
            visited[index] = true;
            let mut stack = vec![(x, y)];
            let (mut left, mut right, mut top, mut bottom) = (x, x, y, y);
            let mut count = 0u64;
            while let Some((cx, cy)) = stack.pop() {
                count += 1;
                left = left.min(cx);
                right = right.max(cx);
                top = top.min(cy);
                bottom = bottom.max(cy);
                for (nx, ny) in [
                    (cx.wrapping_sub(1), cy),
                    (cx + 1, cy),
                    (cx, cy.wrapping_sub(1)),
                    (cx, cy + 1),
                ] {
                    if nx >= search_width || ny >= search_height {
                        continue;
                    }
                    let next = (ny * search_width + nx) as usize;
                    if !visited[next] && bright(nx, ny) {
                        visited[next] = true;
                        stack.push((nx, ny));
                    }
                }
            }
            let component_width = right - left + 1;
            let component_height = bottom - top + 1;
            if component_width < 12
                || component_height < 12
                || !(height / 8..=height / 4).contains(&component_height)
                || !(height / 40..=height / 11).contains(&left)
                || !(height / 40..=height / 12).contains(&top)
                || right + 1 == search_width
                || bottom + 1 == search_height
                || count < (component_width + component_height) as u64
                || count > component_width as u64 * component_height as u64 / 2
            {
                continue;
            }
            // Solid panels, icons and text blobs are not minimap outlines.
            if [top, bottom].into_iter().any(|y| {
                (left..=right).filter(|&x| bright(x, y)).count() * 10 < component_width as usize * 9
            }) || [left, right].into_iter().any(|x| {
                (top..=bottom).filter(|&y| bright(x, y)).count() * 10
                    < component_height as usize * 9
            }) {
                continue;
            }
            let ratio = component_width as f32 / component_height as f32;
            let snapped = [1.0, 10.0 / 9.0, 4.0 / 3.0]
                .into_iter()
                .find(|candidate| ((ratio - candidate) / candidate).abs() <= 0.03);
            if let Some(stretch) = snapped {
                let area = component_width as u64 * component_height as u64;
                if best.is_none_or(|(best_area, _)| area > best_area) {
                    best = Some((area, stretch));
                }
            }
        }
    }
    best.map_or(1.0, |(_, stretch)| stretch)
}

pub fn unstretch_roi_rgb(
    pixels: &[u8],
    stride_w: u32,
    roi: PixelRoi,
    stretch_x: f32,
) -> (Vec<u8>, u32, u32) {
    unstretch_roi(pixels, stride_w, roi, stretch_x, 3)
}

pub fn unstretch_gray(
    pixels: &[u8],
    stride_w: u32,
    roi: PixelRoi,
    stretch_x: f32,
) -> (Vec<u8>, u32, u32) {
    unstretch_roi(pixels, stride_w, roi, stretch_x, 1)
}

fn unstretch_roi(
    pixels: &[u8],
    stride_w: u32,
    (x, y, width, height): PixelRoi,
    stretch_x: f32,
    channels: usize,
) -> (Vec<u8>, u32, u32) {
    if stride_w == 0
        || width == 0
        || height == 0
        || !stretch_x.is_finite()
        || stretch_x <= 0.0
        || x.checked_add(width).is_none_or(|right| right > stride_w)
        || y.checked_add(height).is_none()
    {
        return (Vec::new(), 0, 0);
    }
    let frame_height = y + height;
    let required = (frame_height as usize).checked_sub(1).and_then(|last_y| {
        (last_y * stride_w as usize + (x + width) as usize).checked_mul(channels)
    });
    if required.is_none_or(|end| end > pixels.len()) {
        return (Vec::new(), 0, 0);
    }
    let output_width = ((width as f32 / stretch_x).round() as u32).max(1);
    let mut output = vec![0; output_width as usize * height as usize * channels];
    let step = width as f32 / output_width as f32;
    for output_y in 0..height {
        let source_row = ((y + output_y) * stride_w + x) as usize * channels;
        let output_row = output_y as usize * output_width as usize * channels;
        for output_x in 0..output_width {
            let source_x = ((output_x as f32 + 0.5) * step - 0.5).clamp(0.0, width as f32 - 1.0);
            let left = source_x.floor() as usize;
            let right = (left + 1).min(width as usize - 1);
            let fraction = source_x - left as f32;
            for channel in 0..channels {
                let a = pixels[source_row + left * channels + channel] as f32;
                let b = pixels[source_row + right * channels + channel] as f32;
                output[output_row + output_x as usize * channels + channel] =
                    (a + (b - a) * fraction).round() as u8;
            }
        }
    }
    (output, output_width, height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outlined_minimap(width: u32, height: u32, square_size: u32) -> Vec<u8> {
        let mut pixels = vec![12; width as usize * height as usize];
        for y in 20..20 + square_size {
            for x in 24..24 + square_size {
                if x < 26 || x + 2 >= 24 + square_size || y < 22 || y + 2 >= 20 + square_size {
                    pixels[(y * width + x) as usize] = 235;
                }
            }
        }
        pixels
    }

    #[test]
    fn aspect_mode_uses_stable_snake_case_names() {
        for (mode, name) in [
            (AspectMode::Auto, "auto"),
            (AspectMode::Native, "native"),
            (AspectMode::Native21x9, "native21x9"),
            (AspectMode::Stretch4x3, "stretch4x3"),
            (AspectMode::Stretch16x10, "stretch16x10"),
        ] {
            assert_eq!(serde_json::to_string(&mode).unwrap(), format!("\"{name}\""));
            assert_eq!(
                serde_json::from_str::<AspectMode>(&format!("\"{name}\"")).unwrap(),
                mode
            );
        }
    }

    #[test]
    fn explicit_aspect_modes_compute_stretch() {
        for (width, height) in [(1920, 1080), (2560, 1440), (3840, 2160)] {
            for mode in [AspectMode::Native, AspectMode::Native21x9] {
                assert_eq!(
                    FrameGeometry::new(width, height, mode).horizontal_stretch_factor,
                    1.0
                );
            }
            assert!(
                (FrameGeometry::new(width, height, AspectMode::Stretch4x3)
                    .horizontal_stretch_factor
                    - 4.0 / 3.0)
                    .abs()
                    < 1e-6
            );
            assert!(
                (FrameGeometry::new(width, height, AspectMode::Stretch16x10)
                    .horizontal_stretch_factor
                    - 10.0 / 9.0)
                    .abs()
                    < 1e-6
            );
        }
        assert_eq!(
            FrameGeometry::new(1440, 1080, AspectMode::Stretch4x3).horizontal_stretch_factor,
            1.0
        );
    }

    #[test]
    fn detects_native_and_stretched_minimap_squares() {
        for (stretch, expected) in [
            (1.0f32, 1.0f32),
            (10.0 / 9.0, 10.0 / 9.0),
            (4.0 / 3.0, 4.0 / 3.0),
        ] {
            let (width, height) = (640, 360);
            let logical = outlined_minimap(width, height, 48);
            let stretched_width = (48.0 * stretch).round() as u32;
            let mut frame = vec![12; width as usize * height as usize];
            for y in 20..68 {
                for x in 24..24 + stretched_width {
                    let source_x = 24 + ((x - 24) as f32 / stretch) as u32;
                    frame[(y * width + x) as usize] = logical[(y * width + source_x) as usize];
                }
            }
            assert!((detect_horizontal_stretch(&frame, width, height) - expected).abs() < 1e-6);
        }
        assert_eq!(
            detect_horizontal_stretch(&vec![0; 640 * 360], 640, 360),
            1.0
        );
    }

    #[test]
    fn bright_panels_and_partial_borders_are_not_minimaps() {
        for filled in [false, true] {
            let mut frame = vec![0; 640 * 360];
            for y in 20..68 {
                for x in 24..88 {
                    if filled || x == 24 || y == 20 || y == 67 {
                        frame[y * 640 + x] = 255;
                    }
                }
            }
            assert_eq!(detect_horizontal_stretch(&frame, 640, 360), 1.);
        }
    }

    #[test]
    fn ranked_border_uses_native_proportions() {
        for factor in [1.0_f32, 10. / 9., 4. / 3.] {
            let mut frame = vec![0; 1920 * 1080];
            for y in [52, 266] {
                for x in (49. * factor) as usize..(292. * factor) as usize {
                    frame[y * 1920 + x] = 235;
                }
            }
            assert_eq!(detect_horizontal_stretch(&frame, 1920, 1080), factor);
        }
    }

    #[test]
    fn detection_accepts_rgb() {
        let gray = outlined_minimap(640, 360, 48);
        let rgb: Vec<u8> = gray.into_iter().flat_map(|v| [v, v, v]).collect();
        assert_eq!(detect_horizontal_stretch(&rgb, 640, 360), 1.0);
    }

    #[test]
    fn black_bars_require_votes_and_dark_transitions_preserve_geometry() {
        let (width, height) = (640, 480);
        let mut content = image::GrayImage::from_fn(width, height, |x, y| {
            image::Luma([((x * 17 + y * 31) % 200 + 30) as u8])
        });
        let plain = content.clone();
        for y in 0..40 {
            for x in 0..width {
                content.put_pixel(x, y, image::Luma([0]));
                content.put_pixel(x, height - 1 - y, image::Luma([0]));
            }
        }
        let bars = BlackBars {
            top: 40,
            bottom: 40,
            left: 0,
            right: 0,
        };
        assert_eq!(
            detect_black_bars(content.as_raw(), width, height),
            Some(bars)
        );
        let mut votes = BlackBarVotes::default();
        assert_eq!(
            votes.vote(content.as_raw(), width, height),
            BlackBars::default()
        );
        assert_eq!(votes.vote(content.as_raw(), width, height), bars);
        let dark = vec![0; (width * height) as usize];
        assert_eq!(votes.vote(&dark, width, height), bars);
        assert_eq!(votes.vote(plain.as_raw(), width, height), bars);
        assert_eq!(votes.vote(plain.as_raw(), width, height), bars);
        assert_eq!(
            votes.vote(plain.as_raw(), width, height),
            BlackBars::default()
        );
    }

    #[test]
    fn native_unstretch_is_an_exact_round_trip() {
        let pixels: Vec<u8> = (0..16 * 12 * 3).map(|v| (v * 7) as u8).collect();
        let roi = (3, 2, 9, 7);
        let expected: Vec<u8> = (2..9)
            .flat_map(|y| {
                let row = (y * 16 + 3) as usize * 3;
                pixels[row..row + 9 * 3].to_vec()
            })
            .collect();
        assert_eq!(unstretch_roi_rgb(&pixels, 16, roi, 1.0), (expected, 9, 7));
        let gray: Vec<u8> = (0..16 * 12).map(|v| (v * 5) as u8).collect();
        let (output, width, height) = unstretch_gray(&gray, 16, roi, 1.0);
        assert_eq!((width, height), (9, 7));
        assert_eq!(output[0], gray[(2 * 16 + 3) as usize]);
    }

    #[test]
    fn stretched_gradient_round_trip_preserves_dimensions_and_values() {
        let logical: Vec<u8> = (0..12).flat_map(|x| [x * 3, 80, 220]).collect();
        let mut physical = Vec::new();
        for x in 0..16 {
            let source = ((x as f32 + 0.5) * 12.0 / 16.0 - 0.5).clamp(0.0, 11.0);
            let left = source.floor() as usize;
            let right = (left + 1).min(11);
            let fraction = source - left as f32;
            for channel in 0..3 {
                let a = logical[left * 3 + channel] as f32;
                let b = logical[right * 3 + channel] as f32;
                physical.push((a + (b - a) * fraction).round() as u8);
            }
        }
        let (output, width, height) = unstretch_roi_rgb(&physical, 16, (0, 0, 16, 1), 4.0 / 3.0);
        assert_eq!((width, height), (12, 1));
        let error: u32 = output
            .iter()
            .zip(&logical)
            .map(|(&a, &b)| a.abs_diff(b) as u32)
            .sum();
        assert!(error <= 12);
    }
}
