//! Self bleedout strip or recap damage rows in the 1080p banner region.
use image::RgbImage;

pub fn visible(img: &RgbImage) -> bool {
    signal(img).is_some()
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Downed,
    Recap,
}
pub fn signal(img: &RgbImage) -> Option<Signal> {
    // SC recap: red damage header between two dark player cards,
    // with a second red header over the killer card.
    if img.width() >= 640 && img.width() * 9 == img.height() * 16 {
        let sample = |x: u32, y: u32| {
            img.get_pixel(x * img.width() / 640, y * img.height() / 360)
                .0
        };
        let red =
            |[r, g, b]: [u8; 3]| r > 65 && r > g.saturating_add(45) && r > b.saturating_add(35);
        if (69..=72).any(|y| (262..379).filter(|&x| red(sample(x, y))).count() > 75)
            && (465..525).filter(|&x| red(sample(x, 73))).count() > 40
            && (270..368)
                .filter(|&x| sample(x, 188).into_iter().max().unwrap() < 55)
                .count()
                > 85
        {
            return Some(Signal::Recap);
        }
    }
    let Some((x, y, w, h)) = crate::layout::bounds(
        img.width(),
        img.height(),
        [560. / 1920., 700. / 1080., 800. / 1920., 190. / 1080.],
    ) else {
        return None;
    };
    let (mut dark, mut white, mut red, mut count, mut line) = (0, 0, 0, 0, 0);
    let mut header = 0;
    for j in 0..h {
        let mut row = 0;
        for i in (0..w).step_by((w / 200).max(1) as usize) {
            let [r, g, b] = img.get_pixel(x + i, y + j).0;
            count += 1;
            header += i32::from(j * 6 < h && r.min(g).min(b) > 190);
            dark += i32::from(r.max(g).max(b) < 65);
            white += i32::from(r.min(g).min(b) > 190);
            if r > 75 && r.saturating_sub(g) > 35 && r.saturating_sub(b) > 20 {
                red += 1;
                if i < w / 2 {
                    row += 1;
                }
            }
        }
        if j * 100 > h * 88 {
            line = line.max(row);
        }
    }
    // A thin red bar below a bright prompt, or sparse white and red
    // damage entries against the nearly black recap panel.
    if white * 200 <= count || white * 10 >= count || red * 10 >= count {
        return None;
    }
    if line * 3 * h as i32 > count {
        Some(Signal::Downed)
    } else if header * 400 > count && dark * 100 > count * 83 && red * 200 > count {
        Some(Signal::Recap)
    } else {
        None
    }
}

#[derive(Default)]
pub struct Detector {
    last: Option<i64>,
    pending: Option<i64>,
}
impl Detector {
    /// Confirm on a second sample, backdate to onset and rearm after quiet time.
    pub fn feed(&mut self, ms: i64, img: &RgbImage, spectating: bool) -> Option<i64> {
        self.confirm(ms, spectating || visible(img))
    }
    pub fn confirm(&mut self, ms: i64, active: bool) -> Option<i64> {
        if !active {
            self.pending = None;
            return None;
        }
        let start = *self.pending.get_or_insert(ms);
        if start == ms {
            return None;
        }
        let old = self.last.replace(ms);
        old.is_none_or(|t| start - t >= 8000).then_some(start)
    }
}

#[test]
fn transition() {
    let mut detector = Detector::default();
    let mut img = RgbImage::new(640, 360);
    assert!(!visible(&img));
    for y in 234..239 {
        for x in 240..390 {
            img.put_pixel(
                x,
                y,
                image::Rgb(if x < 300 { [220, 40, 40] } else { [255; 3] }),
            );
        }
    }
    assert!(visible(&img));
    assert_eq!(detector.feed(0, &img, false), None);
    assert_eq!(detector.feed(250, &img, false), Some(0));
    assert_eq!(detector.feed(15000, &img, true), None);
    let blank = RgbImage::new(640, 360);
    detector.feed(15500, &blank, false);
    assert_eq!(detector.feed(16000, &img, false), None);
    assert_eq!(detector.feed(16250, &img, false), None);
    detector.feed(17000, &blank, false);
    detector.feed(26000, &img, false);
    assert_eq!(detector.feed(26250, &img, false), Some(26000));
}

#[test]
fn recap_requires_both_headers() {
    let mut img = RgbImage::new(640, 360);
    let red = image::Rgb([160, 12, 15]);
    for x in 262..379 {
        img.put_pixel(x, 70, red);
    }
    assert!(!visible(&img));
    for x in 465..525 {
        img.put_pixel(x, 73, red);
    }
    assert!(matches!(signal(&img), Some(Signal::Recap)));
}
