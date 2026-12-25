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
            let s = backend.read(&field)?;
            let value = if name == "survival_time" {
                s.split_once(':').and_then(|(m, s)| {
                    let sec = s.parse::<i64>().ok()?;
                    let min = m.parse::<i64>().ok()?;
                    (min >= 0 && (0..60).contains(&sec)).then_some(())?;
                    min.checked_mul(60)?.checked_add(sec)
                })
            } else {
                s.parse().ok()
            };
            Ok((name.clone(), value))
        })
        .collect()
}
