//! Per-life state and visual cues for self death, downing and respawn.
use image::RgbImage;

pub fn visible(img: &RgbImage) -> bool {
    signal(img).is_some()
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    Downed,
    Recap,
    Waiting,
    SquadEliminated,
    Placement,
}

fn sample(img: &RgbImage, x: u32, y: u32) -> [u8; 3] {
    // Result banners use a centered height-scaled canvas, including on ultrawide.
    let col = img.width() as i64 / 2 + (x as i64 - 960) * img.height() as i64 / 1080;
    img.get_pixel_checked(col as u32, y * img.height() / 1080)
        .map_or([0; 3], |p| p.0)
}

fn waiting(img: &RgbImage) -> bool {
    let (mut green, mut white) = (0, 0);
    for y in (325..405).step_by(3) {
        for x in (280..1640).step_by(4) {
            let [r, g, b] = sample(img, x, y);
            green += i32::from(g > 100 && g > r.saturating_add(25) && g > b.saturating_add(25));
            white += i32::from((830..1100).contains(&x) && r.min(g).min(b) > 180);
        }
    }
    green > 800 && white > 50
}

fn post_chrome(img: &RgbImage) -> bool {
    let [r, g, b] = img
        .get_pixel_checked(30 * img.height() / 1080, 45 * img.height() / 1080)
        .map_or([0; 3], |p| p.0);
    g > r.saturating_add(25) && g > b && b > r && (65..130).contains(&g)
}

fn squad_eliminated(img: &RgbImage) -> bool {
    if !post_chrome(img) {
        return false;
    }
    let (mut red, mut white) = (0, 0);
    for y in (140..215).step_by(3) {
        for x in (300..1620).step_by(4) {
            let [r, g, b] = sample(img, x, y);
            red += i32::from(r > 90 && r > g.saturating_add(45) && r > b.saturating_add(35));
            white += i32::from(
                (800..1120).contains(&x)
                    && r.min(g).min(b) > 180
                    && r.max(g).max(b) - r.min(g).min(b) < 60,
            );
        }
    }
    red > 1000 && white > 100
}

fn placement(img: &RgbImage) -> bool {
    if !post_chrome(img) {
        return false;
    }
    let white = |x: u32, y: u32| {
        let px = sample(img, x, y);
        px.into_iter().all(|v| v > 180)
            && px.into_iter().max().unwrap() - px.into_iter().min().unwrap() < 60
    };
    [770, 862, 958].into_iter().all(|x| {
        let count = (455..534)
            .step_by(3)
            .flat_map(|y| (x..x + 85).step_by(3).map(move |x| (x, y)))
            .filter(|&(x, y)| white(x, y))
            .count();
        (155..350).contains(&count)
    })
}

fn modern_recap(img: &RgbImage) -> bool {
    let (mut red, mut white, mut dark) = (0, 0, 0);
    for y in (160..350).step_by(2) {
        for x in (780..1220).step_by(2) {
            let [r, g, b] = sample(img, x, y);
            red += i32::from(
                y >= 200 && r > 65 && r > g.saturating_add(45) && r > b.saturating_add(35),
            );
            if y < 200 && (880..1040).contains(&x) {
                white += i32::from(r.min(g).min(b) > 180);
                dark += i32::from(r.max(g).max(b) < 55);
            }
        }
    }
    red > 3500 && (30..300).contains(&white) && dark > 100
}

pub fn signal(img: &RgbImage) -> Option<Signal> {
    if img.width() == 0 || img.height() == 0 {
        return None;
    }
    if img.height() >= 720 {
        if waiting(img) {
            return Some(Signal::Waiting);
        }
        if squad_eliminated(img) {
            return Some(Signal::SquadEliminated);
        }
        if placement(img) {
            return Some(Signal::Placement);
        }
        if modern_recap(img) {
            return Some(Signal::Recap);
        }
    }
    // SC recap: red damage header between two dark player cards,
    // with a second red header over the killer card.
    let sample640 = |x: u32, y: u32| sample(img, x * 3, y * 3);
    let red = |[r, g, b]: [u8; 3]| r > 65 && r > g.saturating_add(45) && r > b.saturating_add(35);
    if (69..=72).any(|y| (262..379).filter(|&x| red(sample640(x, y))).count() > 75)
        && (465..525).filter(|&x| red(sample640(x, 73))).count() > 40
        && (270..368)
            .filter(|&x| sample640(x, 188).into_iter().max().unwrap() < 55)
            .count()
            > 85
    {
        return Some(Signal::Recap);
    }
    let (x, y, w, h) = crate::layout::bounds(
        img.width(),
        img.height(),
        [560. / 1920., 700. / 1080., 800. / 1920., 190. / 1080.],
    )?;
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LifeState {
    #[default]
    Alive,
    Downed,
    Eliminated,
    Respawned,
}
#[derive(Clone, Copy)]
enum Pending {
    Downed(i64),
    Eliminated(i64),
}
#[derive(Default)]
pub struct LifeDetector {
    state: LifeState,
    pending: Option<Pending>,
    alive_since: Option<i64>,
    hud_since: Option<i64>,
    gameplay_ready: bool,
}
#[derive(Default, PartialEq, Eq, Debug)]
pub struct LifeEvents {
    pub downed: Option<i64>,
    pub death: Option<i64>,
}
impl LifeDetector {
    pub fn state(&self) -> LifeState {
        self.state
    }

    pub fn feed(
        &mut self,
        ms: i64,
        cue: Option<Signal>,
        spectating: bool,
        post: bool,
        in_match_hud: bool,
    ) -> LifeEvents {
        let mut out = LifeEvents::default();
        if in_match_hud {
            let start = *self.hud_since.get_or_insert(ms);
            self.gameplay_ready |= ms - start >= 5000 || ms >= 25000;
        } else {
            self.hud_since = None;
        }
        if !self.gameplay_ready {
            self.pending = None;
            self.alive_since = None;
            return out;
        }
        let eliminated = spectating
            || matches!(
                cue,
                Some(Signal::Waiting | Signal::SquadEliminated | Signal::Placement)
            )
            || post && cue == Some(Signal::Recap);
        if matches!(self.state, LifeState::Eliminated | LifeState::Respawned) {
            if in_match_hud && !spectating && !eliminated {
                self.state = LifeState::Respawned;
                let start = *self.alive_since.get_or_insert(ms);
                if ms - start >= 3000 {
                    self.state = LifeState::Alive;
                    self.alive_since = None;
                }
            } else {
                self.alive_since = None;
            }
            self.pending = None;
            return out;
        }
        if self.state == LifeState::Downed && in_match_hud && cue.is_none() && !spectating {
            let start = *self.alive_since.get_or_insert(ms);
            if ms - start >= 3000 {
                self.state = LifeState::Alive;
                self.alive_since = None;
            }
        } else if self.state != LifeState::Downed {
            self.alive_since = None;
        }
        let next = if eliminated {
            Some(Pending::Eliminated(ms))
        } else if cue == Some(Signal::Downed) && self.state == LifeState::Alive {
            Some(Pending::Downed(ms))
        } else {
            None
        };
        match (self.pending, next) {
            (Some(Pending::Eliminated(start)), Some(Pending::Eliminated(_))) if ms > start => {
                out.death = Some(start);
                self.state = LifeState::Eliminated;
                self.pending = None;
            }
            (Some(Pending::Downed(start)), Some(Pending::Downed(_))) if ms > start => {
                out.downed = Some(start);
                self.state = LifeState::Downed;
                self.pending = None;
            }
            (_, Some(pending)) => self.pending = Some(pending),
            (_, None) => self.pending = None,
        }
        out
    }
}

#[test]
fn one_life_counts_once_until_confirmed_respawn() {
    let mut life = LifeDetector::default();
    life.feed(0, None, false, false, true);
    life.feed(5000, None, false, false, true);
    assert_eq!(
        life.feed(6000, Some(Signal::Waiting), false, false, false)
            .death,
        None
    );
    assert_eq!(
        life.feed(6250, Some(Signal::Waiting), false, false, false)
            .death,
        Some(6000)
    );
    for t in [6500, 7000, 15000] {
        assert_eq!(life.feed(t, None, true, true, false).death, None);
    }
    for t in [16000, 17000, 18000] {
        life.feed(t, None, false, false, true);
        assert_eq!(life.state(), LifeState::Respawned);
    }
    life.feed(19000, None, false, false, true);
    assert_eq!(life.state(), LifeState::Alive);
    life.feed(20000, None, true, false, false);
    assert_eq!(
        life.feed(20250, None, true, false, false).death,
        Some(20000)
    );
}

#[test]
fn downed_is_not_death_and_enemy_wipe_is_not_an_input() {
    let mut life = LifeDetector::default();
    life.feed(0, None, false, false, true);
    life.feed(5000, None, false, false, true);
    life.feed(6000, Some(Signal::Downed), false, false, true);
    assert_eq!(
        life.feed(6250, Some(Signal::Downed), false, false, true)
            .downed,
        Some(6000)
    );
    assert_eq!(
        life.feed(6500, Some(Signal::Downed), false, false, true)
            .death,
        None
    );
    assert_eq!(life.state(), LifeState::Downed);
    let mut alive = LifeDetector::default();
    assert_eq!(
        alive.feed(0, None, false, false, true),
        LifeEvents::default()
    );
    assert_eq!(
        alive.feed(250, None, false, false, true),
        LifeEvents::default()
    );
}

#[test]
fn recap_requires_post_match_context() {
    let mut life = LifeDetector::default();
    life.feed(0, None, false, false, true);
    life.feed(5000, None, false, false, true);
    life.feed(6000, Some(Signal::Recap), false, false, true);
    life.feed(6250, Some(Signal::Recap), false, false, true);
    assert_eq!(life.state(), LifeState::Alive);
    life.feed(6500, Some(Signal::Recap), false, true, false);
    assert_eq!(
        life.feed(6750, Some(Signal::Recap), false, true, false)
            .death,
        Some(6500)
    );
}

#[test]
fn loading_cues_stay_silent_until_live_hud_is_confirmed() {
    let mut life = LifeDetector::default();
    for ms in (0..=25000).step_by(250) {
        assert_eq!(
            life.feed(ms, Some(Signal::Waiting), false, false, false),
            LifeEvents::default()
        );
    }
    life.feed(26000, None, false, false, true);
    life.feed(30000, None, false, false, true);
    assert_eq!(
        life.feed(30500, None, true, false, false),
        LifeEvents::default()
    );
    life.feed(31000, None, false, false, true);
    assert_eq!(
        life.feed(32000, None, true, false, false),
        LifeEvents::default()
    );
    assert_eq!(
        life.feed(32250, None, true, false, false).death,
        Some(32000)
    );
}

#[test]
fn downed_strip_still_works() {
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
}

#[test]
fn waiting_and_squad_banner_are_distinct() {
    let mut waiting_img = RgbImage::new(1920, 1080);
    for y in 330..400 {
        for x in 300..1600 {
            waiting_img.put_pixel(x, y, image::Rgb([70, 140, 45]));
        }
    }
    for y in 345..380 {
        for x in 850..1070 {
            waiting_img.put_pixel(x, y, image::Rgb([220; 3]));
        }
    }
    assert_eq!(signal(&waiting_img), Some(Signal::Waiting));
    let mut squad = RgbImage::new(1920, 1080);
    squad.put_pixel(30, 45, image::Rgb([50, 100, 70]));
    for y in 140..215 {
        for x in 300..1620 {
            squad.put_pixel(x, y, image::Rgb([150, 20, 20]));
        }
    }
    for y in 155..195 {
        for x in 830..1090 {
            squad.put_pixel(x, y, image::Rgb([220; 3]));
        }
    }
    assert_eq!(signal(&squad), Some(Signal::SquadEliminated));
}
