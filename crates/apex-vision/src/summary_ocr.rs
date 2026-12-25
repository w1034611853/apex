use crate::layout::{Pack, crop};
use image::{GrayImage, ImageFormat};
use std::{
    collections::BTreeMap,
    io::{self, Cursor, Write},
    process::{Command, Stdio},
};
pub trait OcrBackend {
    fn read(&self, img: &GrayImage) -> io::Result<String>;
}
pub struct Tesseract;
impl OcrBackend for Tesseract {
    fn read(&self, img: &GrayImage) -> io::Result<String> {
        let mut buf = Cursor::new(vec![]);
        img.write_to(&mut buf, ImageFormat::Png)
            .map_err(io::Error::other)?;
        let mut child = Command::new("tesseract")
            .args([
                "stdin",
                "stdout",
                "--psm",
                "7",
                "-c",
                "tessedit_char_whitelist=0123456789:+-",
            ])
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
        let (m, s) = s.split_once(':')?;
        let sec = s.parse::<i64>().ok()?;
        let min = m.parse::<i64>().ok()?;
        (min >= 0 && (0..60).contains(&sec)).then_some(())?;
        return min.checked_mul(60)?.checked_add(sec);
    }
    let s = if name == "placement" {
        s.split('/').next()?
    } else {
        s
    };
    let n = s.replace([',', '，'], "").parse::<i64>().ok()?;
    match name {
        "placement" => (1..=60).contains(&n).then_some(n),
        "rp_delta" => Some(n),
        "legend" => None,
        _ => (n >= 0).then_some(n),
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
        ("kills", "Kills 5", 5),
    ] {
        assert_eq!(parse_value(key, text), Some(n), "{text}");
    }
}
pub fn parse(
    img: &GrayImage,
    pack: &Pack,
    backend: &dyn OcrBackend,
) -> io::Result<BTreeMap<String, Option<i64>>> {
    pack.summary
        .iter()
        .map(|(name, &roi)| {
            let field =
                crop(img, roi).ok_or_else(|| io::Error::other(format!("invalid ROI {name}")))?;
            let value = backend
                .read(&field)
                .ok()
                .and_then(|s| parse_value(name, &s));
            Ok((name.clone(), value))
        })
        .collect()
}

pub struct AutoOcrBackend;
pub fn default_ocr_backend() -> AutoOcrBackend {
    AutoOcrBackend
}

impl OcrBackend for AutoOcrBackend {
    fn read(&self, img: &GrayImage) -> io::Result<String> {
        #[cfg(windows)]
        if let Ok(text) = WindowsOcrBackend.read(img) {
            if !text.is_empty() {
                return Ok(text);
            }
        }
        match Tesseract.read(img) {
            Ok(text) if !text.is_empty() => Ok(text),
            _ => Templates.read(img),
        }
    }
}

#[cfg(windows)]
pub struct WindowsOcrBackend;

#[cfg(windows)]
impl OcrBackend for WindowsOcrBackend {
    fn read(&self, img: &GrayImage) -> io::Result<String> {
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
            let result = engine
                .RecognizeAsync(&bitmap)
                .and_then(|op| op.join())
                .and_then(|r| r.Text());
            if let Ok(text) = result {
                let value: String = text.to_string().split_whitespace().collect();
                if !value.is_empty() {
                    return Ok(value.replace('：', ":"));
                }
            }
        }
        Err(io::Error::other("No usable Windows OCR result"))
    }
}
