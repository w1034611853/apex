use super::{SummaryStats, semantic};
use crate::geometry::FrameGeometry;
#[derive(Clone, Debug)]
pub struct OcrBox {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
// Screen slot tests use the centered 16:9 canvas. Sub-image coordinates stay local.
pub(crate) fn reference_boxes(boxes: &mut [OcrBox], (w, h): (u32, u32)) {
    if h == 0 || w * 9 == h * 16 {
        return;
    }
    let scale = w as f32 * 9. / (h as f32 * 16.);
    for b in boxes {
        b.x = 0.5 + (b.x - 0.5) * scale;
        b.w *= scale;
    }
}
pub fn reference_boxes_with_geometry(boxes: &mut [OcrBox], geometry: FrameGeometry) {
    let (_, content_height) = geometry.content_size();
    if content_height == 0 {
        return;
    }
    for b in boxes {
        b.y = (b.y * geometry.frame_height as f32 - geometry.black_bars.top as f32)
            / content_height as f32;
        b.h *= geometry.frame_height as f32 / content_height as f32;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CalibrationPage {
    Summary,
    Ranked,
}

pub struct PageCalibrator {
    geometry: Option<FrameGeometry>,
    summary: (f32, f32),
    ranked: (f32, f32),
}

impl Default for PageCalibrator {
    fn default() -> Self {
        Self {
            geometry: None,
            summary: (0., 0.),
            ranked: (0., 0.),
        }
    }
}

impl PageCalibrator {
    pub fn calibrate(&mut self, boxes: &mut Vec<OcrBox>, geometry: FrameGeometry) {
        if self.geometry != Some(geometry) {
            self.geometry = Some(geometry);
            self.summary = (0., 0.);
            self.ranked = (0., 0.);
        }
        let page = match classify_ocr_screen(boxes) {
            OcrScreenKind::Summary => CalibrationPage::Summary,
            OcrScreenKind::Ranked => CalibrationPage::Ranked,
            _ => return,
        };
        let original = boxes.clone();
        let offset = match page {
            CalibrationPage::Summary => self.summary,
            CalibrationPage::Ranked => self.ranked,
        };
        if offset != (0., 0.) {
            shift_boxes(boxes, offset);
            if calibration_valid(boxes, page) {
                return;
            }
            boxes.clone_from(&original);
        }
        let Some(offset) = estimate_page_offset(boxes, page) else {
            return;
        };
        shift_boxes(boxes, offset);
        if calibration_valid(boxes, page) {
            match page {
                CalibrationPage::Summary => self.summary = offset,
                CalibrationPage::Ranked => self.ranked = offset,
            }
        } else {
            boxes.clone_from(&original);
        }
    }
}

fn shift_boxes(boxes: &mut [OcrBox], (dx, dy): (f32, f32)) {
    for b in boxes {
        b.x += dx;
        b.y += dy;
    }
}

fn calibration_valid(boxes: &[OcrBox], page: CalibrationPage) -> bool {
    match page {
        CalibrationPage::Summary => {
            let stats = parse_spatial_summary(boxes, None);
            stats.damage.is_some()
                || stats.kills.is_some()
                || stats.survival_secs.is_some()
                || stats.placement.is_some()
        }
        CalibrationPage::Ranked => {
            let mut stats = parse_spatial_summary(boxes, None);
            super::reconcile_ranked_page(&mut stats, true);
            stats.rp_verified
                && stats
                    .field_conflicts
                    .iter()
                    .all(|conflict| conflict.field != "rank_points")
        }
    }
}

fn estimate_page_offset(boxes: &[OcrBox], page: CalibrationPage) -> Option<(f32, f32)> {
    let mut candidates = Vec::new();
    for b in boxes {
        let key = b.key();
        let expected = match page {
            CalibrationPage::Ranked if has(&key, &["排位点数", "排位點數"]) => {
                Some((0.35, 0.15))
            }
            CalibrationPage::Ranked
                if has(&key, &["战斗RP总计", "戰鬥RP總計", "COMBATRPTOTAL"]) =>
            {
                Some((0.03, 0.59))
            }
            CalibrationPage::Ranked if has(&key, &["奖励RP总计", "獎勵RP總計", "BONUSRPTOTAL"]) => {
                Some((0.36, 0.59))
            }
            CalibrationPage::Ranked
                if has(&key, &["定级RP总计", "定級RP總計", "PLACEMENTRPTOTAL"]) =>
            {
                Some((0.70, 0.59))
            }
            CalibrationPage::Summary if has(&key, PLACE) => Some((0.65, 0.12)),
            CalibrationPage::Summary if has(&key, D) => Some((nearest_column(b.x), 0.40)),
            CalibrationPage::Summary if has(&key, K) => Some((nearest_column(b.x), 0.55)),
            _ => None,
        };
        if let Some((x, y)) = expected {
            let dx = (x - b.x).clamp(-0.03, 0.03);
            let dy = (y - b.y).clamp(-0.03, 0.03);
            candidates.push((dx, dy));
        }
    }
    for &a in &candidates {
        let agreeing: Vec<_> = candidates
            .iter()
            .copied()
            .filter(|b| (a.0 - b.0).abs() <= 0.012 && (a.1 - b.1).abs() <= 0.012)
            .collect();
        if agreeing.len() >= 2 {
            return Some((
                agreeing.iter().map(|v| v.0).sum::<f32>() / agreeing.len() as f32,
                agreeing.iter().map(|v| v.1).sum::<f32>() / agreeing.len() as f32,
            ));
        }
    }
    None
}

fn nearest_column(x: f32) -> f32 {
    [0.03, 0.36, 0.70]
        .into_iter()
        .min_by(|a, b| (x - a).abs().total_cmp(&(x - b).abs()))
        .unwrap()
}

#[test]
fn progress_slots_after_unstretch() {
    for w in [1440, 1728, 1920, 2560] {
        let mut boxes = [
            OcrBox::normalized(
                "+28".into(),
                [w as f32 / 2. - 118., 210., 108., 34.],
                (w, 1080),
            ),
            OcrBox::normalized(
                "10128RP".into(),
                [w as f32 / 2. - 115., 294., 100., 23.],
                (w, 1080),
            ),
        ];
        reference_boxes(&mut boxes, (w, 1080));
        assert!(ranked_progress(&boxes));
        assert_eq!(parse_spatial_summary(&boxes, None).rank_points, Some(10128));
    }
}

#[test]
fn geometry_mapping_normalizes_once_and_respects_black_bars() {
    let geometry = FrameGeometry::new(2560, 1080, crate::geometry::AspectMode::Native)
        .with_black_bars(crate::geometry::BlackBars {
            left: 320,
            ..Default::default()
        });
    let mut boxes = [OcrBox::normalized(
        "+28".into(),
        [1162.0, 210.0, 108.0, 34.0],
        (2560, 1080),
    )];
    reference_boxes(&mut boxes, (2560, 1080));
    reference_boxes_with_geometry(&mut boxes, geometry);
    let expected = 0.5 + (1162.0 / 2560.0 - 0.5) * (2560.0 * 9.0 / (1080.0 * 16.0));
    assert!((boxes[0].x - expected).abs() < 1e-6, "{}", boxes[0].x);
    assert!((boxes[0].w - 108.0 / 1920.0).abs() < 1e-6);
}

impl OcrBox {
    pub(crate) fn normalized(
        text: String,
        [x, y, w, h]: [f32; 4],
        (width, height): (u32, u32),
    ) -> Self {
        let (a, b) = (width as f32, height as f32);
        Self {
            text,
            x: x / a,
            y: y / b,
            w: w / a,
            h: h / b,
        }
    }
    fn center(&self) -> f32 {
        self.x + self.w / 2.
    }
    fn key(&self) -> String {
        self.text
            .split_whitespace()
            .collect::<String>()
            .to_ascii_uppercase()
            .replace('，', ",")
    }
}
// PSM 6 often returns all three squad cards in one line. Split large gutters
// before taking the union of the word rectangles.
pub(super) fn line(out: &mut Vec<OcrBox>, words: Vec<OcrBox>) {
    let start = out.len();
    for word in words {
        if out.len() > start
            && let Some(last) = out.last_mut()
            && word.x > last.x + last.w
            && word.x - last.x - last.w < 0.018
        {
            last.w = (last.x + last.w).max(word.x + word.w) - last.x;
            let bottom = (last.y + last.h).max(word.y + word.h);
            last.y = last.y.min(word.y);
            last.h = bottom - last.y;
            last.text.push(' ');
            last.text.push_str(&word.text);
        } else {
            out.push(word)
        }
    }
}
fn rejoin_split_words(boxes: &[OcrBox]) -> Vec<OcrBox> {
    let mut rows: Vec<Vec<OcrBox>> = vec![];
    for b in boxes {
        if let Some(row) = rows.iter_mut().find(|row| {
            row.first()
                .is_some_and(|first| (first.y - b.y).abs() < 0.016)
        }) {
            row.push(b.clone());
        } else {
            rows.push(vec![b.clone()]);
        }
    }
    let mut out = vec![];
    for mut row in rows {
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        line(&mut out, row);
    }
    out
}

#[test]
fn line_never_concatenates_overlapping_alternative_readings() {
    let word = |text: &str, x| OcrBox {
        text: text.into(),
        x,
        y: 0.30,
        w: 0.12,
        h: 0.02,
    };
    let mut joined = Vec::new();
    line(
        &mut joined,
        vec![
            word("MisakaMikoto008", 0.10),
            word("MisakaMikoto008", 0.101),
        ],
    );
    assert_eq!(joined.len(), 2);
    line(&mut joined, vec![word("hello", 0.5), word("world", 0.63)]);
    assert!(joined.iter().any(|b| b.text == "hello world"));
}

#[cfg(any(test, feature = "tesseract"))]
pub(super) fn tsv(raw: &str, size: (u32, u32)) -> Vec<OcrBox> {
    let mut rows = std::collections::BTreeMap::new();
    for row in raw.lines() {
        let f: Vec<_> = row.splitn(12, '\t').collect();
        if f.len() != 12 || f[0] != "5" || f[11].trim().is_empty() {
            continue;
        }
        let Ok(rect) = f[6..10]
            .iter()
            .map(|v| v.parse::<f32>())
            .collect::<Result<Vec<_>, _>>()
        else {
            continue;
        };
        rows.entry((f[2], f[3], f[4]))
            .or_insert_with(Vec::new)
            .push(OcrBox::normalized(
                f[11].into(),
                rect.try_into().unwrap(),
                size,
            ));
    }
    let mut out = vec![];
    for words in rows.into_values() {
        line(&mut out, words)
    }
    out
}
#[derive(Debug, PartialEq, Eq)]
pub enum OcrScreenKind {
    Summary,
    Ranked,
    PreMatch,
    Lobby,
    Unknown,
}
fn has(s: &str, keys: &[&str]) -> bool {
    keys.iter().any(|k| s.contains(k))
}
const K: &[&str] = &["击杀", "擊殺", "KILLS"];
const D: &[&str] = &["伤害", "傷害", "DAMAGE"];
const PLACE: &[&str] = &["小队排名", "小隊排名", "SQUADPLACED"];
const WIN: &[&str] = &["捍卫者", "捍衛者", "冠军", "冠軍", "CHAMPION"];
const RP: &[&str] = &["排位", "積分", "积分", "RP", "RANKED"];
const ENTRY_COST: &[&str] = &[
    "ENTRYCOST",
    "入场费",
    "入場費",
    "门票",
    "門票",
    "参赛花费",
    "參賽花費",
    "参赛费用",
    "參賽費用",
];
fn unsigned_balance(text: &str) -> Option<i64> {
    let digits = text.trim_end_matches("RP").replace(',', "");
    if digits.len() > 6 || !digits.bytes().all(|v| v.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}
fn balance_slot(b: &OcrBox) -> bool {
    (0.425..0.47).contains(&b.x) && (0.267..0.30).contains(&b.y)
}
fn change_slot(b: &OcrBox) -> bool {
    (0.425..0.49).contains(&b.x) && (0.18..0.225).contains(&b.y)
}
pub fn ranked_progress(boxes: &[OcrBox]) -> bool {
    let joined = rejoin_split_words(boxes);
    let boxes = joined.as_slice();
    boxes
        .iter()
        .any(|b| has(&b.key(), &["排位点数", "排位點數"]))
        || boxes
            .iter()
            .any(|b| balance_slot(b) && b.key().ends_with("RP"))
            && boxes
                .iter()
                .any(|b| change_slot(b) && b.key().starts_with(['+', '-', '−', '＋', '－']))
        || boxes.iter().any(|b| {
            (0.35..0.40).contains(&b.x) && (0.13..0.18).contains(&b.y) && b.key().contains("排位")
        }) && boxes
            .iter()
            .any(|b| (0.24..0.42).contains(&b.y) && b.x > 0.34 && b.key().contains("RP"))
}
pub fn classify_ocr_screen(boxes: &[OcrBox]) -> OcrScreenKind {
    let s = boxes.iter().map(OcrBox::key).collect::<Vec<_>>().join(" ");
    // A breakdown can list kills too. A ranked navigation tab by itself
    // is weaker evidence than the actual squad card labels.
    if ranked_progress(boxes) || ranked_breakdown_total(&rejoin_split_words(boxes)).is_some() {
        OcrScreenKind::Ranked
    } else if has(&s, &["大厅段位", "大廳段位", "小队段位", "小隊段位"])
        || has(&s, &["排位赛", "排位賽"]) && has(&s, ENTRY_COST)
    {
        OcrScreenKind::PreMatch
    } else if s.contains("ENTRYCOST") || (has(&s, RP) && semantic(&s).rp_delta.is_some()) {
        OcrScreenKind::Ranked
    } else if has(&s, WIN)
        || has(&s, PLACE)
        || has(&s, &["生存时间", "生存時間", "TIMESURVIVED"])
        || has(&s, &["击杀/助攻/击倒", "擊殺/助攻/擊倒", "KILLS/ASSISTS"])
    {
        OcrScreenKind::Summary
    } else if has(&s, &["LOBBY", "大厅", "大廳", "准备就绪", "READY"]) {
        OcrScreenKind::Lobby
    } else if has(&s, RP) || (semantic(&s).rank_tier.is_some() && s.contains(['+', '-', '−'])) {
        OcrScreenKind::Ranked
    } else {
        OcrScreenKind::Unknown
    }
}
fn nearby<'a, T>(
    label: &OcrBox,
    items: impl Iterator<Item = &'a OcrBox>,
    parse: impl Fn(&str) -> Option<T>,
) -> Option<T> {
    items
        .filter_map(|v| {
            let dx = v.x - label.x;
            let dy = v.y - label.y;
            if !(dy.abs() < 0.035 && dx >= 0. && dx <= label.w + 0.18
                || (0.0..=0.14).contains(&dy) && dx.abs() < 0.12)
            {
                return None;
            }
            Some((dx.hypot(dy), parse(&v.key())?))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|p| p.1)
}
fn signed_rp(text: &str) -> Option<i64> {
    let text = text.replace(['−', '–', '－'], "-").replace('＋', "+");
    let start = text.find(['+', '-'])?;
    semantic(&format!("{}RP", &text[start..])).rp_delta
}
fn rp_amount(text: &str) -> Option<i64> {
    static AMOUNT: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)([+-][0-9]+|[0-9]+)RP").unwrap());
    let text = text
        .replace([',', '，'], "")
        .replace(['−', '–', '－'], "-")
        .replace('＋', "+");
    AMOUNT
        .captures_iter(&text)
        .filter_map(|m| m.get(1)?.as_str().parse().ok())
        .next()
}

#[derive(Default)]
struct RankedBreakdown {
    combat: Option<i64>,
    bonus: Option<i64>,
    placement: Option<i64>,
}

fn ranked_breakdown(boxes: &[OcrBox]) -> RankedBreakdown {
    let labels: &[&[&str]] = &[
        &["战斗RP总计", "戰鬥RP總計", "COMBATRPTOTAL"],
        &["奖励RP总计", "獎勵RP總計", "BONUSRPTOTAL"],
        &[
            "定级RP总计",
            "定級RP總計",
            "PLACEMENTRPTOTAL",
            "ENTRYRPTOTAL",
        ],
    ];
    let mut totals = [None; 3];
    for (column, names) in labels.iter().enumerate() {
        let column_right = [0.34, 0.68, 1.01][column];
        let Some(label) = boxes.iter().find(|b| b.y > 0.45 && has(&b.key(), names)) else {
            continue;
        };
        let key = label.key();
        let inline = names
            .iter()
            .find_map(|name| key.split_once(name).map(|(_, after)| after))
            .and_then(rp_amount);
        totals[column] = inline.or_else(|| {
            boxes
                .iter()
                .filter(|b| {
                    b.x >= label.x
                        && b.x < column_right
                        && (b.y - label.y).abs() < 0.025
                        && !has(&b.key(), names)
                })
                .filter_map(|b| Some((b.x, rp_amount(&b.key())?)))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, value)| value)
        });
    }
    RankedBreakdown {
        combat: totals[0],
        bonus: totals[1],
        placement: totals[2],
    }
}

fn ranked_breakdown_total(boxes: &[OcrBox]) -> Option<i64> {
    let breakdown = ranked_breakdown(boxes);
    let total = breakdown.combat? + breakdown.bonus? + breakdown.placement?;
    (-150..=1000).contains(&total).then_some(total)
}

fn next_tier_progress(boxes: &[OcrBox]) -> Option<(String, i64)> {
    boxes
        .iter()
        .filter(|b| b.x > 0.48 && (0.32..0.44).contains(&b.y))
        .find_map(|target| {
            let tier = semantic(&target.text).rank_tier?;
            let remaining = rp_amount(&target.key()).or_else(|| {
                boxes
                    .iter()
                    .filter(|amount| {
                        amount.x >= 0.42
                            && amount.x < target.x
                            && (amount.y - target.y).abs() < 0.025
                    })
                    .filter_map(|amount| Some((target.x - amount.x, rp_amount(&amount.key())?)))
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, value)| value)
            })?;
            (1..=1000).contains(&remaining).then_some((tier, remaining))
        })
}

fn placement_details(boxes: &[OcrBox]) -> (Option<i64>, Option<i64>) {
    let mut score = None;
    let mut cost = None;
    for label in boxes.iter().filter(|b| b.x > 0.65 && b.y > 0.45) {
        let key = label.key();
        let target = if has(&key, ENTRY_COST) {
            &mut cost
        } else if has(&key, &["定级", "定級", "PLACEMENT"])
            && !has(&key, &["RP总计", "RP總計", "RPTOTAL"])
        {
            &mut score
        } else {
            continue;
        };
        *target = nearby(label, boxes.iter(), |text| rp_amount(text))
            .or_else(|| nearby_signed_rp(label, boxes.iter()));
    }
    (score, cost)
}

fn nearby_signed_rp<'a>(label: &OcrBox, items: impl Iterator<Item = &'a OcrBox>) -> Option<i64> {
    let mut candidates: Vec<_> = items
        .filter(|v| {
            let dx = v.x - label.x;
            let dy = v.y - label.y;
            (dy.abs() < 0.035 && dx >= 0. && dx <= label.w + 0.36)
                || ((0.0..=0.14).contains(&dy) && dx.abs() < 0.12)
        })
        .collect();
    candidates.sort_by(|a, b| a.y.total_cmp(&b.y).then_with(|| a.x.total_cmp(&b.x)));
    let mut rows: Vec<Vec<&OcrBox>> = vec![];
    for candidate in candidates {
        if let Some(row) = rows.iter_mut().find(|row| {
            row.first()
                .is_some_and(|first| (first.y - candidate.y).abs() < 0.016)
        }) {
            row.push(candidate);
        } else {
            rows.push(vec![candidate]);
        }
    }
    rows.sort_by(|a, b| {
        (a[0].y - label.y)
            .abs()
            .total_cmp(&(b[0].y - label.y).abs())
    });
    rows.into_iter().find_map(|mut row| {
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        let text = row
            .iter()
            .map(|v| v.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        signed_rp(&text)
    })
}
/// Use the same name match for the spatial parser and the fixed center ROI.
/// Prefer a full name over another squad member with a shared prefix.
pub fn player_column(boxes: &[OcrBox], hint: &str) -> Option<f32> {
    let name = hint
        .split_whitespace()
        .collect::<String>()
        .to_ascii_uppercase();
    if name.is_empty() {
        return None;
    }
    let headers = || boxes.iter().filter(|b| (0.22..0.55).contains(&b.y));
    headers()
        .find(|b| b.key() == name)
        .or_else(|| headers().find(|b| b.key().split_once(']').is_some_and(|(_, s)| s == name)))
        .or_else(|| {
            let mut candidates = headers().filter(|b| b.key().contains(&name));
            let first = candidates.next()?;
            (name.chars().count() >= 3 && candidates.next().is_none()).then_some(first)
        })
        .map(OcrBox::center)
}

pub fn squad_player_names(boxes: &[OcrBox]) -> Vec<String> {
    let joined = rejoin_split_words(boxes);
    let mut names = Vec::new();
    for b in joined.iter().filter(|b| (0.22..0.36).contains(&b.y)) {
        let name = b
            .text
            .trim()
            .rsplit_once(']')
            .map_or_else(|| b.text.trim(), |(_, name)| name)
            .split_whitespace()
            .collect::<String>();
        if name.is_empty()
            || names.iter().any(|old: &String| {
                normalized_name_for_roster(old) == normalized_name_for_roster(&name)
            })
        {
            continue;
        }
        names.push(name);
    }
    names
}

pub fn death_recap_player_name(boxes: &[OcrBox]) -> Option<String> {
    let joined = rejoin_split_words(boxes);
    let text = joined.iter().map(OcrBox::key).collect::<Vec<_>>().join(" ");
    if !has(&text, &["伤害记录", "傷害記錄", "DAMAGERECAP"]) {
        return None;
    }
    joined
        .iter()
        .find(|b| (0.03..0.12).contains(&b.x) && (0.20..0.27).contains(&b.y) && b.w < 0.25)
        .map(|b| {
            b.text
                .trim()
                .trim_matches(['|', '丨'])
                .split_whitespace()
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
}

pub fn summary_local_player_name(boxes: &[OcrBox]) -> Option<String> {
    let joined = rejoin_split_words(boxes);
    let mut candidates = joined.iter().filter(|b| {
        (0.22..0.36).contains(&b.y)
            && (0.37..0.63).contains(&b.center())
            && b.w < 0.28
            && !has(&b.key(), K)
            && !has(&b.key(), D)
            && !has(&b.key(), PLACE)
            && !has(&b.key(), &["生存时间", "生存時間", "TIMESURVIVED"])
    });
    let first = candidates.next()?;
    if candidates.next().is_some() {
        return None;
    }
    let name = first
        .text
        .trim()
        .rsplit_once(']')
        .map_or_else(|| first.text.trim(), |(_, name)| name)
        .split_whitespace()
        .collect::<String>();
    (!name.is_empty()).then_some(name)
}

fn normalized_name_for_roster(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub fn summary_player_name(boxes: &[OcrBox], hint: &str) -> Option<String> {
    fn name(b: &OcrBox) -> String {
        b.text
            .trim()
            .rsplit_once(']')
            .map_or_else(|| b.text.trim(), |(_, name)| name)
            .split_whitespace()
            .collect()
    }
    fn key(name: &str) -> String {
        name.split_whitespace()
            .collect::<String>()
            .to_ascii_uppercase()
    }
    fn distance(a: &str, b: &str) -> usize {
        let b = b.chars().collect::<Vec<_>>();
        let mut row = (0..=b.len()).collect::<Vec<_>>();
        for (i, a) in a.chars().enumerate() {
            let mut diagonal = row[0];
            row[0] = i + 1;
            for (j, &b) in b.iter().enumerate() {
                let above = row[j + 1];
                row[j + 1] = if a == b {
                    diagonal
                } else {
                    1 + diagonal.min(above).min(row[j])
                };
                diagonal = above;
            }
        }
        row[b.len()]
    }
    if let Some(x) = player_column(boxes, hint) {
        return boxes
            .iter()
            .find(|b| b.center() == x)
            .map(name)
            .filter(|name| !name.is_empty());
    }
    if !hint.chars().any(|c| matches!(c, '口' | '〇' | '丨' | '一')) {
        return None;
    }
    let hint = key(hint);
    let mut candidates = boxes
        .iter()
        .filter(|b| (0.22..0.55).contains(&b.y))
        .map(|b| (distance(&hint, &key(&name(b))), b))
        .collect::<Vec<_>>();
    let best = candidates.iter().map(|(distance, _)| *distance).min()?;
    candidates.retain(|(distance, _)| *distance == best);
    let [(_, best_box)] = candidates.as_slice() else {
        return None;
    };
    let best_name = name(best_box);
    let best_key = key(&best_name);
    let common_prefix = hint
        .chars()
        .zip(best_key.chars())
        .take_while(|(a, b)| a == b)
        .count();
    let length = hint.chars().count().max(best_key.chars().count());
    (common_prefix >= 3 && length > 0 && best * 100 <= length * 35).then_some(best_name)
}

fn summary_columns(boxes: &[OcrBox]) -> Vec<f32> {
    let mut anchors: Vec<_> = boxes
        .iter()
        .filter(|b| (0.22..=0.82).contains(&b.y) && (has(&b.key(), K) || has(&b.key(), D)))
        .map(OcrBox::center)
        .collect();
    anchors.sort_by(f32::total_cmp);
    let mut clusters: Vec<(f32, usize)> = vec![];
    for x in anchors {
        if let Some((c, n)) = clusters.last_mut()
            && x - *c < 0.12
        {
            *c = (*c * *n as f32 + x) / (*n + 1) as f32;
            *n += 1;
        } else {
            clusters.push((x, 1))
        }
    }
    clusters.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let mut columns: Vec<_> = clusters.into_iter().take(3).map(|(x, _)| x).collect();
    columns.sort_by(f32::total_cmp);
    columns
}

fn nearest_summary_column(columns: &[f32], x: f32) -> usize {
    columns
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| (*a - x).abs().total_cmp(&(*b - x).abs()))
        .unwrap()
        .0
}

fn local_summary_column(boxes: &[OcrBox], columns: &[f32], hint: Option<&str>) -> Option<usize> {
    if let Some(hint) = hint {
        let x = player_column(boxes, hint)?;
        let index = nearest_summary_column(columns, x);
        return ((columns[index] - x).abs() < 0.15).then_some(index);
    }
    let mut center = columns
        .iter()
        .enumerate()
        .filter(|(_, x)| (0.35..0.63).contains(*x));
    let (index, _) = center.next()?;
    center.next().is_none().then_some(index)
}

fn parse_summary_column(boxes: &[OcrBox], columns: &[f32], chosen: usize) -> SummaryStats {
    let mut stats = SummaryStats::default();
    let card = || {
        boxes.iter().filter(|b| {
            b.y >= 0.22
                && (b.center() - columns[chosen]).abs() < 0.15
                && nearest_summary_column(columns, b.center()) == chosen
        })
    };
    for b in card() {
        let key = b.key();
        let s = semantic(&b.text);
        if b.y + b.h / 2. <= 0.75 {
            stats.legend = stats.legend.or(s.legend);
        }
        if has(&key, K) {
            let triple = nearby(b, card(), super::card_counts);
            stats.kills = s.kills.or(triple.map(|v| v[0])).or(stats.kills);
            stats.assists = s.assists.or(triple.map(|v| v[1])).or(stats.assists);
            if key.contains("PARTICIPATIONS") {
                stats.participations = s.participations.or(triple.map(|v| v[2]))
            } else {
                stats.knocks = s.knocks.or(triple.map(|v| v[2]))
            }
        }
        if has(&key, D) {
            stats.damage = s
                .damage
                .or_else(|| {
                    nearby(
                        b,
                        card().filter(|v| {
                            (v.x - b.x).abs() < 0.045 && (-0.01..0.08).contains(&(v.y - b.y))
                        }),
                        super::card_damage,
                    )
                })
                .or(stats.damage)
        }
        if has(
            &key,
            &["生存时间", "生存時間", "存活时间", "存活時間", "SURVIVED"],
        ) {
            stats.survival_secs = s
                .survival_secs
                .or_else(|| nearby(b, card(), |v| super::parse_value("survival_time", v)))
                .or(stats.survival_secs)
        }
    }
    stats
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct SummarySquadMember {
    pub player_name: String,
    pub column: Option<u8>,
    pub legend: Option<String>,
    pub is_local: bool,
    pub kills: Option<i64>,
    pub assists: Option<i64>,
    pub knocks: Option<i64>,
    pub damage: Option<i64>,
    pub survival_time_s: Option<i64>,
}

pub fn parse_spatial_squad(
    boxes: &[OcrBox],
    local_player_hint: Option<&str>,
) -> Vec<SummarySquadMember> {
    let joined = rejoin_split_words(boxes);
    let boxes = joined.as_slice();
    if classify_ocr_screen(boxes) != OcrScreenKind::Summary {
        return Vec::new();
    }
    let columns = summary_columns(boxes);
    if columns.is_empty() {
        return Vec::new();
    }
    let local = local_summary_column(boxes, &columns, local_player_hint);
    columns
        .iter()
        .enumerate()
        .filter_map(|(index, &x)| {
            let name = boxes
                .iter()
                .filter(|b| {
                    (0.22..0.36).contains(&b.y)
                        && (b.center() - x).abs() < 0.15
                        && nearest_summary_column(&columns, b.center()) == index
                        && !has(&b.key(), K)
                        && !has(&b.key(), D)
                        && !has(&b.key(), PLACE)
                        && semantic(&b.text).legend.is_none()
                        && !has(&b.key(), &["生存时间", "生存時間", "TIMESURVIVED"])
                })
                .min_by(|a, b| (a.center() - x).abs().total_cmp(&(b.center() - x).abs()))?;
            let player_name = name
                .text
                .trim()
                .rsplit_once(']')
                .map_or_else(|| name.text.trim(), |(_, name)| name)
                .split_whitespace()
                .collect::<String>();
            if player_name.is_empty() {
                return None;
            }
            let stats = parse_summary_column(boxes, &columns, index);
            if [
                stats.kills,
                stats.assists,
                stats.knocks,
                stats.damage,
                stats.survival_secs,
            ]
            .into_iter()
            .all(|value| value.is_none())
            {
                return None;
            }
            Some(SummarySquadMember {
                player_name,
                column: Some((x * 3.).floor().clamp(0., 2.) as u8),
                legend: stats.legend,
                is_local: Some(index) == local,
                kills: stats.kills,
                assists: stats.assists,
                knocks: stats.knocks.or(stats.participations),
                damage: stats.damage,
                survival_time_s: stats.survival_secs,
            })
        })
        .collect()
}

pub fn parse_spatial_summary(boxes: &[OcrBox], local_player_hint: Option<&str>) -> SummaryStats {
    let joined = rejoin_split_words(boxes);
    let boxes = joined.as_slice();
    if classify_ocr_screen(boxes) == OcrScreenKind::PreMatch {
        return SummaryStats::default();
    }
    if let [b] = boxes
        && b.w == 1.
        && b.h == 1.
    {
        let mut stats = semantic(&b.text);
        stats.rank_points =
            super::absolute_rank_points(stats.rank_tier.as_deref(), stats.rank_points);
        return stats;
    }
    let mut stats = SummaryStats::default();
    let top = || boxes.iter().filter(|b| b.y < 0.30);
    if top().any(|b| has(&b.key(), WIN)) {
        stats.placement = Some(1)
    } else if let Some(p) = top().find(|b| has(&b.key(), PLACE) || b.key().starts_with(['第', '#']))
    {
        stats.placement = nearby(p, top().filter(|v| (v.y - p.y).abs() < 0.045), |s| {
            semantic(s)
                .placement
                .or_else(|| s.parse().ok())
                .filter(|n| (1..=60).contains(n))
        });
    }
    if classify_ocr_screen(boxes) == OcrScreenKind::Ranked {
        let breakdown = ranked_breakdown(boxes);
        stats.combat_rp = breakdown.combat;
        stats.bonus_rp = breakdown.bonus;
        stats.placement_rp = breakdown.placement;
        (stats.placement_score_rp, stats.entry_cost_rp) = placement_details(boxes);
        stats.breakdown_total_rp = ranked_breakdown_total(boxes);
        // Current RP is under the left edge of the bar. The right label is
        // the tier ceiling and the lower arrow shows the amount still needed.
        let total_labels = [
            "TOTALRP",
            "总RP",
            "總RP",
            "总排位分",
            "当前积分",
            "总积分",
            "總積分",
        ];
        stats.rank_points = boxes.iter().find_map(|b| {
            let key = b.key();
            let label = total_labels.iter().find(|label| key.contains(**label))?;
            let (_, number) = key.split_once(label)?;
            unsigned_balance(number.trim_start_matches([':', '：']))
                .or_else(|| nearby(b, boxes.iter(), unsigned_balance))
        });
        let explicit_total = stats.rank_points.is_some();
        // The SC progress panel also shows the next tier and its cost.
        // Only the signed amount above the change label is the match result.
        if ranked_progress(boxes) {
            stats.rank_points = stats.rank_points.or_else(|| {
                boxes
                    .iter()
                    .filter(|b| balance_slot(b))
                    .find_map(|b| unsigned_balance(&b.key()))
            });
            stats.top_rp_delta = boxes
                .iter()
                .filter(|b| change_slot(b))
                .find_map(|b| nearby_signed_rp(b, boxes.iter()));
            stats.rp_delta = stats.top_rp_delta.or(stats.breakdown_total_rp);
            stats.rank_tier = boxes
                .iter()
                .filter(|b| b.x < 0.50)
                .find_map(|b| semantic(&b.text).rank_tier);
            if let Some((next, remaining)) = next_tier_progress(boxes) {
                stats.next_tier = Some(next.clone());
                stats.remaining_rp = Some(remaining);
                let span = super::previous_rank_tier(&next)
                    .and_then(|tier| apex_rank::division_span(&tier));
                let local_is_progress = boxes
                    .iter()
                    .filter(|b| balance_slot(b))
                    .filter_map(|b| unsigned_balance(&b.key()))
                    .any(|local| span == Some(local + remaining));
                if local_is_progress && !explicit_total {
                    stats.rank_points = None;
                }
                stats.rank_tier = super::previous_rank_tier(&next).or(stats.rank_tier);
                if let Some(points) = super::next_tier_threshold(&next)
                    .and_then(|threshold| threshold.checked_sub(remaining))
                {
                    if stats.rank_points.is_some_and(|old| old != points) {
                        stats.field_conflicts.push(super::FieldConflict {
                            field: "rank_points",
                            code: "progress_balance_mismatch",
                            message: format!(
                                "当前积分与下一段位剩余 {remaining} RP 矛盾：进度反推为 {points} RP"
                            ),
                        });
                    }
                    stats.rank_points = Some(points);
                    let language = stats
                        .rank_tier
                        .as_deref()
                        .map_or_else(|| apex_rank::language_of(&next), apex_rank::language_of);
                    stats.rank_tier =
                        apex_rank::tier_for_points(points, language).or(stats.rank_tier);
                }
            }
            stats.rank_points =
                super::absolute_rank_points(stats.rank_tier.as_deref(), stats.rank_points);
            super::reconcile_ranked_page(&mut stats, false);
            return stats;
        }
        let fees: Vec<_> = boxes.iter().filter(|b| has(&b.key(), ENTRY_COST)).collect();
        let eligible = |b: &&OcrBox| {
            // The live rank badge shows a provisional change next to squad counts.
            !(b.x > 0.90 && b.y < 0.20)
                && !has(&b.key(), ENTRY_COST)
                && !fees.iter().any(|fee| {
                    (fee.y - b.y).abs() < 0.02 && (fee.x..=fee.x + fee.w + 0.18).contains(&b.x)
                })
        };
        for b in boxes.iter().filter(eligible) {
            let key = b.key();
            let parsed = semantic(&b.text);
            let tier_anchor = b.x < 0.50 && parsed.rank_tier.is_some();
            if tier_anchor {
                stats.rank_tier = parsed.rank_tier.clone().or(stats.rank_tier);
            }
            let final_change = tier_anchor
                || has(
                    &key,
                    &[
                        "赢得的排位点数",
                        "失去的排位点数",
                        "排位分变化",
                        "RANKEDPOINTS",
                        "TOTALRPCHANGE",
                    ],
                );
            if final_change {
                stats.rp_delta = parsed
                    .rp_delta
                    .or(stats.rp_delta)
                    .or_else(|| nearby_signed_rp(b, boxes.iter().filter(eligible)));
            }
            if stats.rank_points.is_none() && tier_anchor {
                stats.rank_points = parsed.rank_points.or_else(|| {
                    nearby(b, boxes.iter().filter(eligible), |v| {
                        unsigned_balance(v).filter(|n| *n >= 100)
                    })
                });
            }
        }
        stats.top_rp_delta = stats.top_rp_delta.or(stats.rp_delta);
        stats.rp_delta = stats.top_rp_delta.or(stats.breakdown_total_rp);
        stats.rank_points =
            super::absolute_rank_points(stats.rank_tier.as_deref(), stats.rank_points);
        super::reconcile_ranked_page(&mut stats, false);
        return stats;
    }
    let columns = summary_columns(boxes);
    if columns.is_empty() {
        return stats;
    }
    let Some(chosen) = local_summary_column(boxes, &columns, local_player_hint) else {
        return stats;
    };
    stats.merge_from(&parse_summary_column(boxes, &columns, chosen));
    stats
}
#[test]
fn spatial() {
    let bx = |x, y, t: &str| OcrBox {
        x,
        y,
        text: t.into(),
        w: 0.08,
        h: 0.02,
    };
    for text in ["14", "14/20", "#14"] {
        assert_eq!(
            parse_spatial_summary(
                &[
                    bx(0.65, 0.12, "小队排名"),
                    bx(0.73, 0.12, "第"),
                    bx(0.78, 0.12, text)
                ],
                None
            )
            .placement,
            Some(14)
        );
    }
    for text in ["5 RP", "7 RP", "9 RP"] {
        assert_eq!(
            parse_spatial_summary(&[bx(0.4, 0.3, text)], None).rank_points,
            None
        );
    }
    for points in ["59RP", "429 RP", "12,450RP"] {
        let actual = parse_spatial_summary(
            &[
                bx(0.44, 0.20, "-38"),
                bx(0.44, 0.23, "失去的排位点数"),
                bx(0.44, 0.277, points),
                bx(0.55, 0.277, "750RP"),
                bx(0.56, 0.37, "321RP"),
                bx(0.60, 0.37, "黄金 II"),
            ],
            None,
        );
        assert_eq!(actual.rank_points, Some(6429));
        assert_eq!(actual.rp_delta, Some(-38));
        assert_eq!(actual.rank_tier.as_deref(), Some("黄金 III"));
        assert_eq!(actual.next_tier.as_deref(), Some("黄金 II"));
    }
    let change = parse_spatial_summary(
        &[
            bx(0.44, 0.20, "-16"),
            bx(0.44, 0.23, "失去的排位点数"),
            bx(0.30, 0.37, "白金I"),
            bx(0.56, 0.37, "766RP"),
            bx(0.60, 0.37, "钻石IV"),
            bx(0.04, 0.6, "击杀"),
        ],
        None,
    );
    assert_eq!(
        (change.rp_delta, change.rank_tier, change.rank_points),
        (Some(-16), Some("白金 I".into()), Some(10984))
    );
    assert_eq!(
        parse_spatial_summary(&[bx(0.95, 0.10, "-48 RP")], None).rp_delta,
        None
    );
    let mut boxes = vec![bx(0.6, 0.1, "Squad placed"), bx(0.72, 0.1, "#4")];
    for (x, name, value, expected) in [
        (0.06, "Alice", "340", 340),
        (0.32, "Bob", "1,800", 1800),
        (0.61, "Cat", "500", 1800),
    ] {
        boxes.extend([
            bx(x, 0.3, name),
            bx(x, 0.4, "Damage dealt"),
            bx(x, 0.46, value),
            bx(x, 0.55, "Kills / Assists / Knocks"),
            bx(x, 0.6, "5 / 5 / 5"),
            bx(x, 0.7, "Time survived"),
            bx(x, 0.75, "13:08"),
        ]);
        let s = parse_spatial_summary(&boxes, None);
        if name == "Alice" {
            assert_eq!(
                (s.placement, s.damage, s.kills, s.assists, s.survival_secs),
                (Some(4), None, None, None, None)
            );
        } else {
            assert_eq!(
                (s.placement, s.damage, s.kills, s.assists, s.survival_secs),
                (Some(4), Some(expected), Some(5), Some(5), Some(788))
            );
        }
        assert_eq!(
            parse_spatial_summary(&boxes, Some("Alice")).damage,
            Some(340)
        );
    }
    boxes.push(bx(0.61, 0.30, "[TAG] 星 大"));
    boxes.insert(0, bx(0.06, 0.3, "星大派"));
    assert_eq!(
        parse_spatial_summary(&boxes, Some("星大")).damage,
        Some(500)
    );
    assert_eq!(
        classify_ocr_screen(&[bx(0., 0., "Lobby")]),
        OcrScreenKind::Lobby
    );
    assert_eq!(classify_ocr_screen(&[]), OcrScreenKind::Unknown);
    let ranked = [
        bx(0.1, 0.2, "Entry cost"),
        bx(0.22, 0.2, "-45 RP"),
        bx(0.1, 0.25, "参赛花费"),
        bx(0.22, 0.25, "-48 RP"),
        bx(0.1, 0.3, "击杀上限调整"),
        bx(0.22, 0.3, "-8 RP"),
        bx(0.1, 0.5, "Gold III +128"),
    ];
    assert_eq!(parse_spatial_summary(&ranked, None).rp_delta, Some(128));
    let r = parse_spatial_summary(
        &[
            bx(0.3, 0.2, "Diamond III"),
            bx(0.3, 0.25, "13,345"),
            bx(0.6, 0.4, "TOTAL RP CHANGE"),
            bx(0.7, 0.4, "-45"),
        ],
        None,
    );
    assert_eq!(
        (r.rank_tier.as_deref(), r.rank_points, r.rp_delta),
        (Some("Diamond III"), Some(13345), Some(-45))
    );
}

#[test]
fn next_tier_arrow_infers_current_rank_and_absolute_points() {
    let bx = |x, y, text: &str| OcrBox {
        text: text.into(),
        x,
        y,
        w: 0.08,
        h: 0.02,
    };
    for arrow in ["▶", ">", "▸", ""] {
        let stats = parse_spatial_summary(
            &[
                bx(0.44, 0.20, "-55"),
                bx(0.44, 0.23, "失去的排位点数"),
                bx(0.44, 0.277, "310RP"),
                bx(0.55, 0.277, "1000RP"),
                bx(0.55, 0.37, &format!("690 RP {arrow} 钻石 III")),
                bx(0.03, 0.59, "战斗 RP 总计"),
                bx(0.28, 0.59, "0 RP"),
                bx(0.36, 0.59, "奖励 RP 总计"),
                bx(0.61, 0.59, "0 RP"),
                bx(0.70, 0.59, "定级 RP 总计"),
                bx(0.93, 0.59, "-55 RP"),
            ],
            None,
        );
        assert_eq!(
            (
                stats.rank_tier.as_deref(),
                stats.next_tier.as_deref(),
                stats.rank_points,
                stats.breakdown_total_rp,
                stats.rp_delta,
            ),
            (
                Some("钻石 IV"),
                Some("钻石 III"),
                Some(12060),
                Some(-55),
                Some(-55)
            ),
            "{arrow}"
        );
        assert!(
            !stats
                .field_conflicts
                .iter()
                .any(|conflict| conflict.code == "progress_balance_mismatch")
        );
    }
}

#[test]
fn unicode_negative_amounts_are_normalized() {
    assert_eq!(signed_rp("底栏 −55"), Some(-55));
    assert_eq!(signed_rp("底栏 –55"), Some(-55));
    assert_eq!(rp_amount("−55RP"), Some(-55));
}

#[test]
fn next_tier_inversion_crosses_major_rank_boundaries() {
    let bx = |x, y, text: &str| OcrBox {
        text: text.into(),
        x,
        y,
        w: 0.12,
        h: 0.02,
    };
    for (next, current, remaining, points) in [
        ("钻石 IV", "白金 I", 690, 11060),
        ("白金 IV", "黄金 I", 250, 8000),
        ("大师", "钻石 I", 100, 15650),
        ("Diamond IV", "Platinum I", 690, 11060),
        ("Master", "Diamond I", 100, 15650),
    ] {
        let stats = parse_spatial_summary(
            &[
                bx(0.44, 0.20, "-16"),
                bx(0.44, 0.23, "失去的排位点数"),
                bx(0.44, 0.277, "310RP"),
                bx(0.55, 0.277, "1000RP"),
                bx(0.52, 0.37, &format!("{remaining} RP > {next}")),
            ],
            None,
        );
        assert_eq!(
            (
                stats.rank_tier.as_deref(),
                stats.next_tier.as_deref(),
                stats.rank_points,
            ),
            (Some(current), Some(next), Some(points)),
            "{next}"
        );
    }
}

#[test]
fn static_breakdown_total_preserves_top_mismatch_and_requires_all_columns() {
    let bx = |x, y, text: &str| OcrBox {
        text: text.into(),
        x,
        y,
        w: 0.08,
        h: 0.02,
    };
    let base = [
        bx(0.44, 0.20, "-5"),
        bx(0.44, 0.23, "失去的排位点数"),
        bx(0.44, 0.277, "310RP"),
        bx(0.55, 0.277, "1000RP"),
    ];
    let totals = |combat, bonus, placement| {
        vec![
            bx(0.03, 0.59, "战斗 RP 总计"),
            bx(0.28, 0.59, combat),
            bx(0.36, 0.59, "奖励 RP 总计"),
            bx(0.61, 0.59, bonus),
            bx(0.70, 0.59, "定级 RP 总计"),
            bx(0.93, 0.59, placement),
        ]
    };
    for (values, expected) in [
        (["20 RP", "30 RP", "-10 RP"], 40),
        (["0 RP", "0 RP", "-55 RP"], -55),
    ] {
        let boxes = base
            .iter()
            .cloned()
            .chain(totals(values[0], values[1], values[2]))
            .collect::<Vec<_>>();
        let stats = parse_spatial_summary(&boxes, None);
        assert_eq!(stats.breakdown_total_rp, Some(expected));
        assert_eq!(stats.top_rp_delta, Some(-5));
        assert_eq!(stats.rp_delta, Some(-5));
        assert!(!stats.rp_verified);
        assert_eq!(stats.field_conflicts[0].code, "rp_sum_mismatch");
    }
    let boxes = base
        .iter()
        .cloned()
        .chain(
            totals("20 RP", "30 RP", "-10 RP")
                .into_iter()
                .filter(|b| !b.text.contains("奖励") && b.text != "30 RP"),
        )
        .collect::<Vec<_>>();
    let stats = parse_spatial_summary(&boxes, None);
    assert_eq!(stats.breakdown_total_rp, None);
    assert_eq!(stats.rp_delta, Some(-5));
    let boxes = base
        .iter()
        .cloned()
        .chain(
            totals("20 RP", "30 RP", "-10 RP")
                .into_iter()
                .filter(|b| b.text != "30 RP"),
        )
        .collect::<Vec<_>>();
    let stats = parse_spatial_summary(&boxes, None);
    assert_eq!(stats.breakdown_total_rp, None);
    assert_eq!(stats.rp_delta, Some(-5));
}

#[test]
fn placement_detail_and_progress_conflicts_name_their_fields() {
    let mut stats = SummaryStats {
        top_rp_delta: Some(-55),
        combat_rp: Some(0),
        bonus_rp: Some(0),
        placement_rp: Some(-55),
        placement_score_rp: Some(20),
        entry_cost_rp: Some(-65),
        ..Default::default()
    };
    super::reconcile_ranked_page(&mut stats, true);
    assert!(!stats.rp_verified);
    assert_eq!(stats.field_conflicts[0].field, "placement_rp");
    assert_eq!(stats.field_conflicts[0].code, "placement_sum_mismatch");

    let bx = |x, y, text: &str| OcrBox {
        text: text.into(),
        x,
        y,
        w: 0.12,
        h: 0.02,
    };
    let balance_boxes = [
        bx(0.35, 0.15, "排位点数"),
        bx(0.44, 0.20, "-16"),
        bx(0.42, 0.277, "总积分 12000"),
    ];
    assert_eq!(
        parse_spatial_summary(&balance_boxes, None).rank_points,
        Some(12000)
    );
    let stats = parse_spatial_summary(
        &[
            bx(0.35, 0.15, "排位点数"),
            bx(0.44, 0.20, "-16"),
            bx(0.44, 0.23, "失去的排位点数"),
            bx(0.42, 0.277, "总积分 12000"),
            bx(0.56, 0.37, "321 RP > 黄金 II"),
        ],
        None,
    );
    assert!(
        stats
            .field_conflicts
            .iter()
            .any(|conflict| conflict.code == "progress_balance_mismatch"
                && conflict.field == "rank_points"),
        "{stats:#?}"
    );
}

#[test]
fn page_calibration_is_constraint_checked_and_reset_by_geometry() {
    let bx = |x, y, text: &str| OcrBox {
        text: text.into(),
        x,
        y,
        w: 0.08,
        h: 0.02,
    };
    let ranked = || {
        vec![
            bx(0.35, 0.15, "排位点数"),
            bx(0.44, 0.20, "-55"),
            bx(0.44, 0.23, "失去的排位点数"),
            bx(0.03, 0.59, "战斗 RP 总计"),
            bx(0.28, 0.59, "0 RP"),
            bx(0.36, 0.59, "奖励 RP 总计"),
            bx(0.61, 0.59, "0 RP"),
            bx(0.70, 0.59, "定级 RP 总计"),
            bx(0.93, 0.59, "-55 RP"),
        ]
    };
    let geometry = FrameGeometry::new(1920, 1080, crate::geometry::AspectMode::Native);
    let mut calibrator = PageCalibrator::default();
    let mut shifted = ranked();
    shift_boxes(&mut shifted, (0.01, 0.01));
    calibrator.calibrate(&mut shifted, geometry);
    assert!((shifted[0].x - 0.35).abs() < 1e-6);
    assert!((shifted[3].y - 0.59).abs() < 1e-6);

    let mut unchanged = ranked();
    calibrator.calibrate(&mut unchanged, geometry);
    assert!((unchanged[0].x - 0.34).abs() < 1e-6);
    let new_geometry = FrameGeometry::new(2560, 1440, crate::geometry::AspectMode::Native);
    calibrator.calibrate(&mut unchanged, new_geometry);
    assert!((unchanged[0].x - 0.35).abs() < 1e-6);

    let mut invalid = ranked();
    invalid[1].text = "-54".into();
    shift_boxes(&mut invalid, (0.01, 0.01));
    calibrator.calibrate(&mut invalid, geometry);
    assert!((invalid[0].x - 0.36).abs() < 1e-6);

    let mut summary = vec![
        bx(0.66, 0.13, "小队排名"),
        bx(0.75, 0.13, "#4"),
        bx(0.37, 0.41, "伤害"),
        bx(0.40, 0.47, "1800"),
        bx(0.37, 0.56, "击杀 / 助攻 / 击倒"),
        bx(0.40, 0.61, "5 / 5 / 5"),
    ];
    PageCalibrator::default().calibrate(&mut summary, geometry);
    assert_eq!(parse_spatial_summary(&summary, None).damage, Some(1800));
    assert!((summary[0].x - 0.65).abs() < 1e-6);
}

#[test]
#[ignore = "requires APEX_RANKED_JPEG and the embedded PP-OCR model"]
fn real_ranked_progress_reads_current_tier_and_static_delta() {
    use super::OcrBackend;

    let img = image::open(std::env::var("APEX_RANKED_JPEG").unwrap())
        .unwrap()
        .to_rgb8();
    let boxes = crate::ppocr::PpOcrBackend.recognize_boxes(&img).unwrap();
    let mut stats = parse_spatial_summary(&boxes, None);
    super::reconcile_ranked_page(&mut stats, true);
    println!("{stats:#?}");
    assert!(stats.rp_verified, "{:?}", stats.field_conflicts);
    assert_eq!(stats.rank_tier.as_deref(), Some("钻石 IV"));
    assert_eq!(stats.next_tier.as_deref(), Some("钻石 III"));
    assert_eq!(stats.rank_points, Some(12060));
    assert_eq!(stats.breakdown_total_rp, Some(-55));
    assert_eq!(stats.rp_delta, Some(-55));
}

#[test]
fn windows_ocr_split_ranked_tokens_keep_final_rp_delta() {
    fn row(x: f32, y: f32, step: f32, w: f32, texts: &[&str]) -> Vec<OcrBox> {
        texts
            .iter()
            .enumerate()
            .map(|(i, text)| OcrBox {
                text: (*text).into(),
                x: x + i as f32 * step,
                y,
                w,
                h: 0.02,
            })
            .collect()
    }
    let mut progress = row(0.35, 0.15, 0.01, 0.008, &["排", "位", "点", "数"]);
    progress.extend(row(0.44, 0.20, 0.026, 0.005, &["+", "2", "1", "5"]));
    progress.extend(row(
        0.10,
        0.25,
        0.012,
        0.009,
        &["参", "赛", "花", "费", "-", "4", "8"],
    ));
    progress.extend(row(
        0.10,
        0.30,
        0.012,
        0.009,
        &["击", "杀", "上", "限", "-", "8"],
    ));
    progress.extend(row(
        0.44,
        0.277,
        0.01,
        0.008,
        &["1", "2", "4", "5", "0", "R", "P"],
    ));
    assert!(ranked_progress(&progress));
    assert_eq!(parse_spatial_summary(&progress, None).rp_delta, Some(215));

    let mut breakdown = row(
        0.10,
        0.20,
        0.012,
        0.009,
        &["参", "赛", "花", "费", "-", "4", "8"],
    );
    breakdown.extend(row(
        0.10,
        0.30,
        0.012,
        0.009,
        &["击", "杀", "上", "限", "-", "8"],
    ));
    breakdown.extend(row(
        0.10,
        0.50,
        0.012,
        0.009,
        &["排", "位", "分", "变", "化"],
    ));
    breakdown.extend(row(0.30, 0.50, 0.026, 0.005, &["+", "2", "1", "5"]));
    let stats = parse_spatial_summary(&breakdown, None);
    assert_eq!(stats.rp_delta, Some(215));
    assert_ne!(stats.rp_delta, Some(-48));
    assert_ne!(stats.rp_delta, Some(-8));
}

#[test]
fn summary_name_upgrades_noisy_legend_select_reading() {
    let bx = |x, y, text: &str| OcrBox {
        x,
        y,
        text: text.into(),
        w: 0.08,
        h: 0.02,
    };
    let boxes = [
        bx(0.08, 0.3, "OtherPlayer"),
        bx(0.46, 0.3, "MisakaMikoto6606"),
        bx(0.80, 0.3, "ThirdPlayer"),
    ];
    assert_eq!(
        summary_player_name(&boxes, "MisakaMoto86口6").as_deref(),
        Some("MisakaMikoto6606")
    );
    assert_eq!(
        summary_player_name(&boxes, "MisakaMikoto6606").as_deref(),
        Some("MisakaMikoto6606")
    );
    assert_eq!(
        summary_local_player_name(&boxes).as_deref(),
        Some("MisakaMikoto6606")
    );
    assert_eq!(summary_local_player_name(&boxes[..1]), None);
}

#[test]
fn death_recap_reads_the_left_self_card_without_a_hint() {
    let bx = |x, y, text: &str| OcrBox {
        x,
        y,
        text: text.into(),
        w: 0.1,
        h: 0.02,
    };
    let boxes = [
        bx(0.48, 0.15, "伤害记录"),
        bx(0.055, 0.225, "MisakaMikoto008|"),
        bx(0.74, 0.225, "Pathfinder1981"),
    ];
    assert_eq!(
        death_recap_player_name(&boxes).as_deref(),
        Some("MisakaMikoto008")
    );
    assert_eq!(death_recap_player_name(&boxes[1..]), None);
}

#[test]
#[ignore = "requires APEX_DEATH_RECAP_JPEG and Tesseract"]
fn real_death_recap_reads_self_name_without_legend_select() {
    let img = image::open(std::env::var("APEX_DEATH_RECAP_JPEG").unwrap())
        .unwrap()
        .to_rgb8();
    let boxes = super::OcrBackend::recognize_boxes(&super::Tesseract, &img).unwrap();
    assert_eq!(
        death_recap_player_name(&boxes).as_deref(),
        Some("MisakaMikoto008")
    );
}

#[test]
fn subtitles_are_not_legend_names() {
    let bx = |y, t: &str| OcrBox {
        x: 0.42,
        y,
        text: t.into(),
        w: 0.16,
        h: 0.02,
    };
    for subtitle in [
        bx(0.82, "疯玛吉：去那里。"),
        bx(0.50, "疯玛吉:去那里。"),
        bx(0.82, "疯玛吉"),
        bx(0.5, "队友：疯玛吉来了"),
    ] {
        let stats = parse_spatial_summary(
            &[
                bx(0.40, "造成伤害"),
                bx(0.46, "664"),
                bx(0.30, "传奇：动力小子"),
                subtitle.clone(),
            ],
            None,
        );
        assert_eq!(stats.legend.as_deref(), Some("动力小子"));
        let stats = parse_spatial_summary(&[bx(0.40, "造成伤害"), bx(0.46, "664"), subtitle], None);
        assert_eq!(stats.legend, None);
    }
    assert_eq!(semantic("疯玛吉：去那里。").legend, None);
}

#[test]
#[ignore = "requires APEX_CHAMPION_JPEG and Tesseract"]
fn champion_jpeg() {
    use super::OcrBackend;
    let img = image::open(std::env::var("APEX_CHAMPION_JPEG").unwrap())
        .unwrap()
        .to_rgb8();
    let b = super::Tesseract.recognize_boxes(&img).unwrap();
    let s = parse_spatial_summary(&b, None);
    println!("{s:?}");
    assert_eq!(
        (s.placement, s.kills, s.assists, s.damage, s.survival_secs),
        (Some(1), Some(5), Some(5), Some(1800), Some(788)),
        "{b:?}"
    );
}

#[test]
fn summary_name_confirmation_does_not_merge_distinct_accounts() {
    let bx = |x, text: &str| OcrBox {
        text: text.into(),
        x,
        y: 0.30,
        w: 0.16,
        h: 0.03,
    };
    let boxes = [
        bx(0.06, "星大派大星ovo"),
        bx(0.38, "MisakaMikoto008"),
        bx(0.70, "SpIkEN9Zzz"),
    ];
    assert_eq!(
        summary_player_name(&boxes, "MisakaMikoto008").as_deref(),
        Some("MisakaMikoto008")
    );
    assert_eq!(summary_player_name(&boxes, "MisakaMikoto6606"), None);
    assert_eq!(player_column(&boxes, "MisakaMikoto6606"), None);
    assert!(player_column(&boxes, "MisakaMikoto008").is_some());
}

#[test]
fn pre_match_loading_rp_is_never_a_match_result() {
    let bx = |x, y, text: &str| OcrBox {
        text: text.into(),
        x,
        y,
        w: 0.16,
        h: 0.03,
    };
    let loading = [
        bx(0.02, 0.04, "排位赛 世界尽头"),
        bx(0.02, 0.12, "小队段位：白金 MisakaMikoto6606"),
        bx(0.02, 0.82, "大厅段位：白金 I"),
        bx(0.04, 0.87, "203 RP"),
        bx(0.82, 0.87, "参赛花费：48 RP"),
    ];
    assert_eq!(classify_ocr_screen(&loading), OcrScreenKind::PreMatch);
    assert_eq!(
        parse_spatial_summary(&loading, None),
        SummaryStats::default()
    );
}

#[test]
fn fallback_tsv_keeps_three_distinct_player_columns() {
    let mut tsv_rows = String::new();
    for (col, name, damage) in [
        (100, "Alpha", "340"),
        (400, "Bravo", "1800"),
        (700, "Charlie", "500"),
    ] {
        for (y, text) in [(300, name), (400, "Damage dealt"), (460, damage)] {
            tsv_rows += &format!("5\t1\t{col}\t1\t{y}\t1\t{col}\t{y}\t80\t20\t99\t{text}\n");
        }
    }
    let boxes = tsv(&tsv_rows, (1000, 1000));
    assert_eq!(boxes.len(), 9);
    for (hint, damage) in [("Alpha", 340), ("Bravo", 1800), ("Charlie", 500)] {
        assert_eq!(
            parse_spatial_summary(&boxes, Some(hint)).damage,
            Some(damage)
        );
    }
}

#[test]
fn unequal_progress_boundaries() {
    let bx = |x, y, text: &str| OcrBox {
        text: text.into(),
        x,
        y,
        w: 0.08,
        h: 0.02,
    };
    for (next, local, span, left, total) in [
        ("白金 II", 310, 750, 440, 9310),
        ("白银 I", 310, 500, 190, 4310),
        ("青铜 IV", 110, 250, 140, 860),
    ] {
        let mut stats = parse_spatial_summary(
            &[
                bx(0.44, 0.20, "-55"),
                bx(0.44, 0.23, "失去的排位点数"),
                bx(0.44, 0.277, &format!("{local}RP")),
                bx(0.55, 0.277, &format!("{span}RP")),
                bx(0.55, 0.37, &format!("{left} RP > {next}")),
                bx(0.03, 0.59, "战斗 RP 总计"),
                bx(0.28, 0.59, "0 RP"),
                bx(0.36, 0.59, "奖励 RP 总计"),
                bx(0.61, 0.59, "0 RP"),
                bx(0.70, 0.59, "定级 RP 总计"),
                bx(0.93, 0.59, "-55 RP"),
            ],
            None,
        );
        super::reconcile_ranked_page(&mut stats, true);
        assert_eq!(stats.rank_points, Some(total), "{next}");
        assert!(
            stats.field_conflicts.is_empty() && stats.rp_verified,
            "{stats:?}"
        );
    }
}

#[test]
fn summary_squad_reads_all_visible_cards_without_changing_local_stats() {
    let bx = |x, y, text: &str| OcrBox {
        x,
        y,
        text: text.into(),
        w: 0.12,
        h: 0.02,
    };
    let mut boxes = vec![bx(0.65, 0.12, "小队排名"), bx(0.78, 0.12, "#4")];
    for (x, name, legend, counts, damage, time) in [
        (0.06, "Alpha", "Wraith", "2 / 1 / 3", "340", "10:01"),
        (0.37, "Bravo", "Horizon", "5 / 4 / 6", "1,800", "13:08"),
        (0.68, "Charlie", "Lifeline", "1 / 2 / 1", "500", "08:02"),
    ] {
        boxes.extend([
            bx(x, 0.30, name),
            bx(x, 0.34, &format!("传奇：{legend}")),
            bx(x, 0.40, "伤害"),
            bx(x, 0.46, damage),
            bx(x, 0.55, "击杀 / 助攻 / 击倒"),
            bx(x, 0.60, counts),
            bx(x, 0.70, "生存时间"),
            bx(x, 0.75, time),
        ]);
    }
    for missing in [0.06, 0.37] {
        let partial: Vec<_> = boxes.iter().filter(|b| b.x != missing).cloned().collect();
        let cards = parse_spatial_squad(&partial, Some("Bravo"));
        assert_eq!(cards.len(), 2);
        for card in cards {
            assert_eq!(
                card.column,
                Some(match card.player_name.as_str() {
                    "Alpha" => 0,
                    "Bravo" => 1,
                    "Charlie" => 2,
                    _ => panic!(),
                })
            );
        }
    }
    for limit in [0.6, 1.0] {
        let partial: Vec<_> = boxes
            .iter()
            .filter(|b| b.x < limit && !(b.x == 0.37 && (b.y == 0.40 || b.y == 0.55)))
            .cloned()
            .collect();
        let missing = parse_spatial_summary(&partial, Some("Bravo"));
        assert_eq!((missing.kills, missing.damage), (None, None));
        assert!(
            parse_spatial_squad(&partial, Some("Bravo"))
                .iter()
                .all(|m| !m.is_local)
        );
    }
    let local = parse_spatial_summary(&boxes, Some("Bravo"));
    assert_eq!(
        (
            local.kills,
            local.assists,
            local.knocks,
            local.damage,
            local.survival_secs
        ),
        (Some(5), Some(4), Some(6), Some(1800), Some(788))
    );
    let squad = parse_spatial_squad(&boxes, Some("Bravo"));
    assert_eq!(squad.len(), 3);
    assert_eq!(squad.iter().filter(|member| member.is_local).count(), 1);
    assert_eq!(squad[0].player_name, "Alpha");
    assert_eq!(
        (squad[0].damage, squad[0].survival_time_s),
        (Some(340), Some(601))
    );
    assert_eq!(squad[1].legend.as_deref(), Some("Horizon"));
    assert_eq!(
        (squad[1].kills, squad[1].assists, squad[1].knocks),
        (Some(5), Some(4), Some(6))
    );
    assert_eq!(squad[2].player_name, "Charlie");

    boxes.retain(|b| b.x < 0.60 || b.y < 0.22);
    let duo = parse_spatial_squad(&boxes, Some("Bravo"));
    assert_eq!(duo.len(), 2);
    assert!(duo.iter().all(|member| member.player_name != "Charlie"));

    let name_only = [bx(0.37, 0.30, "Bravo"), bx(0.37, 0.40, "伤害")];
    assert!(parse_spatial_squad(&name_only, Some("Bravo")).is_empty());
}
