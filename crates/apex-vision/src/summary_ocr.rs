#[cfg(test)]
use crate::geometry::AspectMode;
use crate::{
    geometry::FrameGeometry,
    layout::{self, Pack},
    ppocr::{self, OcrLayout, PpOcrBackend},
};
#[cfg(any(test, feature = "tesseract"))]
use image::ImageFormat;
use image::{GrayImage, RgbImage, imageops};
use std::{collections::BTreeMap, io};
#[cfg(any(test, feature = "tesseract"))]
use std::{
    io::{Cursor, Write},
    process::{Command, Stdio},
};
mod spatial;
pub use spatial::*;
pub trait OcrBackend {
    fn recognize_text(&self, img: &RgbImage) -> io::Result<String> {
        self.full_frame(&imageops::grayscale(img))
    }
    fn recognize_username(&self, img: &RgbImage) -> io::Result<String> {
        self.recognize_text(img)
    }
    fn recognize_boxes(&self, img: &RgbImage) -> io::Result<Vec<OcrBox>> {
        self.recognize_layout(img, OcrLayout::Screen)
    }
    fn recognize_layout(&self, img: &RgbImage, _layout: OcrLayout) -> io::Result<Vec<OcrBox>> {
        Ok(vec![OcrBox {
            text: self.recognize_text(img)?,
            x: 0.,
            y: 0.,
            w: 1.,
            h: 1.,
        }])
    }
    fn read(&self, img: &GrayImage) -> io::Result<String>;
    fn full_frame(&self, img: &GrayImage) -> io::Result<String> {
        self.read(img)
    }
}
#[cfg(any(test, feature = "tesseract"))]
pub struct Tesseract;
#[cfg(any(test, feature = "tesseract"))]
impl OcrBackend for Tesseract {
    fn recognize_username(&self, img: &RgbImage) -> io::Result<String> {
        run_tesseract(
            &image::DynamicImage::ImageLuma8(imageops::grayscale(img)),
            &["--psm", "13", "-l", "eng"],
        )
    }
    fn recognize_layout(&self, img: &RgbImage, layout: OcrLayout) -> io::Result<Vec<OcrBox>> {
        let gray = imageops::grayscale(img);
        let read = |g: &image::DynamicImage| {
            run_tesseract(g, &["--psm", "6", "-l", "chi_sim+eng", "tsv"])
                .map(|s| spatial::tsv(&s, img.dimensions()))
        };
        let mut boxes = read(&image::DynamicImage::ImageRgb8(img.clone()))?;
        if layout == OcrLayout::Screen
            && classify_ocr_screen(&boxes) == OcrScreenKind::Summary
            && parse_spatial_summary(&boxes, None).placement.is_none()
        {
            // Recover bright headings on gradient banners across the entire top band.
            let header = GrayImage::from_fn(img.width(), img.height() * 3 / 10, |x, y| {
                image::Luma([if gray.get_pixel(x, y)[0] >= 210 {
                    0
                } else {
                    255
                }])
            });
            if let Ok(extra) = read(&image::DynamicImage::ImageLuma8(header)) {
                boxes.extend(extra)
            }
        }
        if layout == OcrLayout::Screen {
            spatial::reference_boxes(&mut boxes, img.dimensions());
        }
        Ok(boxes)
    }
    fn read(&self, img: &GrayImage) -> io::Result<String> {
        tesseract(
            img,
            &["--psm", "7", "-c", "tessedit_char_whitelist=0123456789:+-"],
        )
    }
    fn full_frame(&self, img: &GrayImage) -> io::Result<String> {
        tesseract(img, &["--psm", "6", "-l", "eng+chi_sim+chi_tra"])
    }
}
#[cfg(any(test, feature = "tesseract"))]
fn tesseract(img: &GrayImage, args: &[&str]) -> io::Result<String> {
    run_tesseract(&image::DynamicImage::ImageLuma8(img.clone()), args)
}
#[cfg(any(test, feature = "tesseract"))]
fn run_tesseract(img: &image::DynamicImage, args: &[&str]) -> io::Result<String> {
    let mut buf = Cursor::new(vec![]);
    img.write_to(&mut buf, ImageFormat::Png)
        .map_err(io::Error::other)?;
    let mut child = Command::new("tesseract")
        .args(["stdin", "stdout"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let sent = child.stdin.take().unwrap().write_all(buf.get_ref());
    let out = child.wait_with_output()?;
    if !out.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).into_owned(),
        ));
    }
    sent?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().into())
}
pub struct Templates;
pub const DIGITS: [[u8; 5]; 10] = [
    [7, 5, 5, 5, 7],
    [2, 6, 2, 2, 7],
    [7, 1, 7, 4, 7],
    [7, 1, 7, 1, 7],
    [5, 5, 7, 1, 1],
    [7, 4, 7, 1, 7],
    [7, 4, 7, 5, 7],
    [7, 1, 1, 1, 1],
    [7, 5, 7, 5, 7],
    [7, 5, 7, 1, 7],
];
impl OcrBackend for Templates {
    fn read(&self, img: &GrayImage) -> io::Result<String> {
        let lit = |x, y| img.get_pixel(x, y)[0] > 165;
        let active = |x| (0..img.height()).any(|y| lit(x, y));
        let mut x = 0;
        let mut result = String::new();
        while x < img.width() {
            if !active(x) {
                x += 1;
                continue;
            }
            let start = x;
            while x < img.width() && active(x) {
                x += 1
            }
            let rows: Vec<_> = (0..img.height())
                .filter(|&y| (start..x).any(|i| lit(i, y)))
                .collect();
            let w = x - start;
            let h = rows.last().unwrap() - rows[0] + 1;
            if h < w / 2 + 1 {
                result.push('-');
                continue;
            }
            if (rows.len() as u32) < h {
                result.push(':');
                continue;
            }
            if h <= w {
                result.push('+');
                continue;
            }
            let mut bits = [0u8; 5];
            for j in 0..5 {
                for i in 0..3 {
                    if lit(start + (2 * i + 1) * w / 6, rows[0] + (2 * j + 1) * h / 10) {
                        bits[j as usize] |= 4 >> i
                    }
                }
            }
            let (err, d) = DIGITS
                .iter()
                .enumerate()
                .map(|(d, t)| {
                    (
                        t.iter()
                            .zip(bits)
                            .map(|(a, b)| (a ^ b).count_ones())
                            .sum::<u32>(),
                        d,
                    )
                })
                .min()
                .unwrap();
            result.push(if err <= 2 {
                (b'0' + d as u8) as char
            } else {
                '?'
            });
        }
        Ok(result)
    }
}
pub fn card_counts(raw: &str) -> Option<[i64; 3]> {
    let text = raw.replace(' ', "").replace('／', "/");
    let mut parts = text.split('/');
    let mut values = [0; 3];
    for value in &mut values {
        let p = parts.next()?;
        if !p.bytes().all(|b| b.is_ascii_digit()) || (p.len() > 1 && p.starts_with('0')) {
            return None;
        }
        *value = p.parse().ok()?;
        if *value > 60 {
            return None;
        }
    }
    parts.next().is_none().then_some(values)
}

pub fn card_damage(raw: &str) -> Option<i64> {
    let text = raw.replace(' ', "").replace('，', ",");
    if let Some((a, b)) = text.split_once(',')
        && (!(1..=2).contains(&a.len()) || b.len() != 3 || b.contains(','))
    {
        return None;
    }
    let digits = text.replace(',', "");
    if !digits.bytes().all(|b| b.is_ascii_digit()) || (digits.len() > 1 && digits.starts_with('0'))
    {
        return None;
    }
    digits.parse().ok().filter(|v| (0..=30000).contains(v))
}

pub fn card_time(raw: &str) -> Option<i64> {
    let text = raw.replace(' ', "").replace('：', ":");
    let (m, s) = text.split_once(':')?;
    if !(1..=2).contains(&m.len())
        || s.len() != 2
        || !m.bytes().chain(s.bytes()).all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let (m, s) = (m.parse::<i64>().ok()?, s.parse::<i64>().ok()?);
    (m < 60 && s < 60).then_some(m * 60 + s)
}

fn parse_value(name: &str, text: &str) -> Option<i64> {
    let text: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            '：' => ':',
            '−' | '－' => '-',
            '＋' => '+',
            '／' => '/',
            _ => c,
        })
        .collect();
    let s = text.trim_matches(|c: char| c.is_alphabetic() || matches!(c, '#' | '＃' | ':' | '|'));
    if name == "survival_time" {
        return card_time(s);
    }
    if name == "damage" {
        return card_damage(s);
    }
    let s = if name == "placement" {
        s.split('/').next()?
    } else {
        s
    };
    let n = s.replace([',', '，'], "").parse::<i64>().ok()?;
    match name {
        "placement" => (1..=60).contains(&n).then_some(n),
        "rp_delta" => (-150..=1000).contains(&n).then_some(n),
        "legend" => None,
        _ => (n >= 0).then_some(n),
    }
}
#[test]
fn ranked_badge_reads_current_left_slot() {
    let mut img = RgbImage::new(1920, 1080);
    for y in 220..290 {
        for x in 710..825 {
            img.put_pixel(x, y, image::Rgb([30, 160, 150]));
        }
    }
    for y in 305..313 {
        for x in 768..772 {
            img.put_pixel(x, y, image::Rgb([220; 3]));
        }
    }
    assert_eq!(
        current_rank_badge(
            &img,
            FrameGeometry::new(img.width(), img.height(), AspectMode::Native)
        )
        .as_deref(),
        Some("白金 I")
    );
}

#[test]
fn ranked_badge_distinguishes_iv_from_ii() {
    let mut img = RgbImage::new(1920, 1080);
    for y in 220..290 {
        for x in 710..825 {
            img.put_pixel(x, y, image::Rgb([180, 130, 30]));
        }
    }
    for y in 305..313 {
        for x in 758..762 {
            img.put_pixel(x, y, image::Rgb([220; 3]));
        }
        let spread = (y - 305) as i32;
        for (x, direction) in [(768, 1), (782, -1)] {
            for dx in 0..3 {
                img.put_pixel(
                    (x + direction * spread + dx) as u32,
                    y,
                    image::Rgb([220; 3]),
                );
            }
        }
    }
    assert_eq!(
        current_rank_badge(
            &img,
            FrameGeometry::new(img.width(), img.height(), AspectMode::Native)
        )
        .as_deref(),
        Some("黄金 IV")
    );
}

#[test]
fn ranked_badge_tracks_centered_non_native_geometry() {
    for (width, height, mode) in [
        (2560, 1080, AspectMode::Native21x9),
        (2560, 1440, AspectMode::Native),
        (1920, 1080, AspectMode::Stretch4x3),
        (2560, 1440, AspectMode::Stretch16x10),
    ] {
        let geometry = FrameGeometry::new(width, height, mode);
        let mut img = RgbImage::new(width, height);
        let mut put = |x: u32, y: u32, color: image::Rgb<u8>| {
            let horizontal = height as f32 / 1080.0 * geometry.horizontal_stretch_factor;
            let px = (width as f32 / 2.0 + (x as f32 - 960.0) * horizontal).round() as u32;
            let py = (y as f32 * height as f32 / 1080.0).round() as u32;
            if px < width && py < height {
                img.put_pixel(px, py, color);
            }
        };
        for y in 220..290 {
            for x in 710..825 {
                put(x, y, image::Rgb([30, 160, 150]));
            }
        }
        for y in 305..313 {
            for x in 768..772 {
                put(x, y, image::Rgb([220; 3]));
            }
        }
        assert_eq!(
            current_rank_badge(&img, geometry).as_deref(),
            Some("白金 I"),
            "{width}x{height} {mode:?}"
        );
    }
}

#[test]
fn localized_fields() {
    for (key, text, n) in [
        ("placement", "排名 #3", 3),
        ("placement", "3/20", 3),
        ("kills", "击杀：４", 4),
        ("assists", "助攻 2", 2),
        ("participations", "參與 3", 3),
        ("damage", "Damage 1,203", 1203),
        ("survival_time", "存活时间 12：34", 754),
        ("rp_delta", "排位分 −42 RP", -42),
        ("rp_delta", "+ 2 1 5 RP", 215),
        ("kills", "Kills 5", 5),
    ] {
        assert_eq!(parse_value(key, text), Some(n), "{text}");
    }
}
pub fn parse(
    img: &GrayImage,
    pack: &Pack,
    geometry: FrameGeometry,
    backend: &dyn OcrBackend,
) -> io::Result<BTreeMap<String, Option<i64>>> {
    pack.summary
        .iter()
        .map(|(name, &roi)| {
            let field = layout::crop_geometry(img, roi, geometry)
                .ok_or_else(|| io::Error::other(format!("invalid ROI {name}")))?;
            let value = backend
                .read(&field)
                .ok()
                .and_then(|s| parse_value(name, &s));
            Ok((name.clone(), value))
        })
        .collect()
}

#[test]
fn summary_rois_accept_non_native_aspect_ratios() {
    struct Numbers;
    impl OcrBackend for Numbers {
        fn read(&self, _: &GrayImage) -> io::Result<String> {
            Ok("1".into())
        }
    }
    let pack = Pack::default();
    for (width, height, mode) in [
        (1280, 720, AspectMode::Native),
        (1728, 1080, AspectMode::Native),
        (2520, 1080, AspectMode::Native21x9),
        (3840, 2160, AspectMode::Native),
        (1920, 1080, AspectMode::Stretch4x3),
        (2560, 1440, AspectMode::Stretch16x10),
    ] {
        let image = GrayImage::new(width, height);
        let fields = parse(
            &image,
            &pack,
            FrameGeometry::new(width, height, mode),
            &Numbers,
        )
        .unwrap();
        assert_eq!(
            fields.get("placement").copied().flatten(),
            Some(1),
            "{width}x{height} {mode:?}"
        );
        assert_eq!(fields.get("kills").copied().flatten(), Some(1));
        assert_eq!(fields.get("damage").copied().flatten(), Some(1));
    }
}

fn rank_base(tier: &str) -> Option<i64> {
    apex_rank::major_floor(tier)
}

pub(crate) fn previous_rank_tier(next: &str) -> Option<String> {
    apex_rank::tier_for_points(
        next_tier_threshold(next)?.checked_sub(1)?,
        apex_rank::language_of(next),
    )
}

pub(crate) fn next_tier_threshold(next: &str) -> Option<i64> {
    let base = rank_base(next)?;
    apex_rank::division_floor(next).or_else(|| (base == 15750).then_some(base))
}

pub fn absolute_rank_points(tier: Option<&str>, points: Option<i64>) -> Option<i64> {
    let points = points.filter(|v| *v >= 0)?;
    let Some(tier) = tier else {
        return (points >= 1000).then_some(points);
    };
    if apex_rank::major_floor(tier) == Some(5250)
        && apex_rank::division(tier) == Some(4)
        && points < 1000
    {
        return (points < 750).then_some(points);
    }
    apex_rank::contains(tier, points).then_some(points)
}

pub struct AutoOcrBackend;
pub fn default_ocr_backend() -> AutoOcrBackend {
    AutoOcrBackend
}

impl OcrBackend for AutoOcrBackend {
    fn recognize_text(&self, img: &RgbImage) -> io::Result<String> {
        if ppocr::available() {
            return PpOcrBackend.recognize_text(img);
        }
        #[cfg(windows)]
        return WindowsOcrBackend.recognize_text(img);
        #[cfg(all(not(windows), any(test, feature = "tesseract")))]
        return Tesseract.recognize_text(img);
        #[allow(unreachable_code)]
        Err(io::Error::other("embedded PP-OCRv5 model is absent"))
    }
    fn recognize_username(&self, img: &RgbImage) -> io::Result<String> {
        if ppocr::available() {
            return PpOcrBackend.recognize_username(img);
        }
        #[cfg(windows)]
        return WindowsOcrBackend.recognize_username(img);
        #[cfg(all(not(windows), any(test, feature = "tesseract")))]
        return Tesseract.recognize_username(img);
        #[allow(unreachable_code)]
        Err(io::Error::other("embedded PP-OCRv5 model is absent"))
    }
    fn recognize_layout(&self, img: &RgbImage, layout: OcrLayout) -> io::Result<Vec<OcrBox>> {
        if ppocr::available() {
            return PpOcrBackend.recognize_layout(img, layout);
        }
        #[cfg(windows)]
        return WindowsOcrBackend.recognize_layout(img, layout);
        #[cfg(all(not(windows), any(test, feature = "tesseract")))]
        return Tesseract.recognize_layout(img, layout);
        #[allow(unreachable_code)]
        Err(io::Error::other("embedded PP-OCRv5 model is absent"))
    }
    fn full_frame(&self, img: &GrayImage) -> io::Result<String> {
        if ppocr::available() {
            return PpOcrBackend.full_frame(img);
        }
        #[cfg(windows)]
        return WindowsOcrBackend.read(img);
        #[cfg(all(not(windows), any(test, feature = "tesseract")))]
        return Tesseract.full_frame(img);
        #[allow(unreachable_code)]
        Err(io::Error::other("embedded PP-OCRv5 model is absent"))
    }
    fn read(&self, img: &GrayImage) -> io::Result<String> {
        if ppocr::available() {
            return match PpOcrBackend.read(img) {
                Ok(text) if !text.is_empty() => Ok(text),
                Ok(_) => Templates.read(img),
                Err(error) => Err(error),
            };
        }
        #[cfg(windows)]
        return WindowsOcrBackend.read(img).or_else(|_| Templates.read(img));
        #[cfg(all(not(windows), any(test, feature = "tesseract")))]
        return match Tesseract.read(img) {
            Ok(text) if !text.is_empty() => Ok(text),
            _ => Templates.read(img),
        };
        #[allow(unreachable_code)]
        Templates.read(img)
    }
}

#[cfg(windows)]
pub struct WindowsOcrBackend;

#[cfg(windows)]
impl OcrBackend for WindowsOcrBackend {
    fn recognize_layout(&self, img: &RgbImage, layout: OcrLayout) -> io::Result<Vec<OcrBox>> {
        let mut boxes = windows_lines(&imageops::grayscale(img))?;
        if layout == OcrLayout::Screen {
            spatial::reference_boxes(&mut boxes, img.dimensions());
        }
        Ok(boxes)
    }
    fn read(&self, img: &GrayImage) -> io::Result<String> {
        Ok(windows_lines(img)?
            .into_iter()
            .map(|b| b.text)
            .collect::<Vec<_>>()
            .join(" "))
    }
}
#[cfg(windows)]
fn windows_lines(img: &GrayImage) -> io::Result<Vec<OcrBox>> {
    use windows::{
        Globalization::Language,
        Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
        Media::Ocr::OcrEngine,
        Security::Cryptography::CryptographicBuffer,
    };
    // crop() has already converted the source frame to tightly packed grayscale.
    let buffer =
        CryptographicBuffer::CreateFromByteArray(img.as_raw()).map_err(io::Error::other)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Gray8,
        img.width() as i32,
        img.height() as i32,
    )
    .map_err(io::Error::other)?;
    for tag in ["zh-Hans", "zh-Hant", "en-US"] {
        let Ok(lang) = Language::CreateLanguage(&tag.into()) else {
            continue;
        };
        let Ok(engine) = OcrEngine::TryCreateFromLanguage(&lang) else {
            continue;
        };
        let Ok(result) = engine.RecognizeAsync(&bitmap).and_then(|op| op.join()) else {
            continue;
        };
        let lines = (|| -> windows::core::Result<Vec<OcrBox>> {
            let mut out = vec![];
            for line in result.Lines()? {
                let mut words = vec![];
                for word in line.Words()? {
                    let r = word.BoundingRect()?;
                    words.push(OcrBox::normalized(
                        word.Text()?.to_string().replace('：', ":"),
                        [r.X, r.Y, r.Width, r.Height],
                        img.dimensions(),
                    ));
                }
                spatial::line(&mut out, words);
            }
            Ok(out)
        })()
        .map_err(io::Error::other)?;
        if !lines.is_empty() {
            return Ok(lines);
        }
    }
    Err(io::Error::other("No usable Windows OCR result"))
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct FieldConflict {
    pub field: &'static str,
    pub code: &'static str,
    pub message: String,
}

#[derive(Default, Clone, Debug, PartialEq, serde::Serialize)]
pub struct SummaryStats {
    pub placement: Option<i64>,
    pub kills: Option<i64>,
    pub assists: Option<i64>,
    pub knocks: Option<i64>,
    pub participations: Option<i64>,
    pub damage: Option<i64>,
    pub survival_secs: Option<i64>,
    pub rp_delta: Option<i64>,
    pub rank_tier: Option<String>,
    pub next_tier: Option<String>,
    pub rank_points: Option<i64>,
    pub breakdown_total_rp: Option<i64>,
    pub top_rp_delta: Option<i64>,
    pub combat_rp: Option<i64>,
    pub bonus_rp: Option<i64>,
    pub placement_rp: Option<i64>,
    pub placement_score_rp: Option<i64>,
    pub entry_cost_rp: Option<i64>,
    pub remaining_rp: Option<i64>,
    pub rp_verified: bool,
    pub field_conflicts: Vec<FieldConflict>,
    pub legend: Option<String>,
}
impl SummaryStats {
    pub fn merge_from(&mut self, other: &Self) {
        macro_rules! update {($($field:ident),*)=>{$(if other.$field.is_some(){self.$field=other.$field.clone();})*}}
        if !self.rp_verified || other.rp_verified {
            update!(rp_delta, rank_tier, next_tier, rank_points);
            self.rp_verified = other.rp_verified && other.rp_delta.is_some();
        }
        update!(
            placement,
            kills,
            assists,
            knocks,
            participations,
            damage,
            survival_secs,
            breakdown_total_rp,
            top_rp_delta,
            combat_rp,
            bonus_rp,
            placement_rp,
            placement_score_rp,
            entry_cost_rp,
            remaining_rp,
            legend
        );
        for conflict in &other.field_conflicts {
            if self.rp_verified
                && !other.rp_verified
                && matches!(conflict.code, "early_exit_fallback" | "incomplete_rp_proof")
            {
                continue;
            }
            if !self.field_conflicts.contains(conflict) {
                self.field_conflicts.push(conflict.clone());
            }
        }
    }
}

pub fn reconcile_ranked_page(stats: &mut SummaryStats, stable: bool) {
    stats.rp_verified = false;
    stats.field_conflicts.retain(|conflict| {
        !matches!(
            conflict.code,
            "rp_sum_mismatch" | "placement_sum_mismatch" | "placement_detail_incomplete"
        )
    });
    let mut conflict = |field, code, message: String| {
        let conflict = FieldConflict {
            field,
            code,
            message,
        };
        if !stats.field_conflicts.contains(&conflict) {
            stats.field_conflicts.push(conflict);
        }
    };
    let sum = match (stats.combat_rp, stats.bonus_rp, stats.placement_rp) {
        (Some(combat), Some(bonus), Some(placement)) => Some(combat + bonus + placement),
        _ => None,
    };
    stats.breakdown_total_rp = sum;
    let arithmetic = match (stats.top_rp_delta, sum) {
        (Some(top), Some(sum)) if top == sum => true,
        (Some(top), Some(sum)) => {
            conflict(
                "rp_delta",
                "rp_sum_mismatch",
                format!("顶部净变化 {top} RP 与战斗/奖励/定级三栏之和 {sum} RP 不相等"),
            );
            false
        }
        _ => false,
    };
    let placement_detail = match (
        stats.placement_rp,
        stats.placement_score_rp,
        stats.entry_cost_rp,
    ) {
        (Some(total), Some(score), Some(cost)) if total == score + cost => true,
        (Some(total), Some(score), Some(cost)) => {
            conflict(
                "placement_rp",
                "placement_sum_mismatch",
                format!("定级 RP 总计 {total} RP 与定级分 {score} RP + 参赛花费 {cost} RP 不相等"),
            );
            false
        }
        (Some(_), None, None) => true,
        (Some(_), score, cost) => {
            conflict(
                "placement_rp",
                "placement_detail_incomplete",
                format!("定级明细不完整：定级分 {score:?}，参赛花费 {cost:?}，无法完成算术互证"),
            );
            false
        }
        _ => true,
    };
    stats.rp_verified = stable
        && arithmetic
        && placement_detail
        && !stats
            .field_conflicts
            .iter()
            .any(|conflict| conflict.code == "progress_balance_mismatch");
}

pub fn player_card_image(img: &RgbImage) -> Option<RgbImage> {
    let (x, y, w, h) = crate::layout::bounds(
        img.width(),
        img.height(),
        [756. / 1920., 314. / 1080., 180. / 1920., 292. / 1080.],
    )?;
    let card = imageops::resize(
        &imageops::crop_imm(img, x, y, w, h).to_image(),
        w * 3,
        h * 3,
        imageops::CatmullRom,
    );
    Some(RgbImage::from_fn(card.width(), card.height(), |x, y| {
        let ink = card.get_pixel(x, y).0.into_iter().max().unwrap_or(0) > 115;
        image::Rgb([if ink { 0 } else { 255 }; 3])
    }))
}

pub fn current_rank_badge(img: &RgbImage, geometry: FrameGeometry) -> Option<String> {
    if img.height() < 720 {
        return None;
    }
    let (content_width, content_height) = geometry.content_size();
    let scale = content_height as f32 / 1080.0;
    let horizontal = scale * geometry.horizontal_stretch_factor;
    let pixel = |x: u32, y: u32| {
        let x = (content_width as f32 / 2.0
            + (x as f32 - 960.0) * horizontal
            + geometry.black_bars.left as f32)
            .round();
        let y = (y as f32 * scale + geometry.black_bars.top as f32).round();
        if x < 0.0 || y < 0.0 {
            return [0; 3];
        }
        img.get_pixel_checked(x as u32, y as u32)
            .map_or([0; 3], |pixel| pixel.0)
    };
    let (mut cyan, mut blue, mut gold) = (0, 0, 0);
    for y in (220..290).step_by(2) {
        for x in (710..825).step_by(2) {
            let [r, g, b] = pixel(x, y);
            cyan += i32::from(g > 90 && g > r.saturating_add(25) && b > r.saturating_add(20));
            blue += i32::from(b > 100 && b > g.saturating_add(20) && b > r.saturating_add(30));
            gold += i32::from(
                r > 110 && g > 80 && r > b.saturating_add(50) && g > b.saturating_add(30),
            );
        }
    }
    let tier = if gold > cyan && gold > 100 {
        "黄金"
    } else if cyan > 100 && blue * 2 < cyan {
        "白金"
    } else if blue > 100 {
        "钻石"
    } else {
        return None;
    };
    let white = |x: u32, y: u32| {
        let px = pixel(x, y);
        px.iter().all(|v| *v > 160) && px.iter().max().unwrap() - px.iter().min().unwrap() < 65
    };
    let mut strokes = 0usize;
    let mut active = false;
    for x in 752..790 {
        let ink = (305..313).filter(|&y| white(x, y)).count() >= 3;
        if ink && !active {
            strokes += 1;
        }
        active = ink;
    }
    let numeral = match strokes {
        1 => "I",
        2 | 3 => {
            let span = |y| {
                let mut ink = (765..790).filter(|&x| white(x, y));
                let Some(first) = ink.next() else {
                    return 0;
                };
                ink.last().map_or(0, |last| last - first)
            };
            let upper = (305..309).map(&span).sum::<u32>();
            let lower = (309..313).map(span).sum::<u32>();
            if upper > lower + 8 {
                "IV"
            } else if strokes == 2 {
                "II"
            } else {
                "III"
            }
        }
        _ => return None,
    };
    Some(format!("{tier} {numeral}"))
}

pub fn parse_summary_from_full_frame(
    img: &GrayImage,
    backend: &dyn OcrBackend,
) -> io::Result<SummaryStats> {
    let rgb = image::DynamicImage::ImageLuma8(img.clone()).into_rgb8();
    Ok(parse_spatial_summary(&backend.recognize_boxes(&rgb)?, None))
}
// A speaker can be any character, including someone other than the one
// mentioned in the dialogue. Preserve explicit labels and numeric times.
fn legend_dialogue(text: &str) -> bool {
    text.match_indices(':').any(|(i, _)| {
        let speech = &text[i + 1..];
        !speech.is_empty()
            && !(text[..i].ends_with(|c: char| c.is_ascii_digit())
                && speech.starts_with(|c: char| c.is_ascii_digit()))
            && !["传奇", "傳奇", "legend"]
                .iter()
                .any(|label| text[..i].to_ascii_lowercase().ends_with(label))
    })
}

pub(crate) fn semantic(raw: &str) -> SummaryStats {
    let text: String = raw
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            '：' => ':',
            '−' | '－' => '-',
            '＋' => '+',
            '／' => '/',
            '＃' => '#',
            '，' => ',',
            'Ⅰ' => 'I',
            _ => c,
        })
        .collect();
    macro_rules! capture {
        ($pattern:literal) => {{
            static RE: std::sync::LazyLock<regex::Regex> =
                std::sync::LazyLock::new(|| regex::Regex::new(concat!("(?i)", $pattern)).unwrap());
            RE.captures(&text)
                .and_then(|m| m.get(1))
                .map(|m| m.as_str())
        }};
    }
    let num = |v: Option<&str>| v.and_then(|s| s.parse::<i64>().ok());
    let placement = num(capture!(r"(?:#|第)([0-9]{1,2})"))
        .or_else(|| num(capture!(r"([0-9]{1,2})/20")))
        .filter(|v| (1..=60).contains(v))
        .or_else(|| capture!("(冠军|冠軍|捍卫者|捍衛者|champion)").map(|_| 1));
    let rank_tier = capture!(
        "(菜鸟|菜鳥|青铜|青銅|白银|白銀|黄金|黃金|白金|铂金|鉑金|钻石|鑽石|大师|大師|猎杀|獵殺|Rookie|Bronze|Silver|Gold|Platinum|Diamond|Master|Predator)"
    ).map(|tier| {
        let rest = text.split_once(tier).unwrap().1.to_ascii_uppercase();
        ["IV","III","II","I","Ⅱ","Ⅲ","Ⅳ","川"].into_iter()
            .find(|v| rest.starts_with(v))
            .map_or_else(||tier.to_owned(),|v|format!("{tier} {}",if v=="川"{"III"}else{v}))
    });
    static SUBROW_RP: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)(?:entrycost|入场费|入場費|门票|門票|参赛花费|參賽花費|参赛费用|參賽費用|击杀上限(?:调整)?|擊殺上限(?:調整)?|排名)[:：]?[+-][0-9]+(?:RP|排位分|積分|积分|点数|點數)?",
        )
        .unwrap()
    });
    let ranked_text = SUBROW_RP.replace_all(&text, "");
    static FINAL_RP: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)(?:赢得的排位点数|贏得的排位點數|失去的排位点数|失去的排位點數|排位分变化|排位分變化|RANKEDPOINTS|TOTALRPCHANGE):?([+-][0-9]+)(?:RP|排位分|積分|积分|点数|點數)?",
        )
        .unwrap()
    });
    static SIGNED_RP: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)(?:([+-][0-9]+)(?:RP|排位分|積分|积分|点数|點數)|(?:RP|排位分|積分|积分|点数|點數):?([+-][0-9]+))",
        )
        .unwrap()
    });
    let rp_delta = FINAL_RP
        .captures(&ranked_text)
        .and_then(|m| num(m.get(1).map(|v| v.as_str())))
        .or_else(|| {
            SIGNED_RP
                .captures(&ranked_text)
                .and_then(|m| num(m.get(1).or(m.get(2)).map(|v| v.as_str())))
        })
        .filter(|v| (-150..=1000).contains(v));
    // A signed entry fee or bonus must never become the unsigned RP balance.
    static SIGNED: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"[+-][0-9]+").unwrap());
    let ungrouped = text.replace(',', "");
    let unsigned = SIGNED.replace_all(&ungrouped, "|");
    static POINTS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)(?:RP|排位分|積分|积分|点数|點數):?([0-9]+)|([0-9]+)(?:RP|排位分|積分|积分|点数|點數)"
    ).unwrap()
    });
    let rank_points = POINTS
        .captures_iter(&unsigned)
        .filter_map(|m| num(m.get(1).or(m.get(2)).map(|v| v.as_str())))
        .filter(|n| *n >= 100)
        .max();
    let survival_secs = capture!(r"(?:存活时间|存活時間|生存时间|生存時間|survived):?([0-9:]+)")
        .and_then(card_time);
    let legend = if legend_dialogue(&text) {
        None
    } else {
        capture!(
            r"(?:传奇|傳奇|legend):?([a-zA-Z\p{Han}]+?)(?:击杀|擊殺|kills|伤害|傷害|damage|助攻|assists|第|#|$)"
        ).or_else(||capture!(
            "(Wraith|Horizon|Bangalore|Pathfinder|Bloodhound|Lifeline|Gibraltar|Valkyrie|Octane|Mirage|Caustic|Wattson|Crypto|Revenant|Loba|Rampart|Fuse|Seer|Ash|MadMaggie|Newcastle|Vantage|Catalyst|Ballistic|Conduit|Alter|Sparrow|恶灵|惡靈|地平线|地平線|班加罗尔|邦加羅爾|探路者|寻血猎犬|尋血獵犬|命脉|命脈|直布罗陀|直布羅陀|瓦尔基里|瓦爾基里|动力小子|動力小子|幻象|侵蚀|腐蝕|沃特森|密客|亡灵|亡靈|罗芭|蘿芭|兰伯特|兰帕特|轰哥|席尔|艾许|艾許|疯玛吉|瘋狂瑪吉|纽卡斯尔|万蒂奇|卡特莉丝|弹道|导管|变幻|雀鹰)"
        ))
    }
    .map(str::to_owned);
    let triple = capture!(
        r"(?:击杀|擊殺|kills)/(?:助攻|assists)/(?:击倒|擊倒|knocks|participations):?([0-9/,]+)(?:$|造成|伤害|傷害|damage|生存|存活|time)"
    )
    .and_then(card_counts);
    let kills = triple.map(|v| v[0]);
    let assists = triple.map(|v| v[1]);
    let third = triple.map(|v| v[2]);
    let participation = text.to_ascii_lowercase().contains("/participations");
    SummaryStats {
        knocks: third.filter(|_| !participation),
        placement,
        rank_tier,
        next_tier: None,
        rp_delta,
        rank_points,
        breakdown_total_rp: None,
        survival_secs,
        legend,
        kills: kills.or_else(|| num(capture!(r"(?:击杀|擊殺|kills):?([0-9]+)"))),
        assists: assists.or_else(|| num(capture!(r"(?:助攻|assists):?([0-9]+)"))),
        participations: third
            .filter(|_| participation)
            .or_else(|| num(capture!(r"(?:参与|參與|participations):?([0-9]+)"))),
        damage: capture!(r"(?:伤害|傷害|damage(?:dealt)?):?([0-9,]+)").and_then(card_damage),
        ..Default::default()
    }
}
#[test]
fn localized_screens() {
    for (summary, rank, tier) in [
        (
            "第3名 传奇：恶灵 击杀4 助攻2 参与1 伤害1620 存活时间12:34",
            "钻石 III 排位分 +128 总积分13110",
            "钻石 III",
        ),
        (
            "3/20 傳奇：惡靈 擊殺4 助攻2 參與1 傷害1620 生存時間12:34",
            "鑽石 III +128 積分 總積分 13110",
            "鑽石 III",
        ),
        (
            "#3 Legend: Wraith KILLS 4 ASSISTS 2 PARTICIPATIONS 1 DAMAGE 1620 SURVIVED 12:34",
            "Diamond III +128 RP Total RP 13,110",
            "Diamond III",
        ),
    ] {
        let mut s = semantic(summary);
        s.merge_from(&semantic(rank));
        assert_eq!(
            [
                s.placement,
                s.kills,
                s.assists,
                s.participations,
                s.damage,
                s.survival_secs,
                s.rp_delta,
                s.rank_points
            ],
            [3, 4, 2, 1, 1620, 754, 128, 13110].map(Some)
        );
        assert_eq!(s.rank_tier.as_deref(), Some(tier));
        assert!(s.legend.is_some());
    }
    assert_eq!(semantic("CHAMPION -45 RP").rp_delta, Some(-45));
    assert_eq!(semantic("冠军").placement, Some(1));
    assert_eq!(
        semantic("CHAMPION Wraith -45 RP").legend.as_deref(),
        Some("Wraith")
    );
    assert_eq!(semantic("入口费 -45 RP").rank_points, None);
    assert_eq!(
        semantic("白金 II +104 RP").rank_tier.as_deref(),
        Some("白金 II")
    );
    assert_eq!(semantic("-435 RP").rp_delta, None);
}

#[test]
fn squad_results() {
    for label in [
        "击杀 / 助攻 / 击倒",
        "擊殺 / 助攻 / 擊倒",
        "KILLS / ASSISTS / KNOCKS",
        "KILLS / ASSISTS / PARTICIPATIONS",
    ] {
        let s = semantic(&format!(
            "捍卫者 小队排名 第 1 xgboost {label} 5 / 5 / 5 造成伤害 1,800 生存时间 13:08"
        ));
        assert_eq!(
            (s.placement, s.kills, s.assists, s.damage, s.survival_secs),
            (Some(1), Some(5), Some(5), Some(1800), Some(788))
        );
        assert_eq!(s.knocks.is_some(), !label.ends_with("PARTICIPATIONS"));
        assert_eq!(s.knocks.or(s.participations), Some(5));
    }
    assert_eq!(semantic("捍卫者").placement, Some(1));
    assert_eq!(semantic("CHAMPION").placement, Some(1));
    for n in 1..=20 {
        assert_eq!(semantic(&format!("小队排名 第 {n}")).placement, Some(n));
    }
    let s = semantic("KILLS/ASSISTS/PARTICIPATIONS 2/3/4 TIME SURVIVED 13:08");
    assert_eq!(
        (s.kills, s.assists, s.participations, s.survival_secs),
        (Some(2), Some(3), Some(4), Some(788))
    );
}

#[test]
fn squad_ocr_isolates_player_and_merges_rank() {
    struct Screens;
    impl OcrBackend for Screens {
        fn read(&self, img: &GrayImage) -> io::Result<String> {
            Ok(match img.dimensions() {
                (2000, 1125) if img.get_pixel(0, 0)[0] == 0 => {
                    "小队排名 第 1 击杀/助攻/击倒 5/5/5 造成伤害 1,800 生存时间 13:08"
                }
                (2000, 1125) if img.get_pixel(0, 0)[0] == 1 => {
                    "Diamond III +128 RP Total RP 13,110"
                }
                _ => panic!("unexpected OCR region"),
            }
            .into())
        }
    }
    let img = GrayImage::new(2000, 1125);
    let mut stats = parse_summary_from_full_frame(&img, &Screens).unwrap();
    let rank = GrayImage::from_pixel(2000, 1125, image::Luma([1]));
    stats.merge_from(&parse_summary_from_full_frame(&rank, &Screens).unwrap());
    assert_eq!(
        (
            stats.placement,
            stats.kills,
            stats.assists,
            stats.damage,
            stats.survival_secs
        ),
        (Some(1), Some(5), Some(5), Some(1800), Some(788))
    );
    assert_eq!(
        (stats.rp_delta, stats.rank_points),
        (Some(128), Some(13110))
    );
}

#[test]
fn strict_card_rows() {
    assert_eq!(card_counts("11 / 9 / 14"), Some([11, 9, 14]));
    for bad in [
        "1V/1/1", "2/07/2", "1/0/017", "1//2", "1/2", "1/2/3/4", "1/2/3V", "-1/2/3", "1/2/3/",
    ] {
        assert_eq!(card_counts(bad), None, "{bad}");
    }
    assert_eq!(card_time("7:31"), Some(451));
    assert_eq!(card_time("12：05"), Some(725));
    for bad in [
        "7:1", "07:60", "07:31:2", "07:031", "7.31", "+7:31", "01:02v",
    ] {
        assert_eq!(card_time(bad), None, "{bad}");
    }
    for good in ["2103", "2，103", "2,103"] {
        assert_eq!(card_damage(good), Some(2103));
    }
    for bad in ["2,10", "2,,103", "2,1030", "02,103", "2,1,3", "2103V"] {
        assert_eq!(card_damage(bad), None);
    }
    for bad in ["2/07/2", "1/0/017", "1V/1/1", "1/2/3/4", "1/2/3V"] {
        let s = semantic(&format!("击杀/助攻/击倒 {bad}"));
        assert_eq!((s.kills, s.assists, s.knocks), (None, None, None));
    }
}

#[test]
fn merge_preserves_verified_delta_and_allows_trusted_correction() {
    let mut verified = SummaryStats {
        rp_delta: Some(80),
        rp_verified: true,
        ..Default::default()
    };
    verified.merge_from(&SummaryStats {
        rp_delta: Some(8),
        rp_verified: false,
        ..Default::default()
    });
    assert_eq!(verified.rp_delta, Some(80));
    assert!(verified.rp_verified);
    verified.merge_from(&SummaryStats {
        rp_delta: Some(90),
        rp_verified: true,
        ..Default::default()
    });
    assert_eq!(verified.rp_delta, Some(90));
    assert!(verified.rp_verified);
}

#[test]
fn real_2026_gold_iv_division_local_balance_is_preserved() {
    assert_eq!(absolute_rank_points(Some("黄金 IV"), Some(549)), Some(549));
    assert_eq!(absolute_rank_points(Some("黃金 IV"), Some(749)), Some(749));
    assert_eq!(absolute_rank_points(Some("Gold IV"), Some(750)), None);
}

#[test]
fn division_local_and_implausible_total_rp_are_rejected() {
    for (tier, points, expected) in [
        ("白金 III", 683, None),
        ("黄金 III", 442, None),
        ("Platinum I", 951, None),
        ("白金 I", 203, None),
        ("白金", 203, None),
        ("钻石 IV", 11203, None),
        ("钻石 IV", 11803, Some(11803)),
        ("钻石 IV", 999, None),
        ("钻石 IV", 12749, Some(12749)),
        ("大师", 15749, None),
        ("大师", 15750, Some(15750)),
    ] {
        assert_eq!(
            absolute_rank_points(Some(tier), Some(points)),
            expected,
            "{tier} {points}"
        );
    }
    assert_ne!(absolute_rank_points(Some("白金 I"), Some(203)), Some(203));
    assert_eq!(absolute_rank_points(None, Some(203)), None);
    assert_eq!(absolute_rank_points(None, Some(11203)), Some(11203));
    assert_eq!(
        semantic("参赛花费 -48 RP 赢得的排位点数 +207 RP").rp_delta,
        Some(207)
    );
    assert_eq!(
        semantic("参 赛 花 费 - 4 8 RP 击 杀 上 限 - 8 RP 赢 得 的 排 位 点 数 + 2 1 5 RP")
            .rp_delta,
        Some(215)
    );
    assert_eq!(
        semantic("参赛花费 -48 RP 击杀上限 -8 RP 排名 +10 RP").rp_delta,
        None
    );
}
