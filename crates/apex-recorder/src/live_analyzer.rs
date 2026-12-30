//! A completed snapshot never waits for inference, GPU readback or video decoding.
use crate::trajectory::{Actor, TrajectoryTracker};
use anyhow::Result;
use apex_events::{
    derive::derive, detect::Detector, events::EventTracker, models::FrameResult, profile::Profile,
};
use apex_pipeline::{align, calibrated_zone, hud};
use apex_store::{CombatEvent, Match, Review, Stats, Store};
use apex_vision::{
    calibration::RingCalibrator,
    game_mode::GameMode,
    geometry::{AspectMode, BlackBarVotes, FrameGeometry, unstretch_gray, unstretch_roi_rgb},
    hud_counter::{self, HudCounterTracker, HudDeltaEvent},
    layout::{self, Pack},
    legend, map_name, minimap, ring, spectator,
    summary_ocr::{self, SummaryStats},
};
use image::{
    GrayImage, RgbImage,
    imageops::{self, Triangle},
};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, SyncSender, sync_channel},
    },
    thread,
};

#[derive(Default)]
struct FieldVotes(std::collections::BTreeMap<i64, [u8; 3]>);
impl FieldVotes {
    fn choose(
        &mut self,
        readings: [Option<i64>; 3],
        live: Option<i64>,
        damage: bool,
    ) -> Option<i64> {
        // Cap each source's repetition bonus. Reprocessing the same clipped
        // left edge cannot outvote independent full-frame and HUD agreement.
        for (source, value) in readings.into_iter().enumerate() {
            if let Some(v) = value.filter(|v| (0..=if damage { 30000 } else { 60 }).contains(v)) {
                let count = &mut self.0.entry(v).or_default()[source];
                *count = (*count + 1).min(2);
            }
        }
        self.0
            .iter()
            .filter_map(|(&v, &[full, roi, shape])| {
                let close = live.is_none_or(|old| {
                    old == v
                        || damage
                            && old.abs_diff(v)
                                <= if v < old {
                                    (old / 10).max(100)
                                } else {
                                    (old / 5).max(450)
                                } as u64
                });
                if !close
                    && shape == 0
                    && (full == 0 || roi == 0)
                    && !(damage && full.max(roi) == 2)
                {
                    return None;
                }
                let score = full
                    + 2 * u8::from(full > 0)
                    + roi
                    + u8::from(roi > 0)
                    + shape
                    + 9 * u8::from(shape > 0)
                    + 4 * u8::from(live == Some(v));
                Some((score, v))
            })
            .max()
            .map(|(_, v)| v)
    }
}
#[derive(Default)]
struct CardVotes {
    kills: FieldVotes,
    assists: FieldVotes,
    knocks: FieldVotes,
    damage: FieldVotes,
}
#[derive(Default)]
struct Snapshot {
    votes: CardVotes,
    player_name: Option<String>,
    summary_player_name: Option<String>,
    teammate_names: [Option<String>; 2],
    life_state: apex_vision::death::LifeState,
    spectating: bool,
    frozen_at: std::collections::BTreeMap<i64, bool>,
    spectator_at: std::collections::BTreeMap<i64, Actor>,
    deaths: Vec<i64>,
    respawns: Vec<i64>,
    legend: Option<&'static str>,
    pre_rank: Option<String>,
    mode: GameMode,
    rank_from_badge: bool,
    named_player: bool,
    summary: SummaryStats,
    squad_members: Vec<summary_ocr::SummarySquadMember>,
    lines: Vec<String>,
    elims: Option<i64>,
    live_damage: Option<i64>,
    live_assists: Option<i64>,
    live_participations: Option<i64>,
    deltas: Vec<HudDeltaEvent>,
    events: Vec<CombatEvent>,
    extra: Vec<CombatEvent>,
    path: Vec<(i64, Option<minimap::Fix>)>,
    map: Option<(String, String, u32)>,
    declared_map: Option<map_name::MapName>,
    map_candidate: Option<(String, u32)>,
    map_hits: u8,
    map_scans: u32,
    rings: Vec<apex_store::RingZone>,
    hud_ring_round: Option<u32>,
    ring_calibrator: RingCalibrator,
    ring_pack: Option<String>,
    review_snapshot: Option<RgbImage>,
}
impl Snapshot {
    fn merge_card(&mut self, mut full: SummaryStats, local: SummaryStats, shape: SummaryStats) {
        if let (Some(card), Some(live)) = (full.damage, self.live_damage)
            && (card - live).abs() > (live.abs() / 10).max(100)
        {
            full.field_conflicts.push(summary_ocr::FieldConflict {
                field: "damage",
                code: "damage_live_mismatch",
                message: format!("结算伤害 {card} 与局内实时伤害 {live} 差异过大"),
            });
        }
        macro_rules! vote {
            ($field:ident,$live:expr,$damage:expr) => {
                let values = [full.$field.take(), local.$field, shape.$field];
                if values.iter().any(Option::is_some) {
                    self.summary.$field = self.votes.$field.choose(values, $live, $damage);
                }
            };
        }
        vote!(kills, self.elims, false);
        vote!(assists, self.live_assists, false);
        vote!(knocks, None, false);
        vote!(damage, self.live_damage, true);
        full.survival_secs = full.survival_secs.or(local.survival_secs);
        // A single summary OCR string is not a verified legend.
        full.legend = None;
        self.summary.merge_from(&full);
        self.summary.rank_points = summary_ocr::absolute_rank_points(
            self.summary.rank_tier.as_deref(),
            self.summary.rank_points,
        );
        if !self.summary.rp_verified {
            self.summary.rp_delta = plausible_rp_delta(
                self.summary.rp_delta,
                self.summary.placement,
                self.summary.kills,
                self.summary.assists,
            );
        }
    }
}

type Shared = Arc<Mutex<Snapshot>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccountNameSource {
    LegendSelect,
    Summary,
}

pub(crate) fn account_name_score(name: &str, source: AccountNameSource) -> Option<u8> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().any(char::is_control)
        || legend::is_anonymous_account_name(name)
    {
        return None;
    }
    let ascii = name.chars().filter(|c| c.is_ascii_alphanumeric()).count();
    if ascii >= 3 && name.chars().any(|c| matches!(c, '口' | '〇' | '丨' | '一')) {
        return None;
    }
    let clean_ascii = name.chars().any(|c| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.' | '[' | ']'));
    Some(
        match source {
            AccountNameSource::LegendSelect => 16,
            AccountNameSource::Summary => 32,
        } + u8::from(clean_ascii) * 4,
    )
}

fn repeated_account_name(name: &str) -> bool {
    let chars = name.trim().chars().collect::<Vec<_>>();
    (2..=3).any(|parts| {
        chars.len() >= parts * 2
            && chars.len() % parts == 0
            && chars
                .chunks(chars.len() / parts)
                .collect::<Vec<_>>()
                .windows(2)
                .all(|pair| pair[0] == pair[1])
    })
}

pub(crate) fn select_account_name(
    current: Option<(&str, u8)>,
    detected: Option<(&str, AccountNameSource)>,
) -> Option<(String, u8)> {
    let current = current
        .filter(|(name, _)| !name.trim().is_empty())
        .map(|(name, score)| (name.trim().to_owned(), score));
    let detected = detected.and_then(|(name, source)| {
        account_name_score(name, source).map(|score| (name.trim().to_owned(), score))
    });
    match (current, detected) {
        (Some(current), Some(detected)) => Some(if detected.1 > current.1 {
            detected
        } else {
            current
        }),
        (Some(current), None) => Some(current),
        (None, detected) => detected,
    }
}

impl Snapshot {
    fn merge_squad(&mut self, members: Vec<summary_ocr::SummarySquadMember>) {
        let quality = |member: &summary_ocr::SummarySquadMember| {
            u8::from(member.is_local) * 100
                + [
                    member.kills,
                    member.assists,
                    member.knocks,
                    member.damage,
                    member.survival_time_s,
                ]
                .into_iter()
                .flatten()
                .count() as u8
        };
        if members.iter().any(|m| m.is_local) {
            for old in &mut self.squad_members {
                old.is_local = false;
            }
        }
        for member in members {
            let key = spectator::normalized_name(&member.player_name);
            let existing = self
                .squad_members
                .iter()
                .position(|old| member.column.is_some() && old.column == member.column)
                .or_else(|| {
                    if key.is_empty() {
                        return None;
                    }
                    let mut matches = self.squad_members.iter().enumerate().filter(|(_, old)| {
                        (member.column.is_none() || old.column.is_none())
                            && spectator::normalized_name(&old.player_name) == key
                    });
                    let (index, _) = matches.next()?;
                    matches.next().is_none().then_some(index)
                });
            if let Some(index) = existing {
                let old = &mut self.squad_members[index];
                let more_complete_name =
                    spectator::names_match(&old.player_name, &member.player_name)
                        && spectator::normalized_name(&member.player_name)
                            .chars()
                            .count()
                            > spectator::normalized_name(&old.player_name).chars().count();
                if !member.player_name.trim().is_empty()
                    && (member.is_local
                        || old.player_name.trim().is_empty()
                        || quality(&member) > quality(old)
                        || more_complete_name)
                {
                    old.player_name = member.player_name;
                }
                old.column = member.column.or(old.column);
                old.legend = member.legend.or_else(|| old.legend.clone());
                if member.is_local {
                    old.is_local = true;
                }
                old.kills = member.kills.or(old.kills);
                old.assists = member.assists.or(old.assists);
                old.knocks = member.knocks.or(old.knocks);
                old.damage = member.damage.or(old.damage);
                old.survival_time_s = member.survival_time_s.or(old.survival_time_s);
            } else if self.squad_members.len() < 3 {
                self.squad_members.push(member);
            }
        }
    }

    fn capture_roster(&mut self, names: impl IntoIterator<Item = String>) {
        let self_name = self
            .summary_player_name
            .as_deref()
            .or(self.player_name.as_deref())
            .map(spectator::normalized_name);
        for name in names {
            let clean = spectator::clean_name(&name)
                .filter(|name| account_name_score(name, AccountNameSource::LegendSelect).is_some());
            let Some(clean) = clean else { continue };
            let key = spectator::normalized_name(&clean);
            if self_name.as_ref() == Some(&key)
                || self
                    .teammate_names
                    .iter()
                    .flatten()
                    .any(|old| spectator::normalized_name(old) == key)
            {
                continue;
            }
            if let Some(slot) = self.teammate_names.iter_mut().find(|slot| slot.is_none()) {
                *slot = Some(clean);
            }
        }
    }

    fn observe_spectator_name(&mut self, t: i64, raw: &str) {
        let Some(name) = spectator::clean_name(raw)
            .filter(|name| account_name_score(name, AccountNameSource::Summary).is_some())
        else {
            return;
        };
        if self
            .summary_player_name
            .as_deref()
            .or(self.player_name.as_deref())
            .is_some_and(|self_name| spectator::names_match(&name, self_name))
        {
            return;
        }
        let matches = self
            .teammate_names
            .iter()
            .enumerate()
            .filter(|(_, teammate)| {
                teammate
                    .as_deref()
                    .is_some_and(|teammate| spectator::names_match(&name, teammate))
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        if let [index] = matches.as_slice() {
            self.spectator_at.insert(
                t,
                if *index == 0 {
                    Actor::Teammate1
                } else {
                    Actor::Teammate2
                },
            );
        }
    }

    fn update_life(
        &mut self,
        t: i64,
        state: apex_vision::death::LifeState,
        spectating: bool,
        death: Option<i64>,
    ) {
        use apex_vision::death::LifeState;
        let needs_respawn = matches!(
            self.life_state,
            LifeState::Eliminated | LifeState::Respawned
        );
        let before = self.personal_frozen();
        self.life_state = state;
        self.spectating = spectating;
        if let Some(at) = death {
            self.deaths.push(at);
        }
        if needs_respawn && state == LifeState::Alive && !spectating {
            self.respawns.push(t);
        }
        if before != self.personal_frozen() || death.is_some() {
            self.frozen_at
                .insert(death.unwrap_or(t), self.personal_frozen());
        }
    }

    fn personal_frozen(&self) -> bool {
        self.spectating
            || matches!(
                self.life_state,
                apex_vision::death::LifeState::Eliminated
                    | apex_vision::death::LifeState::Respawned
            )
    }

    fn frozen_at(&self, t: i64) -> bool {
        self.frozen_at
            .range(..=t)
            .next_back()
            .is_some_and(|(_, v)| *v)
    }
    // OCR and map matching finish independently. Join by capture timestamp once both drain.
    fn tracks(&self) -> TrajectoryTracker {
        let mut tracks = TrajectoryTracker::default();
        let mut deaths = self.deaths.iter().copied().peekable();
        let mut respawns = self.respawns.iter().copied().peekable();
        for &(t, fix) in &self.path {
            while let Some(d) = deaths.next_if(|d| *d <= t) {
                tracks.rollback_death(d);
            }
            while respawns.next_if(|r| *r <= t).is_some() {
                tracks.respawn();
            }
            let Some(fix) = fix else { continue };
            let actor = if self.frozen_at(t) {
                let Some(actor) = self.spectator_at.get(&t) else {
                    continue;
                };
                *actor
            } else {
                Actor::SelfPlayer
            };
            tracks.observe(
                actor,
                t,
                fix.x as f64 / 512. * 1000.,
                fix.y as f64 / 512. * 1000.,
                fix.confidence.clamp(0., 1.).into(),
            );
        }
        for d in deaths {
            tracks.rollback_death(d);
        }
        tracks
    }
}

#[derive(Default)]
struct PlayerIdentity {
    picks: legend::Consensus,
    gameplay: legend::Consensus,
    hud_locked: bool,
    seen_hud: bool,
    last_name: Option<String>,
    last_pick: Option<&'static str>,
}
impl PlayerIdentity {
    /// Returns true for a squad selection frame, which contains no results.
    fn observe(
        &mut self,
        t: i64,
        img: &RgbImage,
        g: FrameGeometry,
        ocr: &dyn summary_ocr::OcrBackend,
        hint: &mut Option<String>,
        data: &Shared,
    ) -> bool {
        if self.hud_locked {
            return false;
        }
        let hud = legend::hud_portrait(img, g).or_else(|| legend::abilities(img, g));
        self.seen_hud |= hud.is_some();
        if let Some(name) = self.gameplay.observe(t, hud) {
            // A confirmed gameplay face or ability supersedes an earlier hover.
            data.lock().unwrap().legend = Some(name);
            self.hud_locked = true;
        }
        if self.seen_hud {
            return false;
        }
        let rows = legend::select_rows(img, g);
        let mut local = rows.iter().filter(|row| row.local);
        let Some(row) = local.next() else {
            return false;
        };
        if local.next().is_some() {
            return false;
        }
        {
            let snap = data.lock().unwrap();
            if (snap.declared_map.is_none() || snap.mode == GameMode::Unknown)
                && let Some(header) = map_name::read_legend_select_header(img, g, ocr)
            {
                drop(snap);
                let mut snap = data.lock().unwrap();
                if let Some(map) = header.map {
                    snap.declare_map(map);
                }
                if header.mode != GameMode::Unknown && snap.mode == GameMode::Unknown {
                    snap.mode = header.mode;
                }
            }
        }
        if hint.is_none()
            && let Some(name) = row.username(img, g, ocr)
        {
            if self.last_name.as_ref() == Some(&name) {
                *hint = Some(name.clone());
                let mut snap = data.lock().unwrap();
                snap.named_player = true;
                snap.player_name = Some(name);
            } else {
                self.last_name = Some(name);
            }
        }
        let allow_badge = !data.lock().unwrap().mode.is_explicitly_non_ranked();
        if allow_badge && let Some(tier) = row.rank(img) {
            data.lock().unwrap().pre_rank = Some(tier);
        }
        // A large name can be the teammate's pick. Only corroborate a
        // previously visible local face if it disappeared in the animation.
        let pick = row.legend.or_else(|| {
            self.last_pick
                .filter(|&p| legend::heading(img, ocr) == Some(p))
        });
        self.last_pick = row.legend;
        if let Some(name) = self.picks.observe(t, pick) {
            data.lock().unwrap().legend = Some(name);
        }
        let teammates = rows
            .iter()
            .filter(|row| !row.local)
            .filter_map(|row| row.teammate_username(img, g, ocr))
            .collect::<Vec<_>>();
        data.lock().unwrap().capture_roster(teammates);
        true
    }
}

const TAIL_CAPACITY: usize = 92;
#[derive(Default)]
struct HudTail {
    frames: VecDeque<(i64, Vec<u8>)>,
}
impl HudTail {
    fn push(&mut self, t: i64, plate: &GrayImage) {
        if plate.dimensions() != (hud_counter::TAIL_WIDTH, hud_counter::TAIL_HEIGHT) {
            return;
        }
        let packed = plate
            .as_raw()
            .chunks_exact(2)
            .map(|px| (px[0] & 0xf0) | (px[1] >> 4))
            .collect();
        if self.frames.len() == TAIL_CAPACITY {
            self.frames.pop_front();
        }
        self.frames.push_back((t, packed));
    }

    fn push_frame(&mut self, t: i64, img: &RgbImage, geometry: FrameGeometry) {
        if let Some(plate) = hud_counter::tail_plate(img, geometry) {
            self.push(t, &plate);
        }
    }

    fn take(&mut self, through: i64) -> Vec<(i64, Option<[i64; 4]>)> {
        let len = self.frames.partition_point(|(t, _)| *t <= through);
        self.frames
            .drain(..len)
            .map(|(t, packed)| {
                let pixels = packed
                    .into_iter()
                    .flat_map(|v| [v & 0xf0, v << 4])
                    .collect();
                let plate =
                    GrayImage::from_raw(hud_counter::TAIL_WIDTH, hud_counter::TAIL_HEIGHT, pixels);
                (t, plate.as_ref().and_then(hud_counter::read_tail))
            })
            .collect()
    }
}

fn recover_tail(
    counters: &mut HudCounterTracker,
    tail: &Mutex<HudTail>,
    state: &Shared,
    through: i64,
) {
    let samples = tail.lock().unwrap().take(through);
    if samples.is_empty() {
        return;
    }
    recover_personal_samples(counters, state, through, samples)
}

fn recover_personal_samples(
    counters: &mut HudCounterTracker,
    state: &Shared,
    through: i64,
    samples: Vec<(i64, Option<[i64; 4]>)>,
) {
    let samples = {
        let s = state.lock().unwrap();
        let last_respawn = s
            .respawns
            .iter()
            .rev()
            .find(|&&t| t <= through)
            .copied()
            .unwrap_or(0);
        samples
            .into_iter()
            .filter(|(t, _)| *t >= last_respawn && *t <= through && !s.frozen_at(*t))
            .collect::<Vec<_>>()
    };
    let jumps = counters.recover_tail(samples);
    let mut snapshot = state.lock().unwrap();
    snapshot.deltas.extend(jumps);
    snapshot.elims = counters.elims();
    snapshot.live_assists = counters.assists();
    snapshot.live_participations = counters.participations();
    snapshot.live_damage = counters.damage();
}

fn scaled_review_snapshot(img: &RgbImage) -> RgbImage {
    if img.width() > 1280 {
        let height = (img.height() as u64 * 1280 / img.width() as u64).max(1) as u32;
        imageops::resize(img, 1280, height, Triangle)
    } else {
        img.clone()
    }
}

fn retain_review_snapshot(data: &Shared, img: &RgbImage) {
    data.lock().unwrap().review_snapshot = Some(scaled_review_snapshot(img));
}

fn plausible_rp_delta(
    value: Option<i64>,
    placement: Option<i64>,
    kills: Option<i64>,
    assists: Option<i64>,
) -> Option<i64> {
    value.filter(|delta| {
        *delta >= 0
            || placement != Some(1)
                && !(placement.is_some_and(|p| p <= 3)
                    && kills.unwrap_or_default() + assists.unwrap_or_default() > 0)
    })
}

fn reference_pixel(
    img: &RgbImage,
    geometry: FrameGeometry,
    x: u32,
    y: u32,
    anchor: layout::Anchor,
) -> Option<image::Rgb<u8>> {
    let (content_width, content_height) = geometry.content_size();
    let scale = content_height as f32 / 1080.0;
    let horizontal = scale * geometry.horizontal_stretch_factor;
    let x = match anchor {
        layout::Anchor::TopLeft => x as f32 * horizontal,
        layout::Anchor::Center => content_width as f32 / 2.0 + (x as f32 - 960.0) * horizontal,
        layout::Anchor::TopRight => content_width as f32 - (1920 - x) as f32 * horizontal,
    } + geometry.black_bars.left as f32;
    let y = y as f32 * scale + geometry.black_bars.top as f32;
    img.get_pixel_checked(x.round().max(0.0) as u32, y.round() as u32)
        .copied()
}

pub(crate) fn settlement_row(g: FrameGeometry) -> u32 {
    g.black_bars.top + (g.content_size().1 as f32 * 45. / 1080.).round() as u32
}
pub(crate) fn settlement_strip(row: &[u8], g: FrameGeometry) -> bool {
    let (w, h) = g.content_size();
    let scale = h as f32 / 1080. * g.horizontal_stretch_factor;
    [
        30. * scale,
        w as f32 / 2. + 110. * scale,
        w as f32 / 2. + 240. * scale,
    ]
    .into_iter()
    .filter(|x| {
        let i = (g.black_bars.left as usize + x.round() as usize) * 4;
        row.get(i..i + 3)
            .is_some_and(|p| tab_color(p[2], p[1], p[0]))
    })
    .count()
        >= 2
}
fn tab_color(r: u8, g: u8, b: u8) -> bool {
    g > r.saturating_add(25) && g > b && b > r && (65..130).contains(&g)
}
fn summary_tab(img: &RgbImage, geometry: FrameGeometry, x: u32, anchor: layout::Anchor) -> bool {
    reference_pixel(img, geometry, x, 45, anchor).is_some_and(|pixel| {
        let [r, g, b] = pixel.0;
        tab_color(r, g, b)
    })
}

fn summary_tabs(img: &RgbImage, geometry: FrameGeometry) -> bool {
    let left = summary_tab(img, geometry, 30, layout::Anchor::TopLeft);
    let middle = summary_tab(img, geometry, 1070, layout::Anchor::Center);
    let right = summary_tab(img, geometry, 1200, layout::Anchor::Center);
    img.width() >= 640
        && img.height() >= 360
        && (left && middle || left && right || middle && right)
}

fn logical_rgb_roi(
    img: &RgbImage,
    geometry: FrameGeometry,
    roi: layout::Roi,
    _anchor: layout::Anchor,
) -> Option<RgbImage> {
    let rect = layout::bounds_with_geometry(geometry, roi)?;
    let (pixels, width, height) = unstretch_roi_rgb(
        img.as_raw(),
        img.width(),
        rect,
        geometry.horizontal_stretch_factor,
    );
    RgbImage::from_raw(width, height, pixels)
}

fn rp_delta(
    img: &RgbImage,
    geometry: FrameGeometry,
    ocr: &dyn summary_ocr::OcrBackend,
) -> Option<i64> {
    let amount = logical_rgb_roi(
        img,
        geometry,
        [
            842.0 / 1920.0,
            210.0 / 1080.0,
            108.0 / 1920.0,
            34.0 / 1080.0,
        ],
        layout::Anchor::Center,
    )?;
    let digits = imageops::grayscale(&amount);
    let read = |threshold| {
        let mut mask = digits.clone();
        for pixel in mask.pixels_mut() {
            pixel[0] = if pixel[0] > threshold { 0 } else { 255 };
        }
        let raw = ocr.read(&mask).ok()?;
        let delta = raw
            .trim()
            .replace('−', "-")
            .parse::<i64>()
            .ok()
            .filter(|_| raw.trim().starts_with(['+', '-', '−']))?;
        (-150..=1000).contains(&delta).then_some(delta)
    };
    let delta = read(140)?;
    (read(180) == Some(delta)).then_some(delta)
}

// The current balance is the small white number directly below the
// progress bar on the left. Its grey RP suffix may be joined by WinRT.
fn current_points(
    img: &RgbImage,
    geometry: FrameGeometry,
    ocr: &dyn summary_ocr::OcrBackend,
) -> Option<i64> {
    if img.height() < 720 {
        return None;
    }
    let crop = logical_rgb_roi(
        img,
        geometry,
        [
            845.0 / 1920.0,
            294.0 / 1080.0,
            100.0 / 1920.0,
            23.0 / 1080.0,
        ],
        layout::Anchor::Center,
    )?;
    let digits = imageops::grayscale(&crop);
    let text = ocr
        .read(&digits)
        .ok()?
        .replace([' ', ',', '，'], "")
        .to_ascii_uppercase();
    let number = text.trim_end_matches("RP");
    (!number.is_empty() && number.len() <= 6 && number.bytes().all(|v| v.is_ascii_digit()))
        .then(|| number.parse().ok())
        .flatten()
}

fn enrich_ranked(
    stats: &mut SummaryStats,
    img: &RgbImage,
    geometry: FrameGeometry,
    ocr: &dyn summary_ocr::OcrBackend,
) {
    stats.rank_tier = stats
        .rank_tier
        .take()
        .or_else(|| summary_ocr::current_rank_badge(img, geometry));
    stats.rank_points = summary_ocr::absolute_rank_points(
        stats.rank_tier.as_deref(),
        stats
            .rank_points
            .or_else(|| current_points(img, geometry, ocr)),
    );
}

struct RankedFrame {
    repeated: bool,
    at: i64,
    image: RgbImage,
    geometry: FrameGeometry,
    sharpness: f32,
}

#[derive(Default)]
pub(crate) struct RankedObserver {
    verified: bool,
    stable_since: Option<i64>,
    last_at: Option<i64>,
    reference: Option<[Vec<u8>; 4]>,
    best: Option<RankedFrame>,
    previous: [Option<RankedFrame>; 2],
    calibrator: summary_ocr::PageCalibrator,
    top_delta: Option<i64>,
    top_delta_frames: std::collections::HashSet<i64>,
}
impl RankedObserver {
    fn vote_top_delta(&mut self, at: i64, candidate: Option<i64>) -> Option<i64> {
        if self.top_delta != candidate {
            self.top_delta = candidate;
            self.top_delta_frames.clear();
        }
        if candidate.is_some() {
            self.top_delta_frames.insert(at);
        }
        candidate.filter(|_| self.top_delta_frames.len() >= 2)
    }
    #[cfg(test)]
    pub(crate) fn observe(
        &mut self,
        t: i64,
        img: &RgbImage,
        ocr: &dyn summary_ocr::OcrBackend,
    ) -> Option<SummaryStats> {
        self.observe_inner(
            t,
            img,
            FrameGeometry::new(img.width(), img.height(), AspectMode::Native),
            ocr,
            true,
            None,
            None,
            None,
        )
    }

    pub(crate) fn observe_for_match(
        &mut self,
        t: i64,
        img: &RgbImage,
        geometry: FrameGeometry,
        ocr: &dyn summary_ocr::OcrBackend,
        post_match: bool,
        placement: Option<i64>,
        kills: Option<i64>,
        assists: Option<i64>,
    ) -> Option<SummaryStats> {
        self.observe_inner(t, img, geometry, ocr, post_match, placement, kills, assists)
    }

    fn reset_stability(&mut self) {
        self.stable_since = None;
        self.last_at = None;
        self.reference = None;
    }

    fn flush_candidates(
        &mut self,
        ocr: &dyn summary_ocr::OcrBackend,
        placement: Option<i64>,
        kills: Option<i64>,
        assists: Option<i64>,
    ) -> Option<SummaryStats> {
        let result = self.flush_frames(ocr, placement, kills, assists);
        self.top_delta = None;
        self.top_delta_frames.clear();
        result
    }
    fn flush_frames(
        &mut self,
        ocr: &dyn summary_ocr::OcrBackend,
        placement: Option<i64>,
        kills: Option<i64>,
        assists: Option<i64>,
    ) -> Option<SummaryStats> {
        let [recent, older] = std::mem::take(&mut self.previous);
        let mut candidates = [self.best.take(), recent, older];
        if std::mem::take(&mut self.verified) {
            return None;
        }
        // Stable sort keeps newest first within each confidence group.
        candidates.sort_by_key(|frame| !frame.as_ref().is_some_and(|f| f.repeated));
        let mut first = None;
        for frame in candidates.into_iter().flatten() {
            let Some(stats) = self.read_frame(
                frame.at,
                &frame.image,
                frame.geometry,
                ocr,
                false,
                true,
                placement,
                kills,
                assists,
            ) else {
                continue;
            };
            if stats.rp_delta.is_some() {
                return Some(stats);
            }
            first.get_or_insert(stats);
        }
        first
    }

    fn observe_inner(
        &mut self,
        t: i64,
        img: &RgbImage,
        geometry: FrameGeometry,
        ocr: &dyn summary_ocr::OcrBackend,
        post_match: bool,
        placement: Option<i64>,
        kills: Option<i64>,
        assists: Option<i64>,
    ) -> Option<SummaryStats> {
        if !post_match {
            self.reset_stability();
            return self.flush_candidates(ocr, placement, kills, assists);
        }
        let regions = ranked_stability_regions(img, geometry)?;
        if self
            .last_at
            .is_some_and(|last| t <= last || t - last > 1500)
        {
            self.reset_stability();
        }
        self.last_at = Some(t);
        let stable = self.reference.as_ref().is_some_and(|reference| {
            reference
                .iter()
                .zip(&regions)
                .all(|(old, new)| mean_absolute_difference(old, new) <= 3.0)
        });
        if !stable {
            if let Some(old) = self.best.take()
                && !self.verified
            {
                self.previous[1] = self.previous[0].take();
                self.previous[0] = Some(old);
            }
        } else if let Some(best) = &mut self.best {
            best.repeated = true;
        }
        let sharpness = frame_sharpness(img);
        if self.best.as_ref().is_none_or(|best| {
            sharpness >= best.sharpness * 0.95 || t.saturating_sub(best.at) > 1500
        }) {
            self.best = Some(RankedFrame {
                repeated: stable,
                at: t,
                image: img.clone(),
                geometry,
                sharpness,
            });
        }
        if !stable {
            self.reference = Some(regions);
            self.stable_since = Some(t);
            self.verified = false;
            return None;
        }
        if t - *self.stable_since.get_or_insert(t) < 300 {
            return None;
        }
        let stats = self.read_frame(
            t, img, geometry, ocr, true, false, placement, kills, assists,
        );
        if stats.is_none() {
            // The settled non-ranked page was already read above.
            self.best = None;
            return self.flush_candidates(ocr, placement, kills, assists);
        }
        self.previous = Default::default();
        self.verified = stats.as_ref().is_some_and(|stats| stats.rp_verified);
        stats
    }

    #[allow(clippy::too_many_arguments)]
    fn read_frame(
        &mut self,
        at: i64,
        img: &RgbImage,
        geometry: FrameGeometry,
        ocr: &dyn summary_ocr::OcrBackend,
        stable: bool,
        fallback: bool,
        placement: Option<i64>,
        kills: Option<i64>,
        assists: Option<i64>,
    ) -> Option<SummaryStats> {
        let mut boxes = ocr.recognize_boxes(img).ok()?;
        summary_ocr::reference_boxes_with_geometry(&mut boxes, geometry);
        self.calibrator.calibrate(&mut boxes, geometry);
        if summary_ocr::classify_ocr_screen(&boxes) != summary_ocr::OcrScreenKind::Ranked {
            return None;
        }
        let mut stats = summary_ocr::parse_spatial_summary(&boxes, None);
        let mut source_conflict = false;
        if summary_ocr::ranked_progress(&boxes) {
            enrich_ranked(&mut stats, img, geometry, ocr);
            let spatial_delta = stats.top_rp_delta.or(stats.rp_delta);
            let roi_delta = rp_delta(img, geometry, ocr);
            source_conflict =
                spatial_delta.is_some() && roi_delta.is_some() && spatial_delta != roi_delta;
            if source_conflict {
                stats.field_conflicts.push(summary_ocr::FieldConflict {
                    field: "rp_delta",
                    code: "rp_delta_source_mismatch",
                    message: format!(
                        "顶部空间 OCR 读数 {spatial_delta:?} 与专用 ROI 读数 {roi_delta:?} 冲突"
                    ),
                });
            }
            stats.top_rp_delta = spatial_delta.or(roi_delta);
            stats.rp_delta = (!source_conflict)
                .then_some(stats.top_rp_delta)
                .flatten()
                .or(stats.breakdown_total_rp);
        } else if stats.rp_delta.is_none() && stats.rank_points.is_none() {
            return None;
        }
        stats.rp_delta = plausible_rp_delta(
            stats.rp_delta,
            placement.or(stats.placement),
            kills.or(stats.kills),
            assists.or(stats.assists),
        );
        summary_ocr::reconcile_ranked_page(&mut stats, stable);
        if source_conflict {
            stats.rp_verified = false;
        }
        if stats.rp_verified {
            stats.rp_delta = stats.top_rp_delta;
        } else if stats.breakdown_total_rp.is_some() {
            if fallback || source_conflict {
                stats.rp_delta = stats.breakdown_total_rp;
            }
            self.vote_top_delta(at, None);
        } else if !source_conflict
            && (stats.next_tier.is_none()
                && stats.rank_points.is_some_and(|points| points >= 1000)
                && stats.rank_tier.is_some()
                || stats.combat_rp.is_some()
                || stats.bonus_rp.is_some()
                || stats.placement_rp.is_some())
        {
            self.vote_top_delta(at, None);
        } else {
            let candidate = if source_conflict {
                None
            } else {
                stats.rp_delta
            };
            stats.rp_delta = self.vote_top_delta(at, candidate);
        }
        if !fallback
            && !stats.rp_verified
            && !stats
                .field_conflicts
                .iter()
                .any(|conflict| conflict.field == "rp_delta" || conflict.field == "placement_rp")
        {
            stats.field_conflicts.push(summary_ocr::FieldConflict {
                field: "rp_delta",
                code: "incomplete_rp_proof",
                message: "稳定帧的顶部或底部三栏读数不完整，无法完成四格算术互证".into(),
            });
        }
        if fallback && !stats.rp_verified {
            stats.field_conflicts.push(summary_ocr::FieldConflict {
                field: "rp_delta",
                code: "early_exit_fallback",
                message: "未满 300ms 稳定互证即离页，已使用最后清晰帧抢读，结果待核对".into(),
            });
        }
        Some(stats)
    }
}

fn ranked_stability_regions(img: &RgbImage, geometry: FrameGeometry) -> Option<[Vec<u8>; 4]> {
    let rois = [
        [0.36, 0.14, 0.28, 0.26],
        [0.02, 0.50, 0.30, 0.34],
        [0.35, 0.50, 0.30, 0.34],
        [0.68, 0.50, 0.30, 0.34],
    ];
    let gray = imageops::grayscale(img);
    let mut regions = Vec::with_capacity(rois.len());
    for roi in rois {
        let (x, y, w, h) = layout::bounds_with_geometry(geometry, roi)?;
        let region = imageops::crop_imm(&gray, x, y, w, h).to_image();
        regions
            .push(imageops::resize(&region, (w / 4).max(1), (h / 4).max(1), Triangle).into_raw());
    }
    regions.try_into().ok()
}

fn mean_absolute_difference(a: &[u8], b: &[u8]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return f32::MAX;
    }
    a.iter()
        .zip(b)
        .map(|(&a, &b)| a.abs_diff(b) as u32)
        .sum::<u32>() as f32
        / a.len() as f32
}

fn frame_sharpness(img: &RgbImage) -> f32 {
    let gray = imageops::resize(&imageops::grayscale(img), 160, 90, Triangle);
    let mut total = 0u64;
    for y in 0..gray.height() {
        for x in 1..gray.width() {
            total += gray.get_pixel(x, y)[0].abs_diff(gray.get_pixel(x - 1, y)[0]) as u64;
        }
    }
    total as f32 / (159 * 90) as f32
}

const TAIL_SAMPLE_INTERVAL_MS: i64 = 100;
pub(crate) fn tail_sample_due(ms: i64, next: &mut i64) -> bool {
    if ms < *next {
        return false;
    }
    *next = ms + TAIL_SAMPLE_INTERVAL_MS;
    true
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Counts {
    pub player_name: Option<String>,
    pub legend: Option<String>,
    pub map_scans: u32,
    pub map: Option<String>,
    pub rings_count: u32,
    pub ring_round: u32,
    pub ring_source: String,
    pub ring_confidence: f64,
    pub hud_ring_round: u32,
    pub spectating: bool,
    pub player_alive: bool,
    pub kills: i64,
    pub knocks: i64,
    pub assists: i64,
    pub participations: u32,
    pub damage: u32,
    pub deaths: i64,
    pub summary: bool,
    pub summary_captured: bool,
    pub ranked_captured: bool,
    pub placement: Option<i64>,
    pub rp_delta: Option<i64>,
    pub rank_tier: Option<String>,
    pub rank_points: Option<i64>,
}
impl Default for Counts {
    fn default() -> Self {
        Self {
            player_name: None,
            legend: None,
            map_scans: 0,
            map: None,
            rings_count: 0,
            ring_round: 0,
            ring_source: String::new(),
            ring_confidence: 0.,
            hud_ring_round: 0,
            spectating: false,
            player_alive: true,
            kills: 0,
            knocks: 0,
            assists: 0,
            participations: 0,
            damage: 0,
            deaths: 0,
            summary: false,
            summary_captured: false,
            ranked_captured: false,
            placement: None,
            rp_delta: None,
            rank_tier: None,
            rank_points: None,
        }
    }
}
impl Snapshot {
    // Reconcile on every snapshot because a banner can arrive after OCR.
    fn missing(&self) -> Vec<CombatEvent> {
        let matches_banner = |kind: &str, event: &CombatEvent| {
            event.counted
                && matches!(
                    (kind, event.kind.as_str()),
                    ("elim", "kill" | "elim") | ("assist", "assist" | "assist_elim")
                )
        };
        let mut used = vec![false; self.events.len()];
        let mut missing = vec![];
        for d in &self.deltas {
            if let Some((i, _)) = self
                .events
                .iter()
                .enumerate()
                .filter(|(i, e)| {
                    !used[*i]
                        && matches_banner(d.kind, e)
                        && e.timestamp_ms.abs_diff(d.timestamp_ms) <= 4000
                })
                .min_by_key(|(_, e)| e.timestamp_ms.abs_diff(d.timestamp_ms))
            {
                used[i] = true;
            } else {
                missing.push(CombatEvent {
                    id: format!("hud-{}-{}", d.kind, d.new_total),
                    timestamp_ms: d.timestamp_ms,
                    kind: d.kind.into(),
                    counted: true,
                    confidence: 0.8,
                    ..Default::default()
                });
            }
        }
        // A covered plate may reappear long after its banner. The last
        // confirmed increment bounds how many earlier events can be missing.
        // Keep later banners, since the HUD may disappear before the last fight.
        for kind in ["elim", "assist"] {
            let Some(last) = self.deltas.iter().rev().find(|d| d.kind == kind) else {
                continue;
            };
            let through = if kind == "elim" && self.summary.kills == Some(last.new_total) {
                i64::MAX
            } else {
                last.timestamp_ms.saturating_add(4000)
            };
            let banners = self
                .events
                .iter()
                .filter(|e| matches_banner(kind, e) && e.timestamp_ms <= through)
                .count();
            let mut budget = (last.new_total as usize).saturating_sub(banners);
            missing.retain(|e| {
                if e.kind != kind {
                    return true;
                }
                if budget == 0 {
                    return false;
                }
                budget -= 1;
                true
            });
        }
        missing
    }
    fn has_summary_card(&self) -> bool {
        self.summary.kills.is_some()
            || self.summary.assists.is_some()
            || self.summary.knocks.is_some()
            || self.summary.damage.is_some()
            || self.summary.survival_secs.is_some()
    }
    fn counts(&self) -> Counts {
        let mut c = Counts {
            player_name: self
                .summary_player_name
                .clone()
                .or_else(|| self.player_name.clone()),
            legend: self.legend.map(str::to_owned),
            map_scans: self.map_scans,
            map: self
                .declared_map
                .map(|map| map.name.to_owned())
                .or_else(|| self.map.as_ref().map(|m| m.0.clone())),
            rings_count: self.rings.len() as u32,
            ring_round: self.rings.last().map_or(0, |zone| zone.round as u32),
            ring_source: self
                .rings
                .last()
                .map(|zone| zone.source.clone())
                .unwrap_or_default(),
            ring_confidence: self.rings.last().map_or(0., |zone| zone.confidence),
            hud_ring_round: self.hud_ring_round.unwrap_or(0),
            spectating: self.spectating,
            player_alive: !self.personal_frozen(),
            rank_tier: self
                .summary
                .rank_tier
                .clone()
                .or_else(|| self.pre_rank.clone()),
            rank_points: self.summary.rank_points,
            placement: self.summary.placement,
            rp_delta: self.summary.rp_delta,
            participations: self
                .summary
                .participations
                .or(self.live_participations)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or_default(),
            damage: self
                .summary
                .damage
                .or(self.live_damage)
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or_default(),
            summary: self.summary != SummaryStats::default(),
            summary_captured: self.has_summary_card(),
            ranked_captured: self.summary.rp_delta.is_some() || self.summary.rank_points.is_some(),
            ..Default::default()
        };
        for e in self
            .events
            .iter()
            .chain(&self.extra)
            .chain(&self.missing())
            .filter(|e| e.counted)
        {
            match e.kind.as_str() {
                "kill" | "elim" => c.kills += 1,
                "knock" => c.knocks += 1,
                "assist_elim" | "assist" => c.assists += 1,
                "death" => c.deaths += 1,
                _ => (),
            }
        }
        c.kills = self
            .summary
            .kills
            .unwrap_or(c.kills.max(self.elims.unwrap_or_default()));
        c.assists = self
            .summary
            .assists
            .unwrap_or(c.assists.max(self.live_assists.unwrap_or_default()));
        c.knocks = self.summary.knocks.unwrap_or(c.knocks);
        c
    }
    fn extra(&mut self, t: i64, kind: &str) {
        self.extra.push(CombatEvent {
            id: format!("{kind}-{t}"),
            timestamp_ms: t,
            kind: kind.into(),
            counted: true,
            confidence: 0.75,
            ..Default::default()
        })
    }
    fn review(self, start: i64, end: i64, video: &Path) -> Review {
        let counts = self.counts();
        let missing = self.missing();
        let tracks = self.tracks();
        let s = self.summary;
        let declared_map = self.declared_map;
        let (template_name, template_pack, template_side) = self
            .map
            .unwrap_or_else(|| ("未知地图".into(), String::new(), 0));
        let name = declared_map.map_or(template_name, |map| map.name.to_owned());
        let pack = match declared_map.and_then(|map| map.pack_id) {
            Some(pack) => pack.to_owned(),
            None if declared_map.is_some() => String::new(),
            None => template_pack,
        };
        let side = if declared_map.is_some_and(|map| map.pack_id.is_none()) {
            0
        } else {
            template_side
        };
        let track_points = if side == 0 {
            Vec::new()
        } else {
            tracks.points()
        };
        let mut combat_events = self.events;
        combat_events.extend(self.extra);
        combat_events.extend(missing);
        // Keep provisional knock markers for replay, outside the final assist count.
        for event in &mut combat_events {
            if event.kind == "assist_knock"
                || (s.assists == Some(0) && matches!(event.kind.as_str(), "assist" | "assist_elim"))
            {
                event.counted = false;
            }
        }
        combat_events.sort_by_key(|e| e.timestamp_ms);
        for e in &mut combat_events {
            (e.map_x, e.map_y) = align::position(&track_points, e.timestamp_ms, 2000).unzip();
        }
        let damage_mismatch = match (s.damage, self.live_damage) {
            (Some(card), Some(live)) => (card - live).abs() > (live.abs() / 10).max(100),
            _ => false,
        };
        let field_conflicts = s.field_conflicts.clone();
        let ambiguous =
            !self.squad_members.is_empty() && !self.squad_members.iter().any(|m| m.is_local);
        let local_squad_name = self
            .squad_members
            .iter()
            .find(|member| member.is_local)
            .map(|member| member.player_name.clone());
        let squad_members = self
            .squad_members
            .into_iter()
            .map(|member| apex_store::SquadMember {
                player_name: member.player_name,
                legend: if member.is_local {
                    s.legend.clone().or(member.legend)
                } else {
                    member.legend
                },
                is_local: member.is_local,
                kills: if member.is_local {
                    s.kills.or(Some(counts.kills))
                } else {
                    member.kills
                },
                assists: if member.is_local {
                    s.assists.or(Some(counts.assists))
                } else {
                    member.assists
                },
                knocks: if member.is_local {
                    s.knocks.or(Some(counts.knocks))
                } else {
                    member.knocks
                },
                damage: if member.is_local {
                    s.damage.or(self.live_damage)
                } else {
                    member.damage
                },
                survival_time_s: if member.is_local {
                    s.survival_secs
                } else {
                    member.survival_time_s
                },
            })
            .collect();
        let mut review = Review {
            game: Match {
                session_start_ms: None,
                shared_video: false,
                video_start_ms: Some(0),
                id: format!("apex-{start}"),
                started_at: start,
                ended_at: Some(end),
                map_name: name,
                account_name: self
                    .summary_player_name
                    .as_deref()
                    .or(self.player_name.as_deref())
                    .or(local_squad_name.as_deref())
                    .unwrap_or_default()
                    .trim()
                    .into(),
                legend: s.legend.unwrap_or_else(|| "未知传奇".into()),
                mode: self
                    .mode
                    .with_ranked_evidence(
                        s.rank_tier.is_some() || s.rp_delta.is_some() || s.rank_points.is_some(),
                    )
                    .as_str()
                    .into(),
                status: "complete".into(),
                pack_id: (!pack.is_empty()).then_some(pack),
                video_path: Some(video.display().to_string()),
                teammate_1_name: self.teammate_names[0].clone(),
                teammate_2_name: self.teammate_names[1].clone(),
                needs_review: false,
                review_note: None,
                review_snapshot_path: None,
                capture: "live".into(),
                edited: false,
                rp_source: if s.rp_verified && s.rp_delta.is_some() {
                    "verified_ranked_page"
                } else if self.rank_from_badge {
                    "legend_select_badge"
                } else if s.breakdown_total_rp.is_none()
                    && s.combat_rp.is_none()
                    && s.bonus_rp.is_none()
                    && s.placement_rp.is_none()
                    && (s.next_tier.is_some()
                        || s.rank_tier.is_none()
                        || s.rank_points.is_none_or(|points| points < 1000))
                    && (s.top_rp_delta.is_some() || s.rp_delta.is_some() || s.rank_tier.is_some())
                {
                    "ranked_top_unverified"
                } else if s.rp_delta.is_some() || s.rank_tier.is_some() {
                    "ranked_breakdown"
                } else {
                    "unknown"
                }
                .into(),
                manual_locks: String::new(),
                rank_table_version: "current_v2".into(),
            },
            stats: Some(Stats {
                placement: s.placement,
                kills: s
                    .kills
                    .or((!ambiguous || counts.kills > 0).then_some(counts.kills)),
                assists: s
                    .assists
                    .or((!ambiguous || counts.assists > 0).then_some(counts.assists)),
                knocks: s
                    .knocks
                    .or((!ambiguous || counts.knocks > 0).then_some(counts.knocks)),
                damage: s.damage.or(self.live_damage),
                participations: s.participations.or(self.live_participations),
                survival_secs: s.survival_secs,
                rp_delta: s.rp_delta,
                rank_tier: s.rank_tier,
                rank_points: s.rank_points,
            }),
            track_points,
            combat_events,
            ring_zones: self.rings,
            squad_members,
        };
        let mut notes: Vec<String> = Vec::new();
        if review.game.map_name.trim().is_empty() || review.game.map_name == "未知地图" {
            notes.push("未识别到地图".into());
        }
        if review.game.account_name.trim().is_empty() {
            notes.push("本地账号为空".into());
        } else if repeated_account_name(&review.game.account_name) {
            notes.push("本地账号疑似重复串字".into());
        }
        if review.game.mode == "unknown" && (self.pre_rank.is_some() || self.rank_from_badge) {
            notes.push("存在排位线索但模式未识别".into());
        }
        if review.squad_members.len() == 3
            && !review.squad_members.iter().any(|member| member.is_local)
        {
            notes.push("三人小队缺少本地玩家".into());
        }
        if review
            .stats
            .as_ref()
            .is_none_or(|stats| stats.placement.is_none() || stats.damage.is_none())
        {
            notes.push("缺少结算排名或伤害".into());
        }
        if review.game.mode.eq_ignore_ascii_case("ranked")
            && review.stats.as_ref().is_some_and(|stats| {
                stats.rp_delta.is_none()
                    && (stats.rank_points.is_none()
                        || review.game.rp_source == "ranked_top_unverified")
            })
        {
            notes.push("排位分待核对".into());
        }
        if damage_mismatch
            && !field_conflicts
                .iter()
                .any(|conflict| conflict.field == "damage")
        {
            notes.push("结算伤害与实时数据不一致".into());
        }
        notes.extend(field_conflicts.into_iter().map(|conflict| conflict.message));
        notes.sort();
        notes.dedup();
        review.game.needs_review = !notes.is_empty();
        review.game.review_note = (!notes.is_empty()).then(|| notes.join("；"));
        review
    }
}

fn gray_roi(img: &GrayImage, roi: layout::Roi, geometry: FrameGeometry) -> Option<GrayImage> {
    if geometry.horizontal_stretch_factor == 1.0 {
        return layout::crop(img, roi);
    }
    let rect = layout::bounds_with_geometry(geometry, roi)?;
    let (pixels, width, height) = unstretch_gray(
        img.as_raw(),
        img.width(),
        rect,
        geometry.horizontal_stretch_factor,
    );
    GrayImage::from_raw(width, height, pixels)
}

fn rgb_roi(img: &RgbImage, roi: layout::Roi, geometry: FrameGeometry) -> Option<RgbImage> {
    let rect = layout::bounds_with_geometry(geometry, roi)?;
    if geometry.horizontal_stretch_factor == 1.0 {
        let (x, y, w, h) = rect;
        return Some(imageops::crop_imm(img, x, y, w, h).to_image());
    }
    let (pixels, width, height) = unstretch_roi_rgb(
        img.as_raw(),
        img.width(),
        rect,
        geometry.horizontal_stretch_factor,
    );
    RgbImage::from_raw(width, height, pixels)
}

fn unstretch_frame(img: &RgbImage, geometry: FrameGeometry) -> RgbImage {
    let (pixels, width, height) = unstretch_roi_rgb(
        img.as_raw(),
        img.width(),
        (0, 0, img.width(), img.height()),
        geometry.horizontal_stretch_factor,
    );
    RgbImage::from_raw(width, height, pixels).expect("validated full-frame ROI")
}

struct MapTracker {
    pack: Pack,
    tracker: minimap::Tracker,
    side: u32,
    last: Option<(minimap::Fix, u32, i64)>,
}
impl MapTracker {
    fn load(path: &Path) -> Option<Self> {
        let pack: Pack = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        let file = path.with_file_name("maps").join(path.file_stem()?);
        let img = image::open(file.with_extension("jpg"))
            .or_else(|_| image::open(file.with_extension("png")))
            .ok()?
            .thumbnail(512, 512)
            .to_luma8();
        Some(Self::new(pack, img))
    }
    fn new(pack: Pack, img: GrayImage) -> Self {
        Self {
            side: (img.width() as f64 * pack.map_width_fraction).round() as u32,
            tracker: minimap::Tracker::new(&img),
            pack,
            last: None,
        }
    }
    fn locate(
        &mut self,
        img: &GrayImage,
        geometry: FrameGeometry,
        locked: bool,
        timestamp_ms: i64,
    ) -> Option<(minimap::Fix, u32)> {
        let tile = gray_roi(img, self.pack.minimap, geometry)?;
        let search = |side, prior| {
            self.tracker
                .search(&imageops::resize(&tile, side, side, Triangle), prior)
        };
        if locked && let Some((prev, side, previous_t)) = self.last {
            let tile = imageops::resize(&tile, side, side, Triangle);
            let local = self.tracker.search_local(
                &tile,
                prev,
                timestamp_ms.saturating_sub(previous_t).max(0),
            );
            if let Some(f) = local.filter(|f| f.confidence >= 0.38) {
                self.last = Some((f, side, timestamp_ms));
                return Some((f, side));
            }
        }
        let extra: &[u32] = match self.pack.season.as_str() {
            "s2026-ranked/worlds_edge" => &[106, 95],
            "s2026-ranked/e_district" => &[79, 100],
            "s2026-ranked/storm_point" => &[67],
            _ => &[],
        };
        let mut best = std::iter::once(self.side)
            .chain(extra.iter().copied())
            .filter_map(|side| Some((search(side, None)?, side)))
            .max_by(|a, b| a.0.confidence.total_cmp(&b.0.confidence));
        // The tiny legacy view has little support. Never let it outrank a
        // plausible terrain match, or switch to it after a normal-scale lock.
        if self.pack.season == "s2026-ranked/worlds_edge"
            && (!locked || self.last.is_some_and(|v| v.1 == 26))
            && best.is_none_or(|v| v.0.confidence < 0.38)
            && let Some(f) = search(26, None).filter(|f| f.confidence >= 0.45)
        {
            best = Some((f, 26));
        }
        if best.is_some_and(|v| v.0.confidence >= 0.38) {
            self.last = best.map(|(fix, side)| (fix, side, timestamp_ms));
        }
        best
    }

    fn register_big_map(
        &self,
        img: &RgbImage,
        geometry: FrameGeometry,
    ) -> Option<(minimap::Fix, u32)> {
        let tile = rgb_roi(img, self.pack.ring_map, geometry)?;
        let gray = imageops::grayscale(&tile);
        [512, 384, 256, 192]
            .into_iter()
            .filter_map(|viewport| {
                self.tracker
                    .search(&imageops::resize(&gray, viewport, viewport, Triangle), None)
                    .filter(|fix| fix.confidence >= 0.38)
                    .map(|fix| (fix, viewport))
            })
            .max_by(|a, b| a.0.confidence.total_cmp(&b.0.confidence))
    }
}
fn scan_map(
    maps: &mut [MapTracker],
    state: &Shared,
    t: i64,
    img: &RgbImage,
    locate: bool,
    geometry: FrameGeometry,
) {
    // Register M-map pan/zoom when map artwork is available; empty map sets use the default viewport.
    static DEFAULT_PACK: std::sync::LazyLock<Pack> = std::sync::LazyLock::new(Pack::default);
    let declared_map = state.lock().unwrap().declared_map;
    if declared_map.is_some_and(|map| map.pack_id.is_none()) {
        return;
    }
    let declared_pack = declared_map.and_then(|map| map.pack_id);
    let pack = match declared_pack {
        Some(id) => match maps.iter().find(|map| map.pack.season == id) {
            Some(map) => &map.pack,
            None => return,
        },
        None => maps.first().map_or_else(|| &*DEFAULT_PACK, |map| &map.pack),
    };
    if ring::is_big_map_frame_with_geometry(img, pack, geometry) {
        if let Some(map) = rgb_roi(img, pack.ring_map, geometry) {
            let registration = maps
                .iter()
                .enumerate()
                .filter(|(_, tracker)| declared_pack.is_none_or(|id| tracker.pack.season == id))
                .filter_map(|(index, tracker)| {
                    tracker
                        .register_big_map(img, geometry)
                        .map(|(fix, viewport)| (index, fix, viewport))
                })
                .max_by(|a, b| a.1.confidence.total_cmp(&b.1.confidence));
            let Some((r, side)) = ring::detect_full_map(&map) else {
                return;
            };
            let calibrated = if let Some((index, fix, viewport)) = registration {
                let pack = &maps[index].pack;
                let mut s = state.lock().unwrap();
                if s.rings.is_empty() {
                    s.ring_calibrator = RingCalibrator::new(1000., pack.ring_radius_ranges);
                    s.ring_pack = Some(pack.season.clone());
                }
                let scale = viewport as f64 / (512. * side as f64) * 1000.;
                ring::Ring {
                    cx: fix.x as f64 / 512. * 1000. + (r.cx - side as f64 / 2.) * scale,
                    cy: fix.y as f64 / 512. * 1000. + (r.cy - side as f64 / 2.) * scale,
                    radius: r.radius * scale,
                    confidence: r.confidence * fix.confidence as f64,
                }
            } else {
                let scale = 1000. / side as f64;
                ring::Ring {
                    cx: r.cx * scale,
                    cy: r.cy * scale,
                    radius: r.radius * scale,
                    confidence: r.confidence,
                }
            };
            let mut s = state.lock().unwrap();
            s.ring_calibrator.observe_full_map(calibrated, t);
            s.rings = s
                .ring_calibrator
                .zones()
                .iter()
                .map(|zone| calibrated_zone(zone, 1.))
                .collect();
        }
    } else if locate && !maps.is_empty() {
        let gray = imageops::grayscale(img);
        let locked = declared_pack
            .map(str::to_owned)
            .or_else(|| state.lock().unwrap().map.as_ref().map(|m| m.1.clone()));
        let mut runner = 0f32;
        let mut best: Option<(usize, minimap::Fix, u32)> = None;
        for (i, m) in maps.iter_mut().enumerate() {
            if locked.as_ref().is_some_and(|id| *id != m.pack.season) {
                continue;
            }
            if let Some((fix, side)) = m.locate(&gray, geometry, locked.is_some(), t) {
                if best.is_none_or(|v| fix.confidence > v.1.confidence) {
                    runner = best.map_or(0., |v| v.1.confidence);
                    best = Some((i, fix, side));
                } else {
                    runner = runner.max(fix.confidence);
                }
            }
        }
        let mut s = state.lock().unwrap();
        s.map_scans += 1;
        if let Some((i, fix, side)) = best.filter(|v| {
            v.1.confidence >= if locked.is_some() { 0.38 } else { 0.45 }
                && (locked.is_some() || v.1.confidence - runner >= 0.08)
        }) {
            let m = &maps[i];
            if s.ring_pack.as_deref() != Some(&m.pack.season) {
                if s.rings.is_empty() {
                    s.ring_calibrator = RingCalibrator::new(1000., m.pack.ring_radius_ranges);
                }
                s.ring_pack = Some(m.pack.season.clone());
            }
            if let Some(tile) = rgb_roi(img, m.pack.minimap, geometry) {
                s.ring_calibrator
                    .observe_minimap(&tile, fix, 1000. * m.pack.map_width_fraction, t);
                s.rings = s
                    .ring_calibrator
                    .zones()
                    .iter()
                    .map(|zone| calibrated_zone(zone, 1.))
                    .collect();
            }
            s.record_fix(t, fix, &m.pack, side, side == 26);
        } else {
            s.missed_fix(t);
        }
    }
}

impl Snapshot {
    fn declare_map(&mut self, map: map_name::MapName) {
        if self.declared_map.is_some() {
            return;
        }
        self.declared_map = Some(map);
        let compatible = self
            .map
            .as_ref()
            .is_some_and(|(_, season, _)| Some(season.as_str()) == map.pack_id);
        if !compatible {
            self.map = None;
            self.map_candidate = None;
            self.map_hits = 0;
            self.path.clear();
            self.rings.clear();
            self.ring_calibrator = RingCalibrator::default();
            self.ring_pack = None;
        }
    }

    fn missed_fix(&mut self, t: i64) {
        // A transient obstruction between good primary fixes used to erase
        // the whole candidate. Keep one gap, never a 26px fallback or a stale
        // candidate. Do not publish a coordinate for the occluded frame.
        if self.map.is_some()
            || self
                .map_candidate
                .as_ref()
                .is_some_and(|(_, side)| *side != 26)
                && self
                    .path
                    .last()
                    .is_some_and(|(at, fix)| fix.is_some() && t - at <= 3000)
        {
            self.path.push((t, None));
        } else {
            self.map_candidate = None;
            self.map_hits = 0;
            self.path.clear();
        }
    }

    fn record_fix(&mut self, t: i64, fix: minimap::Fix, pack: &Pack, side: u32, fallback: bool) {
        if self.map.is_some() {
            let same = {
                let (_, season, scale) = self.map.as_mut().unwrap();
                let same = *season == pack.season;
                if same {
                    *scale = side;
                }
                same
            };
            self.path.push((t, same.then_some(fix)));

            return;
        }

        // The 26px fallback can match loading overlays for several seconds.
        // Require a continuous track at one scale before accepting it.
        let same = self
            .map_candidate
            .as_ref()
            .is_some_and(|(id, scale)| *id == pack.season && *scale == side);
        let jumped = self
            .path
            .iter()
            .rev()
            .find_map(|(at, prev)| prev.map(|p| (*at, p)))
            .is_some_and(|(at, p)| t - at > 5000 || (p.x - fix.x).hypot(p.y - fix.y) > side as f32);
        if !same || jumped {
            self.map_candidate = Some((pack.season.clone(), side));
            self.map_hits = 0;
            self.path.clear();
        }
        self.path.push((t, Some(fix)));

        self.map_hits += 1;
        if self.map_hits >= if fallback { 6 } else { 4 } {
            self.map = Some((pack.name_zh.clone(), pack.season.clone(), side));
        }
    }
}

#[test]
fn enemy_spectator_nameplate_is_rejected_and_respawn_reactivates_self() {
    let mut state = Snapshot {
        player_name: Some("LocalPlayer".into()),
        teammate_names: [Some("AlphaOne".into()), Some("BravoTwo".into())],
        ..Default::default()
    };
    use apex_vision::death::LifeState;
    for t in [0, 2000, 3000, 20000] {
        state.path.push((
            t,
            Some(minimap::Fix {
                x: 51.2,
                y: 51.2,
                confidence: 0.9,
            }),
        ));
    }
    state.update_life(1000, LifeState::Eliminated, true, Some(1000));
    state.update_life(20000, LifeState::Alive, false, None);
    // Deliberately deliver nameplate OCR after the respawn.
    state.teammate_names[1] = None;
    state.observe_spectator_name(2000, "EnemySquad");
    state.observe_spectator_name(3000, "alpha-one");
    assert!(state.teammate_names[1].is_none());
    let tracks = state.tracks();
    assert_eq!(tracks.points().len(), 3);
    assert_eq!(tracks.points_for(Actor::Teammate1)[0].timestamp_ms, 3000);
    assert_eq!(tracks.points_for(Actor::SelfPlayer)[1].segment_id, 1);
    assert!(state.frozen_at(3000) && !state.frozen_at(20000));
}

#[test]
fn short_fallback_run_does_not_preempt_primary_map() {
    let mut state = Snapshot::default();
    let fallback = Pack::default();
    let primary = Pack {
        season: "primary".into(),
        ..Pack::default()
    };
    let fix = minimap::Fix {
        x: 50.,
        y: 80.,
        confidence: 0.7,
    };
    for i in 0..4 {
        state.record_fix(i, fix, &fallback, 26, true);
    }
    assert!(state.map.is_none());
    for i in 4..8 {
        state.record_fix(i, fix, &primary, 93, false);
    }
    assert_eq!(state.map.unwrap().1, "primary");
    assert_eq!(state.path.len(), 4);
    let mut state = Snapshot::default();
    for i in 0..6 {
        state.record_fix(i, fix, &fallback, 26, true);
    }
    assert_eq!(state.map.unwrap().2, 26);
}

// Classify the actual HUD before inspecting geometry. Stretched HUDs can
// miss the native templates, so also try left-aligned logical thumbnails.
fn hud_stretch(matcher: &apex_events::SceneMatcher, img: &RgbImage) -> Option<f32> {
    use apex_events::{cv::Image, layout::Layout};
    let width = (img.width() as f32 * 360. / img.height() as f32).round() as u32;
    let gray = imageops::resize(&imageops::grayscale(img), width.max(1), 360, Triangle);
    let mut thumb = GrayImage::new(640, 360);
    imageops::replace(&mut thumb, &gray, 0, 0);
    for factor in [1.0_f32, 10. / 9., 4. / 3.] {
        if width != 640 && factor != 1. {
            break;
        }
        let logical = if factor == 1. {
            thumb.clone()
        } else {
            let width = (640. / factor).round() as u32;
            let squeezed = imageops::resize(&thumb, width, 360, Triangle);
            let mut logical = GrayImage::new(640, 360);
            imageops::replace(&mut logical, &squeezed, 0, 0);
            logical
        };
        let frame = Image::new(640, 360, 1, logical.into_raw()).ok()?;
        let scene = matcher
            .classify_frame(&frame, Layout::default(), false)
            .ok()?;
        if scene.kind == "in_match_hud" {
            let border = ["minimap_border", "ranked_minimap"]
                .into_iter()
                .any(|key| scene.scores.get(key).is_some_and(|&v| v >= 0.6));
            if !border
                || scene
                    .scores
                    .get("spectator_health")
                    .is_some_and(|s| *s >= 0.6)
            {
                return None;
            }
            if factor == 1. {
                return Some(1.);
            }
            let detected = apex_vision::geometry::detect_horizontal_stretch(
                img.as_raw(),
                img.width(),
                img.height(),
            );
            return (detected == factor).then_some(factor);
        }
        if scene.kind != "other" {
            return None;
        }
    }
    None
}

#[derive(Clone, Default)]
pub(crate) struct SessionGeometry(Arc<Mutex<(u64, Option<FrameGeometry>)>>, u64);
impl SessionGeometry {
    pub(crate) fn next_generation(&self) -> Self {
        let mut state = self.0.lock().unwrap();
        state.0 += 1;
        Self(self.0.clone(), state.0)
    }
    pub(crate) fn get(&self, w: u32, h: u32, mode: AspectMode) -> FrameGeometry {
        if let Some(g) = self.0.lock().unwrap().1
            && (g.frame_width, g.frame_height) == (w, h)
            && (mode == AspectMode::Auto || g.aspect_mode == mode)
        {
            return g;
        }
        FrameGeometry::new(w, h, mode)
    }
    fn confirm(&self, w: u32, h: u32, factor: f32) {
        let mut slot = self.0.lock().unwrap();
        if slot.0 != self.1 {
            return;
        }
        let shared = &mut slot.1;
        let bars = shared
            .filter(|g| (g.frame_width, g.frame_height) == (w, h))
            .map_or_else(
                || apex_vision::geometry::BlackBars::default(),
                |g| g.black_bars,
            );
        *shared = Some(FrameGeometry {
            horizontal_stretch_factor: factor,
            ..FrameGeometry::new(w, h, AspectMode::Auto).with_black_bars(bars)
        });
    }
    fn confirm_black_bars(
        &self,
        w: u32,
        h: u32,
        mode: AspectMode,
        bars: apex_vision::geometry::BlackBars,
    ) {
        let mut slot = self.0.lock().unwrap();
        if slot.0 != self.1 {
            return;
        }
        let shared = &mut slot.1;
        let mut geometry = shared
            .filter(|g| (g.frame_width, g.frame_height) == (w, h) && g.aspect_mode == mode)
            .unwrap_or_else(|| FrameGeometry::new(w, h, mode));
        geometry.black_bars = bars;
        *shared = Some(geometry);
    }
}

#[derive(Default)]
struct StretchVotes {
    candidate: Option<f32>,
    streak: u8,
}
impl StretchVotes {
    fn vote(&mut self, value: Option<f32>) {
        if value != self.candidate {
            self.streak = 0;
            self.candidate = value;
        }
        if value.is_some() {
            self.streak = self.streak.saturating_add(1);
        }
    }

    fn confirmed(&self) -> Option<f32> {
        self.candidate.filter(|_| self.streak >= 5)
    }
}

fn low_priority() {
    #[cfg(windows)]
    replayed_capture::platform::lower_analysis_priority();
}
pub(crate) fn from_bgra(w: u32, h: u32, bgra: &[u8]) -> Result<RgbImage> {
    anyhow::ensure!(
        bgra.len() == w as usize * h as usize * 4,
        "invalid readback"
    );
    let mut rgb = Vec::with_capacity(bgra.len() / 4 * 3);
    for px in bgra.chunks_exact(4) {
        rgb.extend_from_slice(&[px[2], px[1], px[0]])
    }
    RgbImage::from_raw(w, h, rgb).ok_or_else(|| anyhow::anyhow!("invalid dimensions"))
}
fn track(
    previous: &mut Option<f64>,
    state: &Shared,
    profile: &Profile,
    events: &mut EventTracker,
    t: i64,
    frame: FrameResult,
) {
    let seconds = t as f64 / 1000.;
    events.feed_live(seconds, frame, previous.replace(seconds));
    let (raw, spec) = events.clone().finish();
    let detected = align::align(&derive(&raw, &spec, profile), &[], 0);
    state.lock().unwrap().events = detected;
}
pub(crate) type ReadFrame = Box<dyn FnOnce() -> Result<RgbImage> + Send>;
type ReadTail = Box<dyn FnOnce() -> Result<GrayImage> + Send>;

pub(crate) const SETTLEMENT_SAMPLE_INTERVAL_MS: i64 = 50;
pub(crate) fn settlement_probe_due(ms: i64, next: &mut i64, post: bool, normal_due: bool) -> bool {
    if post || ms < *next {
        return false;
    }
    *next = (ms / SETTLEMENT_SAMPLE_INTERVAL_MS + 1) * SETTLEMENT_SAMPLE_INTERVAL_MS;
    // The ordinary full-frame worker already tests the same tabs.
    !normal_due
}
const FLASH_OCR_INTERVAL_MS: i64 = 100;
const FLASH_FRAME_CAPACITY: usize = 4;

#[derive(Clone)]
pub(crate) struct OcrFrame {
    pub t: i64,
    pub image: Arc<RgbImage>,
    pub post: bool,
    pub spec: bool,
    pub geometry: FrameGeometry,
    pub force: bool,
}

#[derive(Clone)]
struct FlashFrame {
    reading: OcrFrame,
}

fn queue_flash(pending: &mut VecDeque<FlashFrame>, frame: &FlashFrame, force: bool) {
    if let Some(old) = pending
        .iter_mut()
        .find(|old| old.reading.t == frame.reading.t)
    {
        old.reading.force |= force;
        return;
    }
    if pending.len() == FLASH_FRAME_CAPACITY {
        pending.pop_front();
    }
    let mut frame = frame.clone();
    frame.reading.force |= force;
    pending.push_back(frame);
}

fn drain_flash(pending: &mut VecDeque<FlashFrame>, tx: &SyncSender<OcrFrame>) {
    while let Some(frame) = pending.front() {
        if tx.try_send(frame.reading.clone()).is_err() {
            break;
        }
        pending.pop_front();
    }
}

pub(crate) fn spawn_flash_capture(
    rx: Receiver<(i64, ReadFrame)>,
    tx: SyncSender<OcrFrame>,
    session: SessionGeometry,
    aspect_mode: AspectMode,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        low_priority();
        let mut recent = VecDeque::<FlashFrame>::new();
        let mut scheduled = None;
        let mut pending = VecDeque::new();
        let mut previous: Option<GrayImage> = None;
        let mut next_ocr = 0;
        for (t, read) in rx {
            if recent.back().is_some_and(|last| last.reading.t >= t) {
                continue;
            }
            drain_flash(&mut pending, &tx);
            let Ok(img) = read() else { continue };
            if img.width() == 0 {
                continue;
            }
            let img = Arc::new(img);
            let geometry = session.get(img.width(), img.height(), aspect_mode);
            // A sparse luminance grid is sufficient for transition detection.
            let thumb = GrayImage::from_fn(96, 54, |x, y| {
                let [r, g, b] = img.get_pixel(x * img.width() / 96, y * img.height() / 54).0;
                image::Luma([((r as u16 + 2 * g as u16 + b as u16) / 4) as u8])
            });
            let mean = thumb.as_raw().iter().map(|&v| v as u64).sum::<u64>() as f32
                / thumb.len().max(1) as f32;
            if mean < 3.0 {
                if let Some(frame) = recent.back().cloned()
                    && scheduled != Some(frame.reading.t)
                {
                    scheduled = Some(frame.reading.t);
                    queue_flash(&mut pending, &frame, true);
                }
                previous = None;
                drain_flash(&mut pending, &tx);
                continue;
            }
            let changed = previous
                .as_ref()
                .is_none_or(|old| mean_absolute_difference(old.as_raw(), thumb.as_raw()) > 6.0);
            let frame = FlashFrame {
                reading: OcrFrame {
                    t,
                    image: img,
                    post: true,
                    spec: false,
                    geometry,
                    force: false,
                },
            };
            if changed
                && let Some(old) = recent.back()
                && scheduled != Some(old.reading.t)
            {
                scheduled = Some(old.reading.t);
                queue_flash(&mut pending, old, true);
            }
            if recent.len() == FLASH_FRAME_CAPACITY {
                recent.pop_front();
            }
            recent.push_back(frame.clone());
            if t >= next_ocr {
                scheduled = Some(t);
                queue_flash(&mut pending, &frame, false);
                next_ocr = t + FLASH_OCR_INTERVAL_MS;
            }
            previous = Some(thumb);
            drain_flash(&mut pending, &tx);
        }
        if let Some(last) = recent.back()
            && scheduled != Some(last.reading.t)
        {
            queue_flash(&mut pending, last, true);
        }
        for mut frame in pending {
            frame.reading.force = true;
            if tx.send(frame.reading).is_err() {
                break;
            }
        }
    })
}

pub(crate) struct ReplaySnapshot {
    pub incomplete: bool,
    pub review: Review,
    pub player_name: Option<String>,
    pub player_name_source: Option<AccountNameSource>,
    pub account_quality: u8,
    pub summary_captured: bool,
    pub elims: Option<i64>,
    pub damage: Option<i64>,
    pub summary: SummaryStats,
    pub lines: Vec<String>,
    pub review_image: Option<RgbImage>,
}
pub(crate) struct LiveMatchAnalyzer {
    replay: bool,
    pub(crate) tail_result: Option<summary_ocr::SummaryStats>,
    workers: Vec<thread::JoinHandle<()>>,
    tx: Option<SyncSender<(i64, ReadFrame, bool)>>,
    flash_tx: Option<SyncSender<(i64, ReadFrame)>>,
    tail_tx: Option<SyncSender<(i64, ReadTail)>>,
    state: Shared,
    start: i64,
}
pub(crate) fn save_review_snapshot(review: &mut Review, snapshot: Option<&RgbImage>, db: &Path) {
    if let Err(err) = write_snapshot(review, snapshot, db) {
        review.game.review_snapshot_path = None;
        eprintln!("待核对快照写入失败，继续保存对局: {err:#}");
    }
}
fn write_snapshot(review: &mut Review, snapshot: Option<&RgbImage>, db: &Path) -> Result<()> {
    if review.game.needs_review
        && let Some(image) = snapshot
    {
        let data_dir = db.parent().unwrap_or_else(|| Path::new("."));
        let snapshots = data_dir.join("snapshots");
        std::fs::create_dir_all(&snapshots)?;
        let path = snapshots.join(format!("{}.jpg", review.game.id));
        let file = std::fs::File::create(&path)?;
        image::codecs::jpeg::JpegEncoder::new_with_quality(file, 75)
            .encode_image(&scaled_review_snapshot(image))?;
        review.game.review_snapshot_path = Some(path.display().to_string());
    }
    Ok(())
}

pub(crate) fn save_finalized_review(
    review: &mut Review,
    snapshot: Option<&RgbImage>,
    db: &Path,
) -> Result<()> {
    save_review_snapshot(review, snapshot, db);
    Store::open(db)?.save(review)?;
    Ok(())
}

pub(crate) fn should_discard_short_empty_recording(
    auto: bool,
    duration_ms: i64,
    review: &Review,
    summary_captured: bool,
) -> bool {
    if !auto || !(0..45_000).contains(&duration_ms) || summary_captured {
        return false;
    }
    let game = &review.game;
    let stats = review.stats.as_ref();
    let identified = game.map_name != "未知地图" && !game.map_name.trim().is_empty()
        || game.legend != "未知传奇" && !game.legend.trim().is_empty();
    let settled = stats.is_some_and(|stats| {
        stats.placement.is_some()
            || stats.damage.is_some()
            || stats.kills.is_some_and(|v| v > 0)
            || stats.assists.is_some_and(|v| v > 0)
            || stats.knocks.is_some_and(|v| v > 0)
            || stats.participations.is_some_and(|v| v > 0)
            || stats.survival_secs.is_some()
            || stats.rp_delta.is_some()
            || stats.rank_tier.is_some()
            || stats.rank_points.is_some()
    });
    !(identified
        || settled
        || !review.combat_events.is_empty()
        || !review.track_points.is_empty()
        || !review.ring_zones.is_empty())
}

// Keep ownership of late workers across recorder restarts. A single supervisor
// polls every batch so one stalled OCR call cannot prevent other joins.
#[derive(Default)]
struct Reaper {
    workers: Vec<thread::JoinHandle<()>>,
    supervisor: Option<thread::JoinHandle<()>>,
}
static REAPER: std::sync::Mutex<Reaper> = std::sync::Mutex::new(Reaper {
    workers: Vec::new(),
    supervisor: None,
});

fn reap_later(worker: thread::JoinHandle<()>) {
    let mut state = REAPER.lock().unwrap();
    let idle = state.workers.is_empty();
    state.workers.push(worker);
    if idle {
        if let Some(previous) = state.supervisor.take() {
            let _ = previous.join();
        }
        state.supervisor = Some(thread::spawn(|| {
            loop {
                {
                    let mut state = REAPER.lock().unwrap();
                    for worker in state.workers.extract_if(.., |w| w.is_finished()) {
                        if worker.join().is_err() {
                            eprintln!("late worker panicked");
                        }
                    }
                    if state.workers.is_empty() {
                        return;
                    }
                }
                thread::sleep(std::time::Duration::from_millis(25));
            }
        }));
    }
}

pub(crate) fn late_workers() -> usize {
    REAPER.lock().unwrap().workers.len()
}

pub(crate) fn finish_workers(
    workers: Vec<thread::JoinHandle<()>>,
    deadline: std::time::Instant,
) -> bool {
    let mut complete = true;
    for worker in workers {
        while !worker.is_finished() && std::time::Instant::now() < deadline {
            thread::sleep(std::time::Duration::from_millis(5));
        }
        if !worker.is_finished() {
            eprintln!("worker drain timeout; transferred to reaper");
            reap_later(worker);
            complete = false;
            continue;
        }
        if worker.join().is_err() {
            eprintln!("live analyzer panicked");
            complete = false;
        }
    }
    complete
}

impl LiveMatchAnalyzer {
    #[cfg(windows)]
    pub fn new(start: i64, aspect_mode: AspectMode, session: SessionGeometry) -> Self {
        Self::launch(
            start,
            summary_ocr::default_ocr_backend(),
            || {
                apex_pipeline::embedded_maps()
                    .map(|(pack, img)| MapTracker::new(pack, img))
                    .collect()
            },
            false,
            None,
            aspect_mode,
            session,
        )
    }
    #[cfg(test)]
    pub(crate) fn spawn_empty(start: i64) -> Self {
        Self::spawn(start, summary_ocr::Templates, Vec::new)
    }
    #[cfg(test)]
    pub(crate) fn spawn_named(start: i64, name: &str) -> Self {
        Self::launch(
            start,
            summary_ocr::Templates,
            Vec::new,
            false,
            Some(name.into()),
            AspectMode::Auto,
            Default::default(),
        )
    }
    #[cfg(test)]
    pub(crate) fn spawn_summary_named(start: i64, name: &str) -> Self {
        let engine = Self::spawn_empty(start);
        engine.state.lock().unwrap().summary_player_name = Some(name.into());
        engine
    }
    #[cfg(test)]
    fn spawn(
        start: i64,
        ocr: impl summary_ocr::OcrBackend + Send + 'static,
        load: impl FnOnce() -> Vec<MapTracker> + Send + 'static,
    ) -> Self {
        Self::spawn_with_aspect(start, ocr, load, AspectMode::Auto)
    }
    #[cfg(test)]
    fn spawn_with_aspect(
        start: i64,
        ocr: impl summary_ocr::OcrBackend + Send + 'static,
        load: impl FnOnce() -> Vec<MapTracker> + Send + 'static,
        aspect_mode: AspectMode,
    ) -> Self {
        Self::launch(
            start,
            ocr,
            load,
            false,
            None,
            aspect_mode,
            Default::default(),
        )
    }
    pub(crate) fn replay(
        hint: Option<String>,
        packs: Vec<std::path::PathBuf>,
        aspect_mode: AspectMode,
    ) -> Self {
        Self::launch(
            0,
            summary_ocr::default_ocr_backend(),
            move || packs.iter().filter_map(|p| MapTracker::load(p)).collect(),
            true,
            hint,
            aspect_mode,
            Default::default(),
        )
    }
    pub(crate) fn push(&self, t: i64, img: RgbImage, post: bool) -> Result<()> {
        self.tx
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("analyzer sealed"))?
            .send((t, Box::new(move || Ok(img)), post))
            .map_err(|_| anyhow::anyhow!("live analyzer stopped"))
    }
    #[cfg(windows)]
    pub(crate) fn pending(start: i64) -> Self {
        Self {
            start,
            state: Default::default(),
            workers: vec![],
            tx: None,
            flash_tx: None,
            tail_tx: None,
            replay: false,
            tail_result: None,
        }
    }
    pub(crate) fn deferred(&self) -> bool {
        self.workers.is_empty()
    }
    pub(crate) fn take_workers(&mut self) -> Vec<thread::JoinHandle<()>> {
        std::mem::take(&mut self.workers)
    }
    pub(crate) fn seal(&mut self) {
        self.tx = None;
        self.flash_tx = None;
        self.tail_tx = None;
    }
    pub(crate) fn finish_until(&mut self, deadline: std::time::Instant) -> bool {
        if finish_workers(self.take_workers(), deadline) {
            return true;
        }
        // Never wait for a state lock still held by a timed-out worker.
        let snapshot = match self.state.try_lock() {
            Ok(mut state) => std::mem::take(&mut *state),
            Err(std::sync::TryLockError::Poisoned(err)) => std::mem::take(&mut *err.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => Snapshot::default(),
        };
        self.state = Arc::new(Mutex::new(snapshot));
        false
    }
    pub(crate) fn drain(mut self, start: i64, end: i64, path: &Path) -> Result<ReplaySnapshot> {
        self.seal();
        // Offline replay promises exhaustive processing of the input sequence.
        let incomplete = if self.replay {
            let mut failed = false;
            for worker in self.take_workers() {
                failed |= worker.join().is_err();
            }
            failed
        } else {
            !self.finish_until(std::time::Instant::now() + std::time::Duration::from_secs(12))
        };
        let mut s = std::mem::take(&mut *self.state.lock().unwrap());
        if let Some(stats) = self.tail_result {
            s.summary.merge_from(&stats);
        }
        let summary_captured = s.has_summary_card();
        let player_name_source = if s.summary_player_name.is_some() {
            Some(AccountNameSource::Summary)
        } else if s.player_name.is_some() {
            Some(AccountNameSource::LegendSelect)
        } else {
            None
        };
        let player_name = s
            .summary_player_name
            .clone()
            .or_else(|| s.player_name.clone());
        if s.mode.is_explicitly_non_ranked() && !s.summary.rp_verified {
            s.pre_rank = None;
            s.summary.rank_tier = None;
            s.summary.rank_points = None;
            s.summary.rp_delta = None;
        }
        if s.summary.rp_verified {
            s.mode = GameMode::Ranked;
        }
        s.rank_from_badge = s.summary.rank_tier.is_none() && s.pre_rank.is_some();
        s.summary.legend = s.legend.map(str::to_owned);
        s.summary.rank_tier = s.summary.rank_tier.or(s.pre_rank.take());
        let review_image = s.review_snapshot.take();
        let lines = std::mem::take(&mut s.lines);
        Ok(ReplaySnapshot {
            incomplete,
            lines,
            player_name,
            player_name_source,
            account_quality: 0,
            summary_captured,
            elims: s.elims,
            damage: s.live_damage,
            summary: s.summary.clone(),
            review_image,
            review: s.review(start, end, path),
        })
    }
    fn launch(
        start: i64,
        ocr: impl summary_ocr::OcrBackend + Send + 'static,
        load: impl FnOnce() -> Vec<MapTracker> + Send + 'static,
        replay: bool,
        hint: Option<String>,
        aspect_mode: AspectMode,
        session: SessionGeometry,
    ) -> Self {
        fn enqueue<T>(tx: &SyncSender<T>, v: T, replay: bool) -> bool {
            if replay {
                tx.send(v).is_ok()
            } else {
                tx.try_send(v).is_ok()
            }
        }
        let state = Shared::default();
        if let Some(name) = hint.as_ref().filter(|s| !s.is_empty()) {
            let mut snap = state.lock().unwrap();
            snap.named_player = true;
            snap.player_name = Some(name.clone());
        }
        let (tx, rx) = sync_channel::<(i64, ReadFrame, bool)>(1);
        let (flash_tx, flash_rx) = sync_channel::<(i64, ReadFrame)>(FLASH_FRAME_CAPACITY);
        let (map_tx, map_rx) = sync_channel::<(i64, Arc<RgbImage>, bool, FrameGeometry)>(1);
        let (ocr_tx, ocr_rx) = sync_channel::<OcrFrame>(2);
        let flash_ocr_tx = ocr_tx.clone();
        let flash_session = session.clone();
        let flash_worker = spawn_flash_capture(flash_rx, flash_ocr_tx, flash_session, aspect_mode);
        let (tail_tx, tail_rx) = sync_channel::<(i64, ReadTail)>(1);
        let tail = Arc::new(Mutex::new(HudTail::default()));
        let tail_data = tail.clone();
        let tail_worker = thread::spawn(move || {
            if !replay {
                low_priority();
            }
            for (t, read) in tail_rx {
                if let Ok(plate) = read() {
                    tail_data.lock().unwrap().push(t, &plate);
                }
            }
        });
        let data = state.clone();
        let maps_worker = thread::spawn(move || {
            if !replay {
                low_priority();
            }
            let mut maps = load();
            if replay && maps.is_empty() {
                eprintln!(
                    "No reference maps loaded. Run scripts/fetch-map-assets.py to enable map tracking."
                );
            }
            for (t, img, locate, geometry) in map_rx {
                scan_map(&mut maps, &data, t, &img, locate, geometry)
            }
        });
        let data = state.clone();
        let ocr_tail = tail.clone();
        let center_player = hint.as_deref().is_none_or(str::is_empty);
        let ocr_worker = thread::spawn(move || {
            if !replay {
                low_priority();
            }
            #[cfg(windows)]
            let _runtime = apex_pipeline::decode::Runtime::start().ok();
            let matcher = crate::session::bundled_matcher().ok();
            let mut counters = HudCounterTracker::default();
            let mut next_full = 0;
            let mut ranked = RankedObserver::default();
            let mut page_calibrator = summary_ocr::PageCalibrator::default();
            let mut was_post = false;
            let mut hint = hint.filter(|s| !s.is_empty());
            let mut identity = PlayerIdentity::default();
            for OcrFrame {
                t,
                image: source,
                post,
                spec,
                geometry,
                force,
            } in ocr_rx
            {
                let normalized;
                let img = if geometry.horizontal_stretch_factor == 1.0 {
                    source.as_ref()
                } else {
                    normalized = unstretch_frame(&source, geometry);
                    &normalized
                };
                if spec && !post {
                    if let Some(name) = spectator::read_nameplate(&source, geometry, &ocr) {
                        data.lock().unwrap().observe_spectator_name(t, &name);
                    }
                }
                // Green 2026 summary tab stays visible across recap, stats and RP.
                // These pages can each last less than the normal four-second interval.
                let post = post || summary_tabs(&source, geometry);
                let (placement, kills, assists) = {
                    let snap = data.lock().unwrap();
                    (
                        snap.summary.placement,
                        snap.summary.kills,
                        snap.summary.assists,
                    )
                };
                if let Some(stats) = ranked
                    .observe_for_match(t, &source, geometry, &ocr, post, placement, kills, assists)
                {
                    data.lock().unwrap().merge_card(
                        stats,
                        SummaryStats::default(),
                        SummaryStats::default(),
                    );
                }
                // The elimination banner precedes the animated squad ribbon.
                // Detect the three large white glyphs of 排名第 before reading digits.
                let recap = source.height() >= 720
                    && summary_tab(&source, geometry, 30, layout::Anchor::TopLeft);
                if !post && !spec && !recap {
                    if let Some(round) = ring::hud_round(&source, geometry, &ocr) {
                        data.lock().unwrap().hud_ring_round = Some(round);
                    }
                }
                if !post
                    && !spec
                    && !recap
                    && identity.observe(t, &source, geometry, &ocr, &mut hint, &data)
                {
                    continue;
                }
                if recap && let Some(place) = elimination_place(&source, geometry, &ocr) {
                    data.lock().unwrap().summary.placement = Some(place);
                }
                // A very short card can fall between scene transitions. Check
                // inexpensive color/shape evidence before throttling full OCR.
                let shape = apex_vision::digit_template::player_card(img);
                let post = post || shape.is_some();
                if shape.is_some() {
                    retain_review_snapshot(&data, img);
                }
                if post || spec || recap {
                    recover_tail(&mut counters, &ocr_tail, &data, t);
                }
                if !post && !spec && !recap {
                    let sample = hud_counter::read_with_geometry(&source, &ocr, geometry);
                    let jumps = counters.update(t, sample, false);
                    let mut snapshot = data.lock().unwrap();
                    snapshot.deltas.extend(jumps);
                    snapshot.elims = counters.elims();
                    snapshot.live_assists = counters.assists();
                    snapshot.live_participations = counters.participations();
                    snapshot.live_damage = counters.damage();
                } else {
                    counters.update(t, None, true);
                }
                let force_full = post && !was_post || recap;
                was_post = post;
                if !force_full && !force && t < next_full {
                    if hint.is_none()
                        && let Some(shape) = shape.clone()
                    {
                        data.lock().unwrap().merge_card(
                            SummaryStats::default(),
                            SummaryStats::default(),
                            shape,
                        );
                    }
                    continue;
                }
                next_full = t + if post { 1000 } else { 4000 };
                if !post && let Some(m) = &matcher {
                    let gray = imageops::grayscale(img);
                    let thumb = imageops::resize(&gray, 640, 360, Triangle);
                    let layout = apex_events::layout::Layout::from_ratio(
                        img.width() as f64 / img.height() as f64,
                    );
                    if let Ok(frame) = apex_events::cv::Image::new(640, 360, 1, thumb.into_raw())
                        && let Ok(scene) = m.classify_frame(&frame, layout, false)
                        && matches!(scene.kind, "in_match_hud" | "pre_match" | "lobby")
                    {
                        continue;
                    }
                }
                let mut boxes = ocr.recognize_boxes(img).unwrap_or_default();
                if geometry.horizontal_stretch_factor == 1.0 {
                    summary_ocr::reference_boxes_with_geometry(&mut boxes, geometry);
                }
                page_calibrator.calibrate(&mut boxes, geometry);
                if let Some(place) = boxes.iter().find_map(|b| banner_placement(&b.text)) {
                    data.lock().unwrap().summary.placement = Some(place);
                }
                let kind = summary_ocr::classify_ocr_screen(&boxes);
                if matches!(kind, summary_ocr::OcrScreenKind::Summary) {
                    let name = hint
                        .as_deref()
                        .and_then(|previous| summary_ocr::summary_player_name(&boxes, previous))
                        .or_else(|| {
                            hint.is_none()
                                .then(|| {
                                    summary_ocr::summary_local_player_name(&boxes)
                                        .or_else(|| summary_ocr::death_recap_player_name(&boxes))
                                })
                                .flatten()
                        });
                    if let Some(name) = name {
                        if hint.as_deref() != Some(name.as_str()) {
                            hint = Some(name.clone());
                        }
                        let mut snap = data.lock().unwrap();
                        snap.named_player = true;
                        snap.player_name = Some(name);
                    }
                }
                let recognized = matches!(
                    &kind,
                    summary_ocr::OcrScreenKind::Summary | summary_ocr::OcrScreenKind::Ranked
                );
                if recognized {
                    retain_review_snapshot(&data, img);
                }
                if !recognized && shape.is_none() && !(replay && post) {
                    continue;
                }
                let mut parsed =
                    recognized.then(|| summary_ocr::parse_spatial_summary(&boxes, hint.as_deref()));
                let summary_player_name = (post
                    && matches!(&kind, summary_ocr::OcrScreenKind::Summary))
                .then(|| {
                    hint.as_deref()
                        .and_then(|hint| summary_ocr::summary_player_name(&boxes, hint))
                })
                .flatten();
                let squad = matches!(kind, summary_ocr::OcrScreenKind::Summary)
                    .then(|| summary_ocr::parse_spatial_squad(&boxes, hint.as_deref()))
                    .unwrap_or_default();
                let ambiguous = !squad.is_empty() && !squad.iter().any(|m| m.is_local);
                let mut local = SummaryStats::default();
                let mut template = SummaryStats::default();
                if post
                    && !ambiguous
                    && (shape.is_some() || matches!(&kind, summary_ocr::OcrScreenKind::Summary))
                    && !hint
                        .as_deref()
                        .and_then(|h| summary_ocr::player_column(&boxes, h))
                        .is_some_and(|x| !(0.37..0.63).contains(&x))
                {
                    parsed.get_or_insert_with(Default::default);
                    template = shape.unwrap_or_default();
                    let lines = summary_ocr::player_card_image(img)
                        .and_then(|card| {
                            ocr.recognize_layout(&card, apex_vision::ppocr::OcrLayout::Card)
                                .ok()
                        })
                        .unwrap_or_default();
                    let row = |lo, hi| {
                        lines
                            .iter()
                            .find(|b| b.x < 0.12 && (lo..hi).contains(&b.y))
                            .map(|b| b.text.trim())
                    };
                    if let Some([k, a, n]) = row(0.32, 0.44).and_then(summary_ocr::card_counts) {
                        local.kills = Some(k);
                        local.assists = Some(a);
                        local.knocks = Some(n);
                    }
                    local.damage = row(0.55, 0.66).and_then(summary_ocr::card_damage);
                    local.survival_secs = row(0.74, 0.88).and_then(summary_ocr::card_time);
                }
                if post && let Some(stats) = &mut parsed {
                    stats.placement = gold_placement(&source, geometry, &ocr).or(stats.placement);
                }
                if let Some(mut stats) = parsed {
                    // A gameplay badge or a spectator's RP is not a final balance.
                    if !post {
                        stats.placement = None;
                        stats.rank_points = None;
                        stats.rank_tier = None;
                        stats.rp_delta = None;
                    }
                    if matches!(kind, summary_ocr::OcrScreenKind::Ranked) {
                        let spatial_delta = stats.top_rp_delta.or(stats.rp_delta);
                        let roi_delta = (post && summary_ocr::ranked_progress(&boxes))
                            .then(|| rp_delta(&source, geometry, &ocr))
                            .flatten();
                        let source_conflict = spatial_delta.is_some()
                            && roi_delta.is_some()
                            && spatial_delta != roi_delta;
                        let matching_direct = spatial_delta.is_some() && spatial_delta == roi_delta;
                        let direct_evidence = matching_direct
                            || stats.breakdown_total_rp.is_some()
                            || stats.combat_rp.is_some()
                            || stats.bonus_rp.is_some()
                            || stats.placement_rp.is_some()
                            || stats.next_tier.is_none()
                                && stats.rank_points.is_some_and(|points| points >= 1000)
                                && stats.rank_tier.is_some();
                        if source_conflict {
                            stats.field_conflicts.push(summary_ocr::FieldConflict {
                                field: "rp_delta",
                                code: "rp_delta_source_mismatch",
                                message: format!(
                                    "顶部空间 OCR 读数 {spatial_delta:?} 与专用 ROI 读数 {roi_delta:?} 冲突"
                                ),
                            });
                            stats.rp_delta = stats.breakdown_total_rp;
                        } else if !direct_evidence {
                            stats.rp_delta = None;
                            stats.top_rp_delta = None;
                        }
                    }
                    let mut snap = data.lock().unwrap();
                    if snap.summary.placement.is_some()
                        && stats.placement == Some(1)
                        && !boxes
                            .iter()
                            .any(|b| b.text.contains("捍卫者") || b.text.contains("CHAMPION"))
                    {
                        stats.placement = None;
                    }
                    if let Some(name) = summary_player_name {
                        snap.summary_player_name = Some(name);
                        snap.named_player = true;
                    }
                    if matches!(&kind, summary_ocr::OcrScreenKind::Summary) {
                        if let Some(mode) = boxes.iter().filter(|b| b.y < 0.22).find_map(|b| {
                            let mode = apex_vision::game_mode::parse_summary_game_mode(&b.text);
                            (mode != GameMode::Unknown).then_some(mode)
                        }) && snap.mode == GameMode::Unknown
                        {
                            snap.mode = mode;
                        }
                        snap.merge_squad(squad);
                    }
                    if snap.summary_player_name.is_some() || snap.player_name.is_some() {
                        snap.capture_roster(summary_ocr::squad_player_names(&boxes));
                    }
                    snap.merge_card(stats, local, template);
                }
                // Keep raw post-match text even when OCR missed the screen label.
                if replay {
                    let mut snap = data.lock().unwrap();
                    for b in boxes {
                        if snap.lines.len() >= 80 {
                            break;
                        }
                        if !b.text.trim().is_empty() && !snap.lines.contains(&b.text) {
                            snap.lines.push(b.text)
                        }
                    }
                }
            }
            let (placement, kills, assists) = {
                let snap = data.lock().unwrap();
                (
                    snap.summary.placement,
                    snap.summary.kills,
                    snap.summary.assists,
                )
            };
            if let Some(stats) = ranked.observe_for_match(
                i64::MAX,
                &image::RgbImage::new(1, 1),
                FrameGeometry::new(1, 1, aspect_mode),
                &ocr,
                false,
                placement,
                kills,
                assists,
            ) {
                data.lock().unwrap().merge_card(
                    stats,
                    SummaryStats::default(),
                    SummaryStats::default(),
                );
            }
            tail_worker.join().expect("HUD tail worker panicked");
            recover_tail(&mut counters, &ocr_tail, &data, i64::MAX);
        });
        let data = state.clone();
        let event_tail = tail.clone();
        let event_worker = thread::spawn(move || {
            if !replay {
                low_priority();
            }
            let Ok(profile) = apex_events::load_default_profile() else {
                return;
            };
            let Ok(detector) = Detector::new(&profile, 1., None, None) else {
                return;
            };
            let mut events = EventTracker::new(&profile, None);
            let mut life = apex_vision::death::LifeDetector::default();
            let mut alive_hud = false;
            let mut next = 0;
            let mut next_map = 0;
            let mut previous = None;
            let mut wipe = -5000;
            let matcher = crate::session::bundled_matcher().ok();
            let mut votes = StretchVotes::default();
            let mut bar_votes = BlackBarVotes::default();
            let mut size = (0, 0);
            for (t, read, post) in rx {
                let Ok(img) = read() else { continue };
                let img = Arc::new(img);
                let tail_geometry = session.get(img.width(), img.height(), aspect_mode);
                let post = post || summary_tabs(&img, tail_geometry);
                if replay {
                    event_tail
                        .lock()
                        .unwrap()
                        .push_frame(t, &img, tail_geometry);
                }
                let mut spec = false;
                let mut resolved = None;
                if let Ok((b, sp)) = hud(&img, &profile)
                    && let Ok((prepared, icon)) = detector.prepare(&b, &sp)
                    && let Ok(mut frame) = detector.resolve(&prepared)
                {
                    spec = frame.spectating;
                    if !spec && icon.kind.as_deref() == Some("elim") {
                        frame.kind = Some("kill".into());
                        frame.score = icon.skull;
                    }
                    resolved = Some((frame, icon.kind.as_deref() == Some("squad_wipe")));
                }
                let cue = apex_vision::death::signal(&img);
                // A frozen writer must still see fresh personal HUD evidence to resume.
                if post || spec {
                    alive_hud = false;
                }
                if t >= next {
                    if size != img.dimensions() {
                        size = img.dimensions();
                        votes = StretchVotes::default();
                        bar_votes = BlackBarVotes::default();
                    }
                    let bars = bar_votes.vote(img.as_raw(), img.width(), img.height());
                    session.confirm_black_bars(img.width(), img.height(), aspect_mode, bars);
                    let observed = matcher
                        .as_ref()
                        .filter(|_| !post && !spec)
                        .and_then(|m| hud_stretch(m, &img));
                    alive_hud = observed.is_some();
                    if aspect_mode == AspectMode::Auto && votes.confirmed().is_none() {
                        votes.vote(observed);
                        if let Some(f) = votes.confirmed() {
                            session.confirm(size.0, size.1, f);
                        }
                    }
                }
                let update = life.feed(t, cue, spec, post, alive_hud);
                let frozen = spec
                    || matches!(
                        life.state(),
                        apex_vision::death::LifeState::Eliminated
                            | apex_vision::death::LifeState::Respawned
                    );
                {
                    let mut snapshot = data.lock().unwrap();
                    snapshot.update_life(t, life.state(), spec, update.death);
                    if let Some(at) = update.downed {
                        snapshot.extra(at, "self_downed");
                    }
                    if let Some(at) = update.death {
                        snapshot.extra(at, "death");
                    }
                }
                if let Some((frame, squad_wipe)) = resolved
                    && !frozen
                {
                    if squad_wipe && t - wipe >= 4000 {
                        data.lock().unwrap().extra(t, "squad_wipe");
                        wipe = t
                    }
                    track(&mut previous, &data, &profile, &mut events, t, frame);
                }
                if t >= next || post {
                    next = (t / 1000 + 1) * 1000;
                    let geometry = session.get(img.width(), img.height(), aspect_mode);
                    if enqueue(&map_tx, (t, img.clone(), t >= next_map, geometry), replay)
                        && t >= next_map
                    {
                        next_map = (t / 2000 + 1) * 2000;
                    }
                    let _ = enqueue(
                        &ocr_tx,
                        OcrFrame {
                            t,
                            image: img,
                            post,
                            spec: frozen,
                            geometry,
                            force: false,
                        },
                        replay,
                    );
                } else if center_player
                    && matches!(
                        aspect_mode,
                        AspectMode::Auto | AspectMode::Native | AspectMode::Native21x9
                    )
                    && votes.confirmed().unwrap_or(1.) == 1.
                    && let Some(shape) = apex_vision::digit_template::player_card(&img)
                    && !data.lock().unwrap().named_player
                {
                    // Sub-second cards can disappear entirely between OCR samples.
                    // Reuse frames already submitted for events. Never enqueue full
                    // OCR or assume the central column for a named player here.
                    data.lock().unwrap().merge_card(
                        SummaryStats::default(),
                        SummaryStats::default(),
                        shape,
                    );
                }
            }
        });
        Self {
            tx: Some(tx),
            flash_tx: Some(flash_tx),
            tail_tx: Some(tail_tx),
            state,
            start,
            replay,
            tail_result: None,
            workers: vec![event_worker, maps_worker, flash_worker, ocr_worker],
        }
    }
    pub fn submit_tail(&self, t: i64, read: ReadTail) -> bool {
        self.tail_tx
            .as_ref()
            .is_some_and(|tx| tx.try_send((t, read)).is_ok())
    }
    pub(crate) fn probe(
        &self,
        t: i64,
        g: FrameGeometry,
        strip: impl FnOnce() -> Result<Vec<u8>> + Send + 'static,
        read: ReadFrame,
    ) -> bool {
        let Some(tx) = self.flash_tx.as_ref() else {
            return false;
        };
        tx.try_send((
            t,
            Box::new(move || {
                if settlement_strip(&strip()?, g) {
                    read()
                } else {
                    Ok(RgbImage::new(0, 0))
                }
            }),
        ))
        .is_ok()
    }
    pub fn submit(&self, t: i64, read: ReadFrame, post: bool) -> bool {
        if post {
            self.flash_tx
                .as_ref()
                .is_some_and(|tx| tx.try_send((t, read)).is_ok())
        } else {
            self.tx
                .as_ref()
                .is_some_and(|tx| tx.try_send((t, read, false)).is_ok())
        }
    }
    pub fn counts(&self) -> Option<Counts> {
        self.state.try_lock().ok().map(|s| s.counts())
    }
    pub(crate) fn finalize_with_snapshot(
        self,
        video: &Path,
        end: i64,
        session_account: Option<(&str, u8)>,
    ) -> Result<ReplaySnapshot> {
        let start = self.start;
        let mut snapshot = self.drain(start, end, video)?;
        let detected = snapshot
            .player_name
            .as_deref()
            .zip(snapshot.player_name_source);
        let selected = select_account_name(session_account, detected);
        if let Some((name, quality)) = selected {
            snapshot.review.game.account_name = name.clone();
            snapshot.player_name = Some(name);
            snapshot.account_quality = quality;
        } else {
            snapshot.review.game.account_name.clear();
            snapshot.player_name = None;
        }
        Ok(snapshot)
    }
    #[cfg(test)]
    pub(crate) fn finish_with_snapshot(
        self,
        video: &Path,
        db: &Path,
        end: i64,
        session_account: Option<(&str, u8)>,
    ) -> Result<ReplaySnapshot> {
        let mut snapshot = self.finalize_with_snapshot(video, end, session_account)?;
        save_finalized_review(&mut snapshot.review, snapshot.review_image.as_ref(), db)?;
        Ok(snapshot)
    }
    #[cfg(test)]
    pub fn finish(self, video: &Path, db: &Path, end: i64) -> Result<Review> {
        Ok(self.finish_with_snapshot(video, db, end, None)?.review)
    }
}

#[test]
fn champion_and_top_three_negative_rp_are_rejected() {
    assert_eq!(
        plausible_rp_delta(Some(-8), Some(1), Some(3), Some(10)),
        None
    );
    assert_eq!(plausible_rp_delta(Some(-48), Some(1), None, None), None);
    assert_eq!(
        plausible_rp_delta(Some(-8), Some(2), Some(1), Some(0)),
        None
    );
    assert_eq!(
        plausible_rp_delta(Some(203), Some(1), Some(3), Some(10)),
        Some(203)
    );
    assert_eq!(
        plausible_rp_delta(Some(-48), Some(8), Some(1), Some(1)),
        Some(-48)
    );
}

#[test]
fn tail_readbacks_are_throttled_without_blocking_capture() {
    let mut next = 0;
    let accepted = (0..1000)
        .filter(|ms| tail_sample_due(*ms, &mut next))
        .count();
    assert_eq!(accepted, 10);
    let mut next = 0;
    assert!(tail_sample_due(0, &mut next));
    assert!(!tail_sample_due(99, &mut next));
    assert!(tail_sample_due(100, &mut next));
}

#[test]
fn hud_tail_is_bounded_and_rejects_blank_frames() {
    let mut tail = HudTail::default();
    let plate = GrayImage::new(hud_counter::TAIL_WIDTH, hud_counter::TAIL_HEIGHT);
    for i in 0..100 {
        tail.push(i, &plate);
    }
    assert_eq!(tail.frames.len(), TAIL_CAPACITY);
    assert_eq!(tail.frames.front().unwrap().0, 8);
    let bytes = tail
        .frames
        .iter()
        .map(|(_, frame)| frame.len())
        .sum::<usize>();
    assert!(bytes <= 1_200_000, "{bytes}");
    assert!(
        tail.take(i64::MAX)
            .into_iter()
            .all(|(_, read)| read.is_none())
    );
    assert!(tail.frames.is_empty());
}

#[test]
fn summary_damage_requires_agreement_when_it_diverges_from_hud() {
    let mut votes = FieldVotes::default();
    assert_eq!(votes.choose([Some(726), None, None], Some(926), true), None);
    assert_eq!(
        votes.choose([None, None, Some(726)], Some(926), true),
        Some(726)
    );
    let mut votes = FieldVotes::default();
    assert_eq!(
        votes.choose([Some(5000), None, None], Some(1681), true),
        None
    );
    assert_eq!(
        votes.choose([Some(5000), None, None], Some(1681), true),
        Some(5000)
    );
}

#[test]
fn big_map_registration_recovers_pan_and_zoom() {
    let mut seed = 71u32;
    let map = GrayImage::from_fn(512, 512, |_, _| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        image::Luma([(seed >> 24) as u8])
    });
    let pack = Pack::default();
    let tracker = MapTracker::new(pack, map.clone());
    let viewport =
        image::DynamicImage::ImageLuma8(imageops::crop_imm(&map, 100, 80, 192, 192).to_image())
            .to_rgb8();
    let mut frame = RgbImage::new(960, 540);
    let resized = imageops::resize(&viewport, 475, 420, Triangle);
    imageops::replace(&mut frame, &resized, 243, 44);
    let (fix, side) = tracker
        .register_big_map(&frame, FrameGeometry::new(960, 540, AspectMode::Native))
        .unwrap();
    assert_eq!(side, 192);
    assert!((fix.x - 196.).abs() <= 1., "{fix:?}");
    assert!((fix.y - 176.).abs() <= 1., "{fix:?}");
}

#[test]
fn ring_detection_does_not_require_map_assets() {
    let img = RgbImage::from_fn(960, 540, |x, y| {
        let in_map = (237..723).contains(&x) && (27..513).contains(&y);
        let dx = (x as f64 - 480.5) / 142.5;
        let dy = (y as f64 - 254.) / 126.;
        let value = if in_map && (dx.hypot(dy) - 1.).abs() < 0.015 {
            240
        } else if in_map {
            90
        } else {
            0
        };
        image::Rgb([value; 3])
    });
    let state = Shared::default();
    scan_map(
        &mut [],
        &state,
        0,
        &img,
        true,
        FrameGeometry::new(960, 540, AspectMode::Auto),
    );
    let state = state.lock().unwrap();
    assert_eq!(state.rings.len(), 1);
    assert!(
        (state.rings[0].radius - 300.).abs() < 2.,
        "{:?}",
        state.rings
    );
    assert_eq!(state.rings[0].source, "full_map");
}

#[test]
fn only_consecutive_hud_votes_can_select_a_stretch() {
    for factor in [4. / 3., 10. / 9.] {
        let mut votes = StretchVotes::default();
        for interrupt in [Some(1.), None, Some(1.)] {
            for _ in 0..4 {
                votes.vote(Some(factor));
                assert_eq!(votes.confirmed(), None);
            }
            votes.vote(interrupt);
        }
        for _ in 0..5 {
            votes.vote(Some(factor));
        }
        assert_eq!(votes.confirmed(), Some(factor));
    }
}

#[test]
fn auto_requires_health_and_minimap_templates() -> Result<()> {
    let matcher = crate::session::bundled_matcher()?;
    let mut sample = RgbImage::new(640, 360);
    let minimap = image::load_from_memory(include_bytes!(
        "../../../templates/apex/scene/ranked_minimap.png"
    ))?
    .to_rgb8();
    let health = image::load_from_memory(include_bytes!(
        "../../../templates/apex/scene/ranked_health.png"
    ))?
    .to_rgb8();
    imageops::replace(&mut sample, &minimap, 12, 12);
    assert_eq!(hud_stretch(&matcher, &sample), None);
    imageops::replace(&mut sample, &health, 36, 316);
    assert_eq!(hud_stretch(&matcher, &sample), Some(1.));
    for factor in [10. / 9., 4. / 3.] {
        let mut frame = imageops::resize(&sample, (1920. * factor) as u32, 1080, imageops::Nearest);
        let mut frame = imageops::crop(&mut frame, 0, 0, 1920, 1080).to_image();
        for y in [52, 266] {
            for x in (49. * factor) as u32..(292. * factor) as u32 {
                frame.put_pixel(x, y, image::Rgb([235; 3]));
            }
        }
        assert_eq!(hud_stretch(&matcher, &frame), Some(factor));
    }
    Ok(())
}

#[test]
fn stretched_frame_feeds_minimap_and_hud_extraction() -> Result<()> {
    struct StretchedHud;
    impl summary_ocr::OcrBackend for StretchedHud {
        fn read(&self, _: &image::GrayImage) -> std::io::Result<String> {
            Ok(String::new())
        }
        fn recognize_layout(
            &self,
            img: &RgbImage,
            layout: apex_vision::ppocr::OcrLayout,
        ) -> std::io::Result<Vec<summary_ocr::OcrBox>> {
            if img.height() != 43 {
                return Ok(vec![]);
            }
            assert_eq!(layout, apex_vision::ppocr::OcrLayout::HudStrip);
            assert_eq!(img.width(), 173);
            Ok(["3", "2", "500"]
                .into_iter()
                .enumerate()
                .map(|(i, text)| summary_ocr::OcrBox {
                    text: text.into(),
                    x: 0.1 + i as f32 * 0.2,
                    y: 0.5,
                    w: 0.1,
                    h: 0.1,
                })
                .collect())
        }
    }

    let pack = Pack::default();
    let mut map = image::GrayImage::from_fn(128, 128, |x, y| {
        image::Luma([((x * 317 + y * 53 + x * y * 27) % 251) as u8])
    });
    for y in 18..98 {
        for x in 12..92 {
            if x < 14 || x >= 90 || y < 20 || y >= 96 {
                map.put_pixel(x, y, image::Luma([235]));
            }
        }
    }
    let engine =
        LiveMatchAnalyzer::spawn_with_aspect(0, StretchedHud, Vec::new, AspectMode::Stretch4x3);
    let geometry = FrameGeometry::new(640, 360, AspectMode::Stretch4x3);
    assert!((geometry.horizontal_stretch_factor - 4.0 / 3.0).abs() < 1e-6);
    let native = FrameGeometry::new(640, 360, AspectMode::Native);
    assert_eq!(
        layout::bounds_with_geometry(native, pack.minimap),
        layout::bounds(640, 360, pack.minimap)
    );
    let (x, y, w, h) = layout::bounds_with_geometry(geometry, pack.minimap).unwrap();
    let tile = imageops::crop_imm(&map, 12, 18, 80, 80).to_image();
    let logical = imageops::resize(&tile, 86, 86, imageops::Nearest);
    let physical =
        image::DynamicImage::ImageLuma8(imageops::resize(&logical, w, h, imageops::Nearest))
            .to_rgb8();
    let mut frame = RgbImage::from_pixel(640, 360, image::Rgb([12; 3]));
    imageops::replace(&mut frame, &physical, x as i64, y as i64);
    let detected = FrameGeometry::from_frame(frame.as_raw(), 640, 360, AspectMode::Auto);
    assert!((detected.horizontal_stretch_factor - 4.0 / 3.0).abs() < 1e-6);
    assert_eq!(
        hud_counter::read_with_geometry(&frame, &StretchedHud, detected),
        Some([3, 2, 0, 500])
    );
    let minimap = gray_roi(&imageops::grayscale(&frame), pack.minimap, detected).unwrap();
    assert_eq!(minimap.dimensions(), (87, 87));
    assert!(minimap.as_raw().iter().any(|v| *v > 200));
    engine.push(0, frame.clone(), false)?;
    engine.push(1000, frame, false)?;
    let start = std::time::Instant::now();
    loop {
        {
            let state = engine.state.lock().unwrap();
            if state.elims == Some(3) && state.live_damage == Some(500) {
                break;
            }
        }
        if start.elapsed().as_secs() >= 5 {
            let state = engine.state.lock().unwrap();
            panic!(
                "stretched sample timed out: elims={:?} damage={:?}",
                state.elims, state.live_damage
            );
        }
        thread::sleep(std::time::Duration::from_millis(10));
    }
    let snapshot = engine.drain(0, 1000, Path::new("stretched.mp4"))?;
    assert_eq!(snapshot.elims, Some(3));
    assert_eq!(snapshot.damage, Some(500));
    Ok(())
}

#[test]
fn live_without_media() -> Result<()> {
    struct Screens;
    impl summary_ocr::OcrBackend for Screens {
        fn read(&self, img: &image::GrayImage) -> std::io::Result<String> {
            Ok(match img.get_pixel(0, 0)[0] {
                100 => "SQUAD PLACED #3 DAMAGE 1620 ASSISTS 2",
                200 => "Diamond III +128 RP Total RP 13110",
                _ => "",
            }
            .into())
        }
    }
    let map = image::GrayImage::from_fn(128, 128, |x, y| {
        image::Luma([((x * 317 + y * 53 + x * y * 27) % 251) as u8])
    });
    let tracker = minimap::Tracker::new(&map);
    let engine = LiveMatchAnalyzer::spawn(10000, Screens, move || {
        vec![MapTracker {
            pack: serde_json::from_str(include_str!(
                "../../../packs/s2026-ranked/storm_point.json"
            ))
            .unwrap(),
            tracker,
            side: 80,
            last: None,
        }]
    });
    let wait = |ready: &dyn Fn(&Snapshot) -> bool| {
        let start = std::time::Instant::now();
        while !ready(&engine.state.lock().unwrap()) {
            assert!(start.elapsed().as_secs() < 15, "live sample timed out");
            thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let skull = image::load_from_memory(include_bytes!("../../../templates/apex/icons/skull.png"))?
        .to_rgb8();
    for t in [0, 250, 2000, 3000, 4000, 6000] {
        let mut img = RgbImage::new(1920, 1080);
        if t < 1000 {
            imageops::replace(&mut img, &skull, 800, 760);
        }
        let tile = imageops::crop_imm(&map, if t == 0 { 12 } else { 22 }, 18, 80, 80).to_image();
        let tile =
            image::DynamicImage::ImageLuma8(imageops::resize(&tile, 224, 198, imageops::Nearest))
                .to_rgb8();
        imageops::replace(&mut img, &tile, 58, 60);
        img.put_pixel(
            0,
            0,
            image::Rgb(
                [match t {
                    3000 => 100,
                    4000 => 200,
                    _ => 0,
                }; 3],
            ),
        );
        engine.push(t, img, true)?;
        match t {
            0 => wait(&|s| !s.path.is_empty()),
            250 => wait(&|s| s.counts().kills == 1),
            2000 => wait(&|s| s.path.len() == 2 && s.map.is_none()),
            3000 => wait(&|s| s.summary.damage.is_some()),
            4000 => wait(&|s| s.summary.rp_delta.is_some() && s.path.len() == 3 && s.map.is_none()),
            _ => wait(&|s| s.summary.rp_delta.is_some() && s.path.len() == 4 && s.map.is_some()),
        }
    }
    assert_eq!(engine.counts().unwrap().kills, 1);
    assert!(engine.counts().unwrap().summary);
    assert_eq!(
        engine.counts().unwrap().rank_tier.as_deref(),
        Some("Diamond III")
    );
    assert_eq!(engine.counts().unwrap().rank_points, Some(13110));
    let tmp = tempfile::tempdir()?;
    let db = tmp.path().join("review.sqlite");
    let video = tmp.path().join("does-not-exist.mp4");
    let started = std::time::Instant::now();
    let review = engine.finish(&video, &db, 15000)?;
    eprintln!("live finish {:?}", started.elapsed());
    assert_eq!(
        Store::open(&db)?.review("apex-10000")?,
        Some(review.clone())
    );
    assert!(!video.exists());
    assert!(review.combat_events[0].map_x.is_some());
    assert_ne!(review.track_points[0].map_x, review.track_points[1].map_x);
    let stats = review.stats.unwrap();
    assert_eq!(
        (stats.kills, stats.damage, stats.rp_delta, stats.rank_points),
        (Some(1), Some(1620), Some(128), Some(13110))
    );
    Ok(())
}

#[test]
fn summary_flash_150ms_drains_into_original_match() -> Result<()> {
    struct SummaryPage(bool);
    impl summary_ocr::OcrBackend for SummaryPage {
        fn read(&self, _: &GrayImage) -> std::io::Result<String> {
            Ok(String::new())
        }
        fn recognize_layout(
            &self,
            img: &RgbImage,
            _: apex_vision::ppocr::OcrLayout,
        ) -> std::io::Result<Vec<summary_ocr::OcrBox>> {
            if img.get_pixel(0, 0)[0] != 100 {
                return Ok(Vec::new());
            }
            let bx = |x, y, text: &str| summary_ocr::OcrBox {
                text: text.into(),
                x,
                y,
                w: 0.12,
                h: 0.02,
            };
            let mut boxes = vec![
                summary_ocr::OcrBox {
                    text: "SQUAD PLACED #3 KILLS 4 ASSISTS 2 DAMAGE 1620".into(),
                    x: 0.,
                    y: 0.,
                    w: 1.,
                    h: 1.,
                },
                bx(0.40, 0.12, "三人组"),
                bx(0.65, 0.12, "小队排名"),
                bx(0.78, 0.12, "#3"),
            ];
            for (x, name, legend, counts, damage, time) in [
                (0.06, "Alpha", "Wraith", "2 / 1 / 3", "340", "10:01"),
                (0.37, "Bravo", "Horizon", "4 / 2 / 3", "1,620", "13:08"),
                (0.68, "Charlie", "Lifeline", "1 / 2 / 1", "500", "08:02"),
            ] {
                if self.0 && name == "Bravo" {
                    continue;
                }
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
            Ok(boxes)
        }
    }
    for (phase, missing) in [(0, false), (17, false), (42, false), (21, true)] {
        let engine = LiveMatchAnalyzer::spawn(10000, SummaryPage(missing), Vec::new);
        let g = FrameGeometry::new(1920, 1080, AspectMode::Auto);
        assert_eq!(settlement_row(g), 45);
        let mut next = 0;
        for tick in 0..=4 {
            let t = 1000 + phase + tick * 50;
            if !settlement_probe_due(t, &mut next, false, tick == 0) {
                continue;
            }
            let flash = (1050..1200).contains(&t);
            let strip = if flash { [70, 100, 20, 255] } else { [0; 4] };
            assert!(engine.probe(
                t,
                g,
                move || Ok(strip.repeat(1920)),
                Box::new(move || {
                    assert!(flash);
                    Ok(RgbImage::from_pixel(1920, 1080, image::Rgb([100; 3])))
                })
            ));
            thread::sleep(std::time::Duration::from_millis(50));
        }
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("review.sqlite");
        if missing {
            engine.finish_with_snapshot(
                Path::new("flash.mp4"),
                &db,
                11300,
                Some(("Bravo", 100)),
            )?;
            let r = Store::open(&db)?.review("apex-10000")?.unwrap();
            assert_eq!(r.game.account_name, "Bravo");
            assert_eq!(r.game.mode, "pubs");
            let stats = r.stats.unwrap();
            assert_eq!(
                (
                    stats.placement,
                    stats.kills,
                    stats.assists,
                    stats.knocks,
                    stats.damage
                ),
                (Some(3), None, None, None, None)
            );
            assert_eq!(r.squad_members.len(), 2);
            assert!(r.squad_members.iter().all(|m| !m.is_local));
            continue;
        }
        let review = engine.finish(Path::new("flash.mp4"), &db, 11300)?;
        assert_eq!(review.game.id, "apex-10000");
        assert!(review.game.needs_review);
        let stats = review.stats.unwrap();
        assert_eq!(
            (stats.placement, stats.kills, stats.assists, stats.damage),
            (Some(3), Some(4), Some(2), Some(1620))
        );
        assert_eq!(review.game.mode, "pubs");
        assert_eq!(review.squad_members.len(), 3);
        assert_eq!(Store::open(&db)?.stats("apex-10000")?, Some(stats));
        assert_eq!(
            Store::open(&db)?
                .review("apex-10000")?
                .unwrap()
                .squad_members,
            review.squad_members
        );
        assert_eq!(
            Store::open(&db)?.review("apex-10000")?.unwrap().game.mode,
            "pubs"
        );
    }
    Ok(())
}

#[test]
fn account_name_hygiene_rejects_mixed_script_ocr_and_prefers_clean_summary() {
    assert_eq!(
        account_name_score("MisakaMoto86口6", AccountNameSource::Summary),
        None
    );
    for garbled in ["MisakaMoto86〇6", "MisakaMoto86丨6", "MisakaMoto86一6"] {
        assert_eq!(
            account_name_score(garbled, AccountNameSource::LegendSelect),
            None
        );
    }
    let legend = account_name_score("MisakaMikoto6606", AccountNameSource::LegendSelect);
    let summary = account_name_score("MisakaMikoto6606", AccountNameSource::Summary);
    assert!(summary > legend);
    assert_eq!(
        select_account_name(
            Some(("MisakaMoto86", legend.unwrap())),
            Some(("MisakaMikoto6606", AccountNameSource::Summary)),
        ),
        Some(("MisakaMikoto6606".into(), summary.unwrap()))
    );
    assert_eq!(
        select_account_name(
            Some(("MisakaMikoto6606", summary.unwrap())),
            Some(("MisakaMikoto008", AccountNameSource::LegendSelect)),
        ),
        Some(("MisakaMikoto6606".into(), summary.unwrap()))
    );
}

#[test]
fn account_name_hygiene_rejects_streamer_mode_placeholders() {
    for placeholder in ["变幻4010", "变幻8刀3", "变幻945J", "Alter4010"] {
        assert_eq!(
            account_name_score(placeholder, AccountNameSource::LegendSelect),
            None,
            "{placeholder}"
        );
        assert_eq!(
            select_account_name(None, Some((placeholder, AccountNameSource::Summary))),
            None,
            "{placeholder}"
        );
    }
    for real_name in [
        "MisakaMikoto6606",
        "MisakaMikoto008",
        "xgboost",
        "星大派大星ovo",
    ] {
        assert!(
            account_name_score(real_name, AccountNameSource::LegendSelect).is_some(),
            "{real_name}"
        );
    }
}

#[test]
fn detected_player_name_is_saved_as_account() -> Result<()> {
    let engine = LiveMatchAnalyzer::spawn_empty(10000);
    engine.state.lock().unwrap().player_name = Some(" MisakaMikoto008 ".into());
    let tmp = tempfile::tempdir()?;
    let db = tmp.path().join("review.sqlite");
    let review = engine.finish(Path::new("match.mp4"), &db, 15000)?;
    assert_eq!(review.game.account_name, "MisakaMikoto008");
    assert_eq!(
        Store::open(&db)?.review("apex-10000")?,
        Some(review),
        "the persisted snapshot must include the detected account"
    );
    Ok(())
}

#[test]
fn finish_waits_for_submitted_frames_before_saving() -> Result<()> {
    let engine = LiveMatchAnalyzer::spawn(10000, summary_ocr::Templates, Vec::new);
    let state = engine.state.clone();
    engine
        .tx
        .as_ref()
        .unwrap()
        .send((
            0,
            Box::new(move || {
                thread::sleep(std::time::Duration::from_millis(100));
                state.lock().unwrap().summary.kills = Some(7);
                Ok(RgbImage::new(640, 360))
            }),
            false,
        ))
        .unwrap();
    let tmp = tempfile::tempdir()?;
    let db = tmp.path().join("review.sqlite");
    let review = engine.finish(Path::new("match.mp4"), &db, 15000)?;
    assert_eq!(review.stats.as_ref().unwrap().kills, Some(7));
    assert_eq!(
        Store::open(&db)?.review("apex-10000")?,
        Some(review),
        "the persisted snapshot must include all accepted frames"
    );
    Ok(())
}

#[test]
fn bgra_live_banners() -> Result<()> {
    let engine = LiveMatchAnalyzer::spawn(0, summary_ocr::Templates, Vec::new);
    for (base, bytes, x, y, gap) in [
        (
            100,
            include_bytes!("../../apex-events/tests/fixtures/en/pos/knock_a002500.png").as_slice(),
            560,
            700,
            250,
        ),
        (
            1100,
            include_bytes!("../../../templates/apex/icons/skull.png").as_slice(),
            800,
            760,
            500,
        ),
        (
            2100,
            include_bytes!("../../../templates/apex/icons/hand.png").as_slice(),
            800,
            760,
            250,
        ),
    ] {
        let mut img = image::RgbaImage::new(1920, 1080);
        imageops::replace(&mut img, &image::load_from_memory(bytes)?.to_rgba8(), x, y);
        for px in img.pixels_mut() {
            px.0.swap(0, 2)
        }
        for t in [base, base + gap] {
            let bgra = img.clone();
            engine
                .tx
                .as_ref()
                .unwrap()
                .send((t, Box::new(move || from_bgra(1920, 1080, &bgra)), false))
                .unwrap();
        }
    }
    let (tx, rx) = sync_channel(1);
    engine
        .tx
        .as_ref()
        .unwrap()
        .send((
            3000,
            Box::new(move || {
                tx.send(()).unwrap();
                anyhow::bail!("end of samples")
            }),
            false,
        ))
        .unwrap();
    rx.recv_timeout(std::time::Duration::from_secs(15))?;
    let mut state = engine.state.lock().unwrap();
    let c = state.counts();
    assert_eq!(
        (c.knocks, c.kills, c.assists),
        (1, 1, 1),
        "{:?}",
        state.events
    );
    state.summary.kills = Some(5);
    state.summary.assists = Some(0);
    let stats = std::mem::take(&mut *state)
        .review(0, 3000, Path::new("test.mp4"))
        .stats
        .unwrap();
    assert_eq!((stats.kills, stats.assists), (Some(5), Some(0)));
    Ok(())
}

#[test]
fn delayed_assist_does_not_duplicate_a_banner_or_hide_the_next_one() {
    let mut s = Snapshot::default();
    s.deltas.push(HudDeltaEvent {
        timestamp_ms: 30000,
        kind: "assist",
        new_total: 1,
        damage: None,
    });
    for t in [1000, 45000] {
        s.events.push(CombatEvent {
            timestamp_ms: t,
            kind: "assist_elim".into(),
            counted: true,
            ..Default::default()
        });
    }
    assert_eq!(s.counts().assists, 2);
    s.deltas.push(HudDeltaEvent {
        timestamp_ms: 31000,
        kind: "assist",
        new_total: 2,
        damage: None,
    });
    assert_eq!(s.counts().assists, 3);
}

#[test]
fn hud_banner_overlap() {
    let mut s = Snapshot::default();
    s.deltas.push(HudDeltaEvent {
        timestamp_ms: 5000,
        kind: "elim",
        new_total: 1,
        damage: Some(500),
    });
    assert_eq!(s.counts().kills, 1);
    s.events.push(CombatEvent {
        kind: "kill".into(),
        counted: true,
        ..Default::default()
    });
    for (t, n) in [(999, 1), (1000, 1), (9000, 1), (9001, 2)] {
        s.events[0].timestamp_ms = t;
        assert_eq!(s.counts().kills, n);
    }
    s.elims = Some(1);
    s.summary.kills = Some(1);
    assert!(s.missing().is_empty());
    s.live_damage = Some(500);
    assert_eq!(
        s.review(0, 12000, Path::new("test")).stats.unwrap().damage,
        Some(500)
    );
}

// The gold 第 glyph precedes the placement on the red squad ribbon.
// Its left edge moves when the number grows to two digits.
fn gold_placement(
    img: &RgbImage,
    geometry: FrameGeometry,
    ocr: &dyn summary_ocr::OcrBackend,
) -> Option<i64> {
    let gold = |x, y| {
        reference_pixel(img, geometry, 1420 + x, 148 + y, layout::Anchor::Center).is_some_and(
            |pixel| {
                let [r, g, b] = pixel.0;
                r > 180 && g > 110 && b < 100
            },
        )
    };
    let start = (0u32..65).find(|&x| (0u32..59).filter(|&y| gold(x, y)).count() >= 3)?;
    if (start..start + 60)
        .filter(|&x| (0u32..59).any(|y| gold(x, y)))
        .count()
        < 42
    {
        return None;
    }
    let left = start + 70;
    let mask = image::GrayImage::from_fn((185 - left + 12) * 3, 71 * 3, |x, y| {
        let ink = x >= 18
            && x < 18 + (185 - left) * 3
            && (18..195).contains(&y)
            && gold(left + x / 3 - 6, y / 3 - 6);
        image::Luma([if ink { 0 } else { 255 }])
    });
    ocr.read(&mask)
        .ok()?
        .trim()
        .parse()
        .ok()
        .filter(|n| (1..=20).contains(n))
}

fn banner_placement(text: &str) -> Option<i64> {
    let compact = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            _ => c,
        })
        .collect::<String>();
    let start = compact.find("排名第")? + "排名第".len();
    let digits = compact[start..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>();
    digits
        .parse::<i64>()
        .ok()
        .filter(|place| (1..=60).contains(place))
}

#[test]
fn full_frame_placement_banner_is_used_without_the_legacy_pixel_gate() {
    assert_eq!(banner_placement("排名第10"), Some(10));
    assert_eq!(banner_placement("排 名 第 １ ２"), Some(12));
    assert_eq!(banner_placement("排名第0"), None);
    assert_eq!(banner_placement("小队排名"), None);
}

fn elimination_place(
    img: &RgbImage,
    geometry: FrameGeometry,
    ocr: &dyn summary_ocr::OcrBackend,
) -> Option<i64> {
    let white = |x: u32, y: u32| {
        reference_pixel(img, geometry, x, y, layout::Anchor::Center)
            .is_some_and(|pixel| pixel.0.iter().all(|value| *value > 180))
    };
    for x in [770, 862, 958] {
        let count = (455..534)
            .step_by(3)
            .flat_map(|y| (x..x + 85).step_by(3).map(move |x| (x, y)))
            .filter(|&(x, y)| white(x, y))
            .count();
        if !(155..350).contains(&count) {
            return None;
        }
    }
    let mask = image::GrayImage::from_fn(114, 90, |x, y| {
        image::Luma([if white(1056 + x, 450 + y) { 0 } else { 255 }])
    });
    ocr.read(&mask)
        .ok()?
        .trim()
        .parse()
        .ok()
        .filter(|n| (1..=20).contains(n))
}

#[test]
fn unconfirmed_map_does_not_publish_candidate_points() {
    let mut s = Snapshot::default();
    let pack = Pack::default();
    let fix = minimap::Fix {
        x: 200.,
        y: 450.,
        confidence: 0.8,
    };
    s.record_fix(0, fix, &pack, 95, false);
    let review = s.review(0, 1000, Path::new("test"));
    assert_eq!(review.game.map_name, "未知地图");
    assert!(review.track_points.is_empty());
}

#[test]
fn first_hud_totals_are_lower_bounds_without_timestamps() {
    let mut hud = HudCounterTracker::default();
    let mut s = Snapshot::default();
    for t in [0, 1000] {
        s.deltas.extend(hud.update(t, Some([2, 1, 0, 325]), false));
    }
    s.elims = hud.elims();
    s.live_assists = hud.assists();
    assert_eq!((s.counts().kills, s.counts().assists), (2, 1));
    let review = s.review(0, 2000, Path::new("test"));
    assert!(review.combat_events.is_empty());
    let stats = review.stats.unwrap();
    assert_eq!((stats.kills, stats.assists), (Some(2), Some(1)));
}

#[test]
fn card_evidence_is_independent_per_field() {
    let mut s = Snapshot {
        elims: Some(11),
        live_assists: Some(9),
        live_damage: Some(3353),
        ..Default::default()
    };
    let full = SummaryStats {
        kills: Some(11),
        damage: Some(3418),
        ..Default::default()
    };
    let local = SummaryStats {
        kills: Some(1),
        assists: Some(9),
        knocks: Some(14),
        ..Default::default()
    };
    s.merge_card(full, local.clone(), SummaryStats::default());
    for _ in 0..5 {
        s.merge_card(
            SummaryStats::default(),
            local.clone(),
            SummaryStats::default(),
        );
    }
    assert_eq!(
        (
            s.summary.kills,
            s.summary.assists,
            s.summary.knocks,
            s.summary.damage
        ),
        (Some(11), Some(9), Some(14), Some(3418))
    );
    for (live, wrong) in [(5, 9), (0, 7)] {
        let mut v = FieldVotes::default();
        assert_eq!(v.choose([None, Some(wrong), None], Some(live), false), None);
        assert_eq!(
            v.choose([Some(live), Some(wrong), None], Some(live), false),
            Some(live)
        );
    }
}

#[test]
fn lock_requires_continuity_but_survives_zoom_changes() {
    let mut s = Snapshot::default();
    let pack = Pack::default();
    let fix = minimap::Fix {
        x: 200.,
        y: 450.,
        confidence: 0.8,
    };
    for (i, x) in [30., 200., 200.].into_iter().enumerate() {
        s.record_fix(i as i64 * 2000, minimap::Fix { x, ..fix }, &pack, 95, false);
    }
    assert!(s.map.is_none());
    s.record_fix(6000, fix, &pack, 95, false);
    s.record_fix(8000, fix, &pack, 95, false);
    s.record_fix(10000, fix, &pack, 133, false);
    let review = s.review(0, 11000, Path::new("test"));
    assert_eq!(review.track_points.len(), 5);
    assert_eq!(review.track_points[0].map_x, review.track_points[4].map_x);
}

#[test]
fn embedded_e_district_locks_across_one_obscured_sample() {
    let (pack, map) = apex_pipeline::embedded_maps()
        .find(|(p, _)| p.season.ends_with("/e_district"))
        .unwrap();
    let mut tracker = MapTracker::new(pack, map.clone());
    let tile = imageops::crop_imm(&map, 200, 200, tracker.side, tracker.side).to_image();
    let image = imageops::resize(&tile, 224, 198, Triangle);
    let mut frame = GrayImage::new(1920, 1080);
    imageops::replace(&mut frame, &image, 58, 60);
    let geo = FrameGeometry::new(1920, 1080, AspectMode::Auto);
    let (fix, side) = tracker.locate(&frame, geo, false, 0).unwrap();
    assert!(fix.confidence >= 0.38);
    let mut snap = Snapshot::default();
    snap.record_fix(0, fix, &tracker.pack, side, false);
    snap.missed_fix(2000);
    snap.record_fix(4000, fix, &tracker.pack, side, false);
    assert!(snap.map.is_none());
    snap.record_fix(6000, fix, &tracker.pack, side, false);
    assert!(snap.map.is_none());
    snap.record_fix(8000, fix, &tracker.pack, side, false);
    assert_eq!(snap.counts().map.as_deref(), Some("电涌区"));
    assert_eq!(
        snap.review(0, 10000, Path::new("test")).track_points.len(),
        4
    );
}

#[test]
fn ranked_panel_marks_spatial_and_enlarged_digit_conflicts_for_review() {
    struct Panel;
    impl summary_ocr::OcrBackend for Panel {
        fn read(&self, img: &GrayImage) -> std::io::Result<String> {
            Ok(match img.dimensions() {
                (108, 34) => "+207",
                (100, 23) => "683 RP",
                _ => "白金 III 赢得的排位点数 +209 RP 总RP685",
            }
            .into())
        }
    }
    let mut observer = RankedObserver::default();
    let frame = RgbImage::new(1920, 1080);
    assert!(
        observer
            .observe_for_match(
                0,
                &frame,
                FrameGeometry::new(1920, 1080, AspectMode::Native),
                &Panel,
                false,
                None,
                None,
                None,
            )
            .is_none()
    );
    assert!(observer.observe(0, &frame, &Panel).is_none());
    let stats = observer.observe(500, &frame, &Panel).unwrap();
    assert_eq!(
        (
            stats.rank_tier.as_deref(),
            stats.rank_points,
            stats.rp_delta
        ),
        (Some("白金 III"), None, None)
    );
    assert!(stats.field_conflicts.iter().any(|conflict| {
        conflict.field == "rp_delta" && conflict.code == "rp_delta_source_mismatch"
    }));
}

#[test]
fn ranked_top_delta_requires_repeated_values_and_preserves_gold_iv_text() {
    struct Page;
    impl summary_ocr::OcrBackend for Page {
        fn read(&self, img: &GrayImage) -> std::io::Result<String> {
            Ok(if img.height() == 34 { "+12" } else { "549 RP" }.into())
        }
        fn recognize_layout(
            &self,
            _: &RgbImage,
            _: apex_vision::ppocr::OcrLayout,
        ) -> std::io::Result<Vec<summary_ocr::OcrBox>> {
            let bx = |x, y, text: &str| summary_ocr::OcrBox {
                text: text.into(),
                x,
                y,
                w: 0.12,
                h: 0.02,
            };
            Ok(vec![
                bx(0.35, 0.15, "排位点数"),
                bx(0.44, 0.20, "+12"),
                bx(0.44, 0.277, "549 RP"),
                bx(0.55, 0.37, "201 RP > 黄金 III"),
            ])
        }
    }
    let mut observer = RankedObserver::default();
    let frame = RgbImage::new(1920, 1080);
    assert!(observer.observe(0, &frame, &Page).is_none());
    let first = observer.observe(450, &frame, &Page).unwrap();
    assert_eq!(first.rp_delta, None);
    assert_eq!(first.rank_tier.as_deref(), Some("黄金 IV"));
    assert_eq!(first.rank_points, Some(5799));
    let mut single = RankedObserver::default();
    single.observe(0, &frame, &Page);
    assert_eq!(single.observe(450, &frame, &Page).unwrap().rp_delta, None);
    let eof = single.flush_candidates(&Page, None, None, None).unwrap();
    assert_eq!(eof.rp_delta, None);
    assert!(!eof.field_conflicts.is_empty());
    assert!(single.top_delta_frames.is_empty());
    assert_eq!(eof.top_rp_delta, Some(12));
    let mut snapshot = Snapshot::default();
    snapshot.merge_card(eof, Default::default(), Default::default());
    let review = snapshot.review(0, 1000, Path::new("single.mp4"));
    let mut db = Store::open(":memory:").unwrap();
    db.save(&review).unwrap();
    let saved = db.review(&review.game.id).unwrap().unwrap();
    assert!(saved.game.needs_review);
    assert_eq!(saved.game.rp_source, "ranked_top_unverified");
    assert_eq!(saved.stats.unwrap().rp_delta, None);
    let second = observer.observe(900, &frame, &Page).unwrap();
    assert_eq!(second.rp_delta, Some(12));
    assert!(!second.rp_verified);
}

#[test]
fn ranked_spatial_and_roi_delta_conflict_is_not_published() {
    struct Page;
    impl summary_ocr::OcrBackend for Page {
        fn read(&self, img: &GrayImage) -> std::io::Result<String> {
            Ok(if img.height() == 34 { "+22" } else { "549 RP" }.into())
        }
        fn recognize_layout(
            &self,
            _: &RgbImage,
            _: apex_vision::ppocr::OcrLayout,
        ) -> std::io::Result<Vec<summary_ocr::OcrBox>> {
            Ok(vec![
                summary_ocr::OcrBox {
                    text: "排位点数".into(),
                    x: 0.35,
                    y: 0.15,
                    w: 0.12,
                    h: 0.02,
                },
                summary_ocr::OcrBox {
                    text: "+12".into(),
                    x: 0.44,
                    y: 0.20,
                    w: 0.12,
                    h: 0.02,
                },
                summary_ocr::OcrBox {
                    text: "549 RP".into(),
                    x: 0.44,
                    y: 0.277,
                    w: 0.12,
                    h: 0.02,
                },
            ])
        }
    }
    let mut observer = RankedObserver::default();
    let frame = RgbImage::new(1920, 1080);
    assert!(observer.observe(0, &frame, &Page).is_none());
    let stats = observer.observe(450, &frame, &Page).unwrap();
    assert_eq!(stats.rp_delta, None);
    assert!(stats.field_conflicts.iter().any(|conflict| {
        conflict.field == "rp_delta" && conflict.code == "rp_delta_source_mismatch"
    }));
}

#[cfg(test)]
pub(crate) fn ranked_observer_test_boxes() -> Vec<summary_ocr::OcrBox> {
    let bx = |x, y, text: &str| summary_ocr::OcrBox {
        text: text.into(),
        x,
        y,
        w: 0.08,
        h: 0.02,
    };
    vec![
        bx(0.35, 0.15, "排位点数"),
        bx(0.44, 0.20, "-55"),
        bx(0.44, 0.23, "失去的排位点数"),
        bx(0.44, 0.277, "310 RP"),
        bx(0.55, 0.277, "1000 RP"),
        bx(0.55, 0.37, "690 RP > 钻石 III"),
        bx(0.03, 0.59, "战斗 RP 总计"),
        bx(0.28, 0.59, "0 RP"),
        bx(0.36, 0.59, "奖励 RP 总计"),
        bx(0.61, 0.59, "0 RP"),
        bx(0.70, 0.59, "定级 RP 总计"),
        bx(0.93, 0.59, "-55 RP"),
        bx(0.70, 0.64, "定级"),
        bx(0.93, 0.64, "10 RP"),
        bx(0.70, 0.69, "参赛花费"),
        bx(0.93, 0.69, "-65 RP"),
    ]
}

#[test]
fn ranked_observer_waits_for_pixel_stability_then_verifies_one_frame() {
    struct Page {
        reads: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }
    impl summary_ocr::OcrBackend for Page {
        fn read(&self, img: &GrayImage) -> std::io::Result<String> {
            Ok(if img.height() == 34 { "-55" } else { "310 RP" }.into())
        }
        fn recognize_layout(
            &self,
            _: &RgbImage,
            _: apex_vision::ppocr::OcrLayout,
        ) -> std::io::Result<Vec<summary_ocr::OcrBox>> {
            self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(ranked_observer_test_boxes())
        }
    }
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let ocr = Page {
        reads: reads.clone(),
    };
    let mut observer = RankedObserver::default();
    let frame = RgbImage::new(1920, 1080);
    assert!(observer.observe(0, &frame, &ocr).is_none());
    assert!(
        observer
            .observe(
                100,
                &RgbImage::from_pixel(1920, 1080, image::Rgb([20; 3])),
                &ocr
            )
            .is_none()
    );
    let settled = RgbImage::from_pixel(1920, 1080, image::Rgb([20; 3]));
    assert!(observer.observe(200, &settled, &ocr).is_none());
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 0);
    let stats = observer.observe(450, &settled, &ocr).unwrap();
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert!(stats.rp_verified);
    assert!(
        !stats
            .field_conflicts
            .iter()
            .any(|conflict| conflict.code == "progress_balance_mismatch")
    );
    assert_eq!(stats.rp_delta, Some(-55));
    assert_eq!(stats.rank_tier.as_deref(), Some("钻石 IV"));
    assert_eq!(stats.placement_score_rp, Some(10));
    assert_eq!(stats.entry_cost_rp, Some(-65));
    for phase in [0, 27] {
        let engine = LiveMatchAnalyzer::spawn(
            10000,
            Page {
                reads: reads.clone(),
            },
            Vec::new,
        );
        let g = FrameGeometry::new(1920, 1080, AspectMode::Auto);
        let mut next = 0;
        for tick in 0..=4 {
            let t = 1000 + phase + tick * 50;
            if !settlement_probe_due(t, &mut next, false, tick == 0) {
                continue;
            }
            let flash = (1050..1200).contains(&t);
            let strip = if flash { [70, 100, 20, 255] } else { [0; 4] };
            let frame = settled.clone();
            assert!(engine.probe(
                t,
                g,
                move || Ok(strip.repeat(1920)),
                Box::new(move || {
                    assert!(flash);
                    Ok(frame)
                })
            ));
            thread::sleep(std::time::Duration::from_millis(50));
        }
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("review.sqlite");
        engine.finish(Path::new("flash.mp4"), &db, 11300).unwrap();
        let saved = Store::open(&db)
            .unwrap()
            .review("apex-10000")
            .unwrap()
            .unwrap();
        assert_eq!(saved.game.mode, "ranked");
        let stats = saved.stats.unwrap();
        assert_eq!(
            (stats.rp_delta, stats.rank_points),
            (Some(-55), Some(12060))
        );
    }
    let engine = LiveMatchAnalyzer::spawn(10000, ocr, Vec::new);
    {
        let mut snap = engine.state.lock().unwrap();
        snap.declared_map = map_name::parse_map_name("奥林匹斯");
        snap.summary.placement = Some(15);
        snap.summary.damage = Some(300);
        snap.player_name = Some("Bravo".into());
    }
    for t in (0..=500).step_by(50) {
        let img = settled.clone();
        engine
            .flash_tx
            .as_ref()
            .unwrap()
            .send((t, Box::new(move || Ok(img))))
            .unwrap();
    }
    let saved = engine
        .drain(10000, 70000, Path::new("verified.mp4"))
        .unwrap();
    assert!(saved.summary.rp_verified);
    assert_eq!(
        (saved.summary.rp_delta, saved.summary.rank_points),
        (Some(-55), Some(12060))
    );
    assert!(
        saved
            .summary
            .field_conflicts
            .iter()
            .all(|c| c.code != "early_exit_fallback")
    );
    assert_eq!(saved.review.game.rp_source, "verified_ranked_page");
    assert!(
        !saved.review.game.needs_review,
        "{:?}",
        saved.review.game.review_note
    );
}

#[test]
fn ranked_observer_early_exit_reads_the_last_cached_frame_without_verifying() {
    struct Page {
        reads: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        last_pixel: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }
    impl summary_ocr::OcrBackend for Page {
        fn read(&self, img: &GrayImage) -> std::io::Result<String> {
            Ok(if img.height() == 34 { "-55" } else { "310 RP" }.into())
        }
        fn recognize_layout(
            &self,
            img: &RgbImage,
            _: apex_vision::ppocr::OcrLayout,
        ) -> std::io::Result<Vec<summary_ocr::OcrBox>> {
            self.reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.last_pixel.store(
                img.get_pixel(0, 0)[0] as usize,
                std::sync::atomic::Ordering::SeqCst,
            );
            Ok(ranked_observer_test_boxes())
        }
    }
    let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let last_pixel = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let ocr = Page {
        reads: reads.clone(),
        last_pixel: last_pixel.clone(),
    };
    let mut observer = RankedObserver::default();
    assert!(
        observer
            .observe(0, &RgbImage::new(1920, 1080), &ocr)
            .is_none()
    );
    assert!(
        observer
            .observe(
                100,
                &RgbImage::from_pixel(1920, 1080, image::Rgb([1; 3])),
                &ocr,
            )
            .is_none()
    );
    assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 0);
    let stats = observer
        .observe_for_match(
            200,
            &RgbImage::new(1920, 1080),
            FrameGeometry::new(1920, 1080, AspectMode::Native),
            &ocr,
            false,
            None,
            None,
            None,
        )
        .unwrap();
    assert_eq!(last_pixel.load(std::sync::atomic::Ordering::SeqCst), 1);
    assert_eq!(stats.breakdown_total_rp, Some(-55));
    assert_eq!(stats.next_tier.as_deref(), Some("钻石 III"));
    assert!(!stats.rp_verified);
    assert!(
        stats
            .field_conflicts
            .iter()
            .any(|conflict| conflict.code == "early_exit_fallback")
    );
}

#[test]
fn ranked_observer_fast_tabs_consume_recent_pair_once() {
    struct Page;
    impl summary_ocr::OcrBackend for Page {
        fn read(&self, _: &GrayImage) -> std::io::Result<String> {
            Ok(String::new())
        }
        fn recognize_layout(
            &self,
            img: &RgbImage,
            _: apex_vision::ppocr::OcrLayout,
        ) -> std::io::Result<Vec<summary_ocr::OcrBox>> {
            let mut boxes = ranked_observer_test_boxes();
            match img.get_pixel(0, 0)[0] {
                40 => boxes[1].text = "-5".into(),
                80 => {}
                _ => boxes.clear(),
            }
            Ok(boxes)
        }
    }
    // Idle keeps post_match true across tabs. Only sender closure sets it false.
    for (first, summary_count) in [(0, 3), (0, 1), (40, 3)] {
        let mut observer = RankedObserver::default();
        let mut results = Vec::new();
        let geometry = FrameGeometry::new(1920, 1080, AspectMode::Native);
        let frames = [first, 80, 80]
            .into_iter()
            .chain(std::iter::repeat_n(200, summary_count));
        for (i, pixel) in frames.enumerate() {
            let frame = RgbImage::from_pixel(1920, 1080, image::Rgb([pixel; 3]));
            if let Some(stats) = observer.observe_for_match(
                i as i64 * 250,
                &frame,
                geometry,
                &Page,
                true,
                None,
                None,
                None,
            ) {
                results.push((i, stats));
            }
        }
        let close = 3 + summary_count;
        if let Some(stats) = observer.observe_for_match(
            close as i64 * 250,
            &RgbImage::new(1, 1),
            geometry,
            &Page,
            false,
            None,
            None,
            None,
        ) {
            results.push((close, stats));
        }
        assert_eq!(
            results.len(),
            1,
            "first={first}, summary_count={summary_count}"
        );
        let (index, stats) = results.pop().unwrap();
        assert_eq!(index, if summary_count == 3 { 5 } else { close });
        assert_eq!(stats.rp_delta, Some(-55));
        assert!(!stats.rp_verified);
        assert!(
            stats
                .field_conflicts
                .iter()
                .any(|c| c.field == "rp_delta" && c.code == "early_exit_fallback")
        );
    }
}

#[test]
fn four_cell_verified_observation_is_protected_from_lobby_overwrite() -> anyhow::Result<()> {
    struct Page;
    impl summary_ocr::OcrBackend for Page {
        fn read(&self, img: &GrayImage) -> std::io::Result<String> {
            Ok(if img.height() == 34 { "-55" } else { "310 RP" }.into())
        }

        fn recognize_layout(
            &self,
            _: &RgbImage,
            _: apex_vision::ppocr::OcrLayout,
        ) -> std::io::Result<Vec<summary_ocr::OcrBox>> {
            Ok(ranked_observer_test_boxes())
        }
    }
    let mut observer = RankedObserver::default();
    let frame = RgbImage::new(1920, 1080);
    assert!(observer.observe(0, &frame, &Page).is_none());
    let stats = observer.observe(450, &frame, &Page).unwrap();
    assert!(stats.rp_verified);
    assert_eq!(stats.rp_delta, Some(-55));
    let mut snapshot = Snapshot::default();
    snapshot.summary = stats;
    let review = snapshot.review(0, 1000, Path::new("verified.mp4"));
    assert_eq!(review.game.rp_source, "verified_ranked_page");

    let mut store = Store::open(":memory:")?;
    store.save(&review)?;
    assert!(store.apply_lobby_differential(&review.game.id, "钻石 IV", 12060, 20)?);
    let saved = store.review(&review.game.id)?.unwrap();
    assert_eq!(saved.game.rp_source, "verified_ranked_page");
    assert_eq!(saved.stats.unwrap().rp_delta, Some(-55));

    let mut unverified = Snapshot::default();
    unverified.summary.rp_delta = Some(-55);
    unverified.summary.rp_verified = false;
    assert_eq!(
        unverified
            .review(0, 1000, Path::new("unverified.mp4"))
            .game
            .rp_source,
        "ranked_top_unverified"
    );
    Ok(())
}

#[test]
fn ranked_observer_geometry_matrix_verifies_stable_frames() {
    struct Page {
        boxes: Vec<summary_ocr::OcrBox>,
    }
    impl summary_ocr::OcrBackend for Page {
        fn read(&self, img: &GrayImage) -> std::io::Result<String> {
            Ok(if img.height() == 34 { "-55" } else { "310 RP" }.into())
        }
        fn recognize_layout(
            &self,
            _: &RgbImage,
            _: apex_vision::ppocr::OcrLayout,
        ) -> std::io::Result<Vec<summary_ocr::OcrBox>> {
            Ok(self.boxes.clone())
        }
    }
    for (width, height, mode, bars) in [
        (
            1920,
            1200,
            AspectMode::Native,
            apex_vision::geometry::BlackBars::default(),
        ),
        (
            1728,
            1080,
            AspectMode::Native,
            apex_vision::geometry::BlackBars::default(),
        ),
        (
            1440,
            1080,
            AspectMode::Native,
            apex_vision::geometry::BlackBars::default(),
        ),
        (
            1920,
            1080,
            AspectMode::Stretch4x3,
            apex_vision::geometry::BlackBars::default(),
        ),
        (
            2560,
            1440,
            AspectMode::Stretch16x10,
            apex_vision::geometry::BlackBars::default(),
        ),
        (
            2560,
            1440,
            AspectMode::Native,
            apex_vision::geometry::BlackBars {
                left: 320,
                ..Default::default()
            },
        ),
    ] {
        let geometry = FrameGeometry::new(width, height, mode).with_black_bars(bars);
        let mut boxes = ranked_observer_test_boxes();
        if bars.left > 0 {
            boxes[1].x = 0.4385;
        }
        let page = Page { boxes };
        let frame = RgbImage::new(width, height);
        let mut observer = RankedObserver::default();
        assert!(
            observer
                .observe_for_match(0, &frame, geometry, &page, true, None, None, None)
                .is_none()
        );
        let stats = observer
            .observe_for_match(450, &frame, geometry, &page, true, None, None, None)
            .unwrap();
        assert!(stats.rp_verified, "{mode:?} {width}x{height}: {stats:?}");
        assert!(
            !stats
                .field_conflicts
                .iter()
                .any(|conflict| conflict.code == "progress_balance_mismatch")
        );
    }
}

#[test]
fn ranked_rois_accept_native_ultrawide_and_stretched_resolutions() {
    struct Panel;
    impl summary_ocr::OcrBackend for Panel {
        fn read(&self, img: &GrayImage) -> std::io::Result<String> {
            assert!(img.width() > 0 && img.height() > 0);
            Ok(if img.width() < img.height() * 4 {
                "+207".into()
            } else {
                "683 RP".into()
            })
        }
    }
    for (width, height, mode) in [
        (1280, 720, AspectMode::Native),
        (1728, 1080, AspectMode::Native),
        (2520, 1080, AspectMode::Native21x9),
        (2560, 1440, AspectMode::Native),
        (3840, 2160, AspectMode::Native),
        (1440, 1080, AspectMode::Stretch4x3),
        (1920, 1080, AspectMode::Stretch4x3),
        (2560, 1440, AspectMode::Stretch16x10),
    ] {
        let image = RgbImage::new(width, height);
        let geometry = FrameGeometry::new(width, height, mode);
        assert_eq!(
            rp_delta(&image, geometry, &Panel),
            Some(207),
            "{width}x{height} {mode:?}"
        );
        assert_eq!(
            current_points(&image, geometry, &Panel),
            Some(683),
            "{width}x{height} {mode:?}"
        );
    }
}

#[test]
#[ignore = "requires APEX_LEGEND_RANK_JPEG"]
fn first_real_legend_select_frame_replaces_stale_rank() {
    let img = image::open(std::env::var("APEX_LEGEND_RANK_JPEG").unwrap())
        .unwrap()
        .to_rgb8();
    let geometry = FrameGeometry::new(img.width(), img.height(), AspectMode::Auto);
    let data = Shared::default();
    data.lock().unwrap().pre_rank = Some("钻石 III".into());
    let mut identity = PlayerIdentity::default();
    let mut hint = Some("MisakaMikoto6606".into());
    assert!(identity.observe(0, &img, geometry, &summary_ocr::Templates, &mut hint, &data,));
    assert_eq!(
        data.lock().unwrap().counts().rank_tier.as_deref(),
        Some("钻石 IV")
    );
}

#[test]
fn confirmed_legend_and_rank_reach_desktop_query() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let db = tmp.path().join("review.sqlite");
    for (id, post) in [(1000, None), (2000, Some("钻石 III"))] {
        let engine = LiveMatchAnalyzer::spawn(id, summary_ocr::Templates, Vec::new);
        let mut votes = legend::Consensus::default();
        {
            let mut state = engine.state.lock().unwrap();
            state.pre_rank = Some("钻石 IV".into());
            state.legend = votes.observe(0, Some("动力小子"));
            assert!(!state.counts().summary);
            assert!(state.legend.is_none());
            state.legend = votes.observe(1000, Some("动力小子"));
            state.merge_card(
                SummaryStats {
                    rank_tier: post.map(str::to_string),
                    legend: Some("other".into()),
                    ..Default::default()
                },
                Default::default(),
                Default::default(),
            );
        }
        let result = engine.finish(Path::new("match.mp4"), &db, id + 10000)?;
        assert_eq!(
            result.game.rp_source,
            if post.is_some() {
                "ranked_top_unverified"
            } else {
                "legend_select_badge"
            }
        );
        assert_eq!(
            result.stats.unwrap().rank_tier.as_deref(),
            post.or(Some("钻石 IV"))
        );
    }
    let rows = Store::open(db)?.list(apex_store::Filter {
        legend: Some("动力小子"),
        ..Default::default()
    })?;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.legend == "动力小子"));
    Ok(())
}

#[test]
#[ignore = "requires APEX_RP_INSPECT"]
fn real_nas_ranked_and_summary_frames() {
    use summary_ocr::OcrBackend as _;
    let dir = std::path::PathBuf::from(std::env::var("APEX_RP_INSPECT").unwrap());
    let ocr = summary_ocr::default_ocr_backend();
    for (file, delta, tier, points) in [
        ("23225914-1021.png", 207, "白金 III", None),
        ("24224926-1229.5.png", 419, "黄金 III", None),
        ("20143423-1122.png", 196, "白金 I", None),
    ] {
        let img = image::open(dir.join(file)).unwrap().to_rgb8();
        let boxes = ocr.recognize_boxes(&img).unwrap();
        assert!(summary_ocr::ranked_progress(&boxes), "{file}: {boxes:?}");
        let mut stats = summary_ocr::parse_spatial_summary(&boxes, None);
        let geometry =
            FrameGeometry::from_frame(img.as_raw(), img.width(), img.height(), AspectMode::Auto);
        enrich_ranked(&mut stats, &img, geometry, &ocr);
        stats.rp_delta = rp_delta(&img, geometry, &ocr).or(stats.rp_delta);
        assert_eq!(stats.rp_delta, Some(delta), "{file}");
        assert_eq!(stats.rank_tier.as_deref(), Some(tier), "{file}");
        assert_eq!(stats.rank_points, points, "{file}");
    }

    for (file, wrong) in [("20125519-1056.png", 152), ("20125519-1057.png", 506)] {
        let img = image::open(dir.join(file)).unwrap().to_rgb8();
        assert_ne!(
            rp_delta(
                &img,
                FrameGeometry::from_frame(
                    img.as_raw(),
                    img.width(),
                    img.height(),
                    AspectMode::Auto
                ),
                &ocr,
            ),
            Some(wrong),
            "{file}"
        );
    }
    let img = image::open(dir.join("20125519-1057.2.png"))
        .unwrap()
        .to_rgb8();
    let mut observer = RankedObserver::default();
    assert!(observer.observe(0, &img, &ocr).is_none());

    for file in ["20114734-478.png", "20125519-1057.3.png"] {
        let img = image::open(dir.join(file)).unwrap().to_rgb8();
        let boxes = ocr.recognize_boxes(&img).unwrap();
        assert_eq!(
            summary_ocr::summary_player_name(&boxes, "MisakaMikoto008").as_deref(),
            Some("MisakaMikoto008"),
            "{file}: {boxes:?}"
        );
        assert_eq!(
            summary_ocr::summary_player_name(&boxes, "MisakaMikoto6606"),
            None
        );
        let stats = summary_ocr::parse_spatial_summary(&boxes, Some("MisakaMikoto008"));
        assert_eq!((stats.rp_delta, stats.rank_points), (None, None), "{file}");
    }
}

#[test]
fn missing_fields_and_live_mismatch_flag_review_with_a_jpeg_snapshot() -> Result<()> {
    let mut state = Snapshot::default();
    state.summary.placement = Some(4);
    state.summary.damage = Some(500);
    state.live_damage = Some(900);
    let mut review = state.review(1000, 2000, Path::new("match.mp4"));
    assert!(review.game.needs_review);
    let note = review.game.review_note.as_deref().unwrap();
    assert!(note.contains("未识别到地图"));
    assert!(note.contains("结算伤害与实时数据不一致"));

    let dir = tempfile::tempdir()?;
    let db = dir.path().join("review.sqlite");
    let frame = RgbImage::new(1920, 1080);
    save_finalized_review(&mut review, Some(&frame), &db)?;
    let path = review.game.review_snapshot_path.as_ref().unwrap();
    assert_eq!(image::image_dimensions(path)?, (1280, 720));
    let saved = Store::open(&db)?.review(&review.game.id)?.unwrap();
    assert!(saved.game.needs_review);
    assert_eq!(
        saved.game.review_snapshot_path,
        review.game.review_snapshot_path
    );
    Ok(())
}

#[test]
fn only_short_empty_auto_recordings_are_discarded() {
    let empty = Snapshot::default().review(10_000, 22_000, Path::new("empty.mp4"));
    assert!(should_discard_short_empty_recording(
        true, 12_000, &empty, false
    ));
    assert!(!should_discard_short_empty_recording(
        false, 12_000, &empty, false
    ));
    assert!(!should_discard_short_empty_recording(
        true, 45_000, &empty, false
    ));
    assert!(!should_discard_short_empty_recording(
        true, 12_000, &empty, true
    ));

    let evidence: Vec<fn(&mut Review)> = vec![
        |review| review.game.map_name = "风暴点".into(),
        |review| review.game.legend = "动力小子".into(),
        |review| review.stats.as_mut().unwrap().placement = Some(20),
        |review| review.stats.as_mut().unwrap().damage = Some(0),
        |review| review.stats.as_mut().unwrap().kills = Some(1),
        |review| review.stats.as_mut().unwrap().rp_delta = Some(0),
        |review| review.combat_events.push(CombatEvent::default()),
        |review| review.track_points.push(Default::default()),
        |review| review.ring_zones.push(Default::default()),
    ];
    for preserve in evidence {
        let mut review = empty.clone();
        preserve(&mut review);
        assert!(!should_discard_short_empty_recording(
            true, 12_000, &review, false
        ));
    }
}

#[test]
fn complete_settlement_does_not_need_review() {
    let mut state = Snapshot::default();
    state.player_name = Some("MisakaMikoto6606".into());
    state.map = Some(("风暴点".into(), "s2026-ranked/storm_point".into(), 80));
    state.summary.placement = Some(1);
    state.summary.damage = Some(900);
    state.live_damage = Some(900);
    state.summary.rank_tier = Some("Platinum I".into());
    state.summary.rank_points = Some(11450);
    state.summary.rp_delta = Some(128);
    let review = state.review(1000, 2000, Path::new("match.mp4"));
    assert!(!review.game.needs_review);
    assert_eq!(review.game.review_note, None);
}

#[test]
fn session_geometry_preserves_manual_and_matches_resolution() {
    let shared = SessionGeometry::default();
    shared.confirm(1920, 1080, 4. / 3.);
    assert_eq!(
        shared
            .clone()
            .get(1920, 1080, AspectMode::Auto)
            .horizontal_stretch_factor,
        4. / 3.
    );
    assert_eq!(
        shared
            .get(1280, 720, AspectMode::Auto)
            .horizontal_stretch_factor,
        1.
    );
    for mode in [AspectMode::Stretch16x10, AspectMode::Native] {
        assert_eq!(
            shared.get(1920, 1080, mode),
            FrameGeometry::new(1920, 1080, mode)
        );
    }
}

#[test]
fn actual_worker_resumes_after_respawn_on_native_aspects() -> Result<()> {
    for width in [1152, 1680] {
        let mut hud = RgbImage::new(width / 2, 360);
        for (bytes, x, y) in [
            (
                include_bytes!("../../../templates/apex/scene/ranked_minimap.png").as_slice(),
                12,
                12,
            ),
            (
                include_bytes!("../../../templates/apex/scene/ranked_health.png").as_slice(),
                36,
                316,
            ),
        ] {
            imageops::replace(&mut hud, &image::load_from_memory(bytes)?.to_rgb8(), x, y);
        }
        let hud = imageops::resize(&hud, width, 720, imageops::Nearest);
        let mut dead = RgbImage::new(width, 720);
        for y in 220..265 {
            for x in width / 2 - 400..width / 2 + 400 {
                dead.put_pixel(
                    x,
                    y,
                    image::Rgb(if x.abs_diff(width / 2) < 70 {
                        [255; 3]
                    } else {
                        [0, 220, 0]
                    }),
                );
            }
        }
        let engine = LiveMatchAnalyzer::spawn_empty(0);
        for t in [
            25000, 26000, 26250, 27000, 28000, 29000, 30000, 31000, 31250,
        ] {
            engine.push(
                t,
                if matches!(t, 26000 | 26250 | 31000 | 31250) {
                    dead.clone()
                } else {
                    hud.clone()
                },
                false,
            )?;
        }
        let snap = engine.drain(0, 32000, Path::new("life.mp4"))?;
        assert_eq!(
            snap.review
                .combat_events
                .iter()
                .filter(|e| e.kind == "death")
                .count(),
            2,
            "{width}"
        );
    }
    Ok(())
}

#[test]
fn snapshot_failure_does_not_lose_review() -> Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("snapshots"), "blocked")?;
    let db = dir.path().join("test.db");
    let mut review = Snapshot::default().review(0, 3000, Path::new("test.mp4"));
    review.game.needs_review = true;
    save_finalized_review(&mut review, Some(&RgbImage::new(16, 16)), &db)?;
    assert!(
        Store::open(&db)?
            .review(&review.game.id)?
            .unwrap()
            .game
            .review_snapshot_path
            .is_none()
    );
    Ok(())
}

#[test]
fn spectator_ticks_cannot_increment_personal_tail() {
    use apex_vision::death::LifeState;
    let data = Shared::default();
    let mut counters = HudCounterTracker::default();
    data.lock()
        .unwrap()
        .update_life(1000, LifeState::Eliminated, true, Some(1000));
    data.lock()
        .unwrap()
        .update_life(6000, LifeState::Alive, false, None);
    let sample = |t, k| (t, Some([k, 0, 0, 100]));
    recover_personal_samples(
        &mut counters,
        &data,
        2000,
        vec![sample(900, 2), sample(1100, 3), sample(6000, 4)],
    );
    assert_eq!(counters.elims(), Some(2));
    recover_personal_samples(
        &mut counters,
        &data,
        6500,
        vec![sample(950, 4), sample(3500, 3), sample(6100, 2)],
    );
    assert_eq!(counters.elims(), Some(2));
}

#[test]
fn cropped_card_requests_local_layout_through_worker() -> Result<()> {
    use apex_vision::ppocr::OcrLayout;
    struct Card;
    impl summary_ocr::OcrBackend for Card {
        fn read(&self, _: &GrayImage) -> std::io::Result<String> {
            Ok(String::new())
        }
        fn recognize_layout(
            &self,
            img: &RgbImage,
            layout: OcrLayout,
        ) -> std::io::Result<Vec<summary_ocr::OcrBox>> {
            let (text, y) = if img.dimensions() == (640, 360) {
                assert_eq!(layout, OcrLayout::Screen);
                ("Time survived", 0.3)
            } else {
                assert_eq!(layout, OcrLayout::Card);
                ("13:08", 0.80)
            };
            Ok(vec![summary_ocr::OcrBox {
                text: text.into(),
                x: 0.03,
                y,
                w: 0.12,
                h: 0.03,
            }])
        }
    }
    let engine = LiveMatchAnalyzer::spawn(0, Card, Vec::new);
    engine.push(0, RgbImage::new(640, 360), true)?;
    let snap = engine.drain(0, 2000, Path::new("summary.mp4"))?;
    assert_eq!(snap.summary.survival_secs, Some(788));
    Ok(())
}

#[test]
fn unembedded_declared_map_never_falls_back_to_storm_point() {
    let mut state = Snapshot::default();
    let pack: Pack =
        serde_json::from_str(include_str!("../../../packs/s2026-ranked/storm_point.json")).unwrap();
    let fix = minimap::Fix {
        x: 100.,
        y: 100.,
        confidence: 0.99,
    };
    for t in (0..=6000).step_by(2000) {
        state.record_fix(t, fix, &pack, 80, false);
    }
    assert!(state.map.is_some() && !state.path.is_empty());
    state.declare_map(map_name::parse_map_name("Olympus").unwrap());
    assert!(state.map.is_none() && state.path.is_empty());
    for t in (8000..=14000).step_by(2000) {
        state.record_fix(t, fix, &pack, 80, false);
    }
    let review = state.review(0, 16000, Path::new("olympus.mp4"));
    assert_eq!(review.game.map_name, "奥林匹斯");
    assert_eq!(review.game.pack_id, None);
    assert!(review.track_points.is_empty());

    let mut maps = apex_pipeline::embedded_maps()
        .map(|(pack, img)| MapTracker::new(pack, img))
        .collect::<Vec<_>>();
    let shared = Shared::default();
    shared.lock().unwrap().declared_map = map_name::parse_map_name("奥林匹斯");
    scan_map(
        &mut maps,
        &shared,
        0,
        &RgbImage::new(1920, 1080),
        true,
        FrameGeometry::new(1920, 1080, AspectMode::Native),
    );
    let snapshot = shared.lock().unwrap();
    assert_eq!(snapshot.map_scans, 0);
    assert_eq!(snapshot.map, None);
    assert_eq!(snapshot.counts().map.as_deref(), Some("奥林匹斯"));
}

#[test]
fn embedded_declared_map_invalidates_an_earlier_wrong_template_lock() {
    let mut state = Snapshot::default();
    let storm: Pack =
        serde_json::from_str(include_str!("../../../packs/s2026-ranked/storm_point.json")).unwrap();
    let fix = minimap::Fix {
        x: 100.,
        y: 100.,
        confidence: 0.99,
    };
    for t in (0..=6000).step_by(2000) {
        state.record_fix(t, fix, &storm, 80, false);
    }
    assert_eq!(state.map.as_ref().unwrap().0, "风暴点");
    state.declare_map(map_name::parse_map_name("世界尽头").unwrap());
    assert!(state.map.is_none());
    assert!(state.path.is_empty());
    assert_eq!(state.counts().map.as_deref(), Some("世界尽头"));
    let review = state.review(0, 8000, Path::new("worlds-edge.mp4"));
    assert_eq!(review.game.map_name, "世界尽头");
    assert_eq!(
        review.game.pack_id.as_deref(),
        Some("s2026-ranked/worlds_edge")
    );
    assert!(review.track_points.is_empty());
}

#[test]
fn corrected_local_card_revokes_previous_identity() {
    let mut snap = Snapshot::default();
    let member = |name: &str, is_local| summary_ocr::SummarySquadMember {
        player_name: name.into(),
        is_local,
        ..Default::default()
    };
    snap.merge_squad(vec![member("Alpha", true)]);
    snap.merge_squad(vec![member("Bravo", true), member("Alpha", false)]);
    assert_eq!(
        snap.squad_members
            .iter()
            .filter(|m| m.is_local)
            .map(|m| m.player_name.as_str())
            .collect::<Vec<_>>(),
        ["Bravo"]
    );
}

#[test]
fn summary_columns_replace_duplicate_teammates_with_local_evidence() {
    let member = |name: &str, column, is_local| summary_ocr::SummarySquadMember {
        player_name: name.into(),
        column: Some(column),
        is_local,
        damage: Some(100),
        ..Default::default()
    };
    let mut snap = Snapshot::default();
    snap.merge_squad(vec![
        member("MisakaMikoto008", 0, false),
        member("星大派大星2", 1, false),
        member("SpIkEN9Zzz", 2, false),
    ]);
    snap.merge_squad(vec![member("星大派大星ovo", 1, false)]);
    snap.merge_squad(vec![member("MisakaMikoto008", 1, true)]);
    assert_eq!(snap.squad_members.len(), 3);
    assert_eq!(snap.squad_members.iter().filter(|m| m.is_local).count(), 1);
    assert!(
        !snap
            .squad_members
            .iter()
            .any(|m| m.player_name == "星大派大星2")
    );
}

#[test]
fn review_flags_account_mode_and_local_squad_structure() {
    assert!(repeated_account_name("FooFoo"));
    assert!(repeated_account_name("xgboostxgboostxgboost"));
    assert!(!repeated_account_name("MisakaMikoto6606"));
    let member = || summary_ocr::SummarySquadMember {
        player_name: "Teammate".into(),
        damage: Some(100),
        ..Default::default()
    };
    let snap = Snapshot {
        pre_rank: Some("黄金 IV".into()),
        summary: SummaryStats {
            placement: Some(10),
            damage: Some(100),
            ..Default::default()
        },
        declared_map: map_name::parse_map_name("世界尽头"),
        squad_members: vec![member(), member(), member()],
        ..Default::default()
    };
    let review = snap.review(0, 1000, Path::new("structure.mp4"));
    let note = review.game.review_note.unwrap();
    assert!(note.contains("本地账号为空"));
    assert!(note.contains("存在排位线索但模式未识别"));
    assert!(note.contains("三人小队缺少本地玩家"));
    let mut local = member();
    local.is_local = true;
    let snap = Snapshot {
        player_name: Some("FooFoo".into()),
        summary: SummaryStats {
            placement: Some(10),
            damage: Some(100),
            rank_tier: Some("黄金 IV".into()),
            next_tier: Some("黄金 III".into()),
            rank_points: Some(5799),
            ..Default::default()
        },
        declared_map: map_name::parse_map_name("世界尽头"),
        squad_members: vec![local, member(), member()],
        ..Default::default()
    };
    let review = snap.review(0, 1000, Path::new("structure.mp4"));
    assert!(
        review
            .game
            .review_note
            .unwrap()
            .contains("本地账号疑似重复串字")
    );
}

#[test]
fn late_geometry_cannot_overwrite_new_generation() {
    let cache = SessionGeometry::default();
    let old = cache.next_generation();
    let current = cache.next_generation();
    current.confirm(1920, 1080, 1.25);
    old.confirm(1920, 1080, 1.5);
    assert_eq!(
        cache
            .get(1920, 1080, AspectMode::Auto)
            .horizontal_stretch_factor,
        1.25
    );
}

#[test]
fn sealed_analyzer_exits_before_save_consumer_runs() {
    let mut engine = LiveMatchAnalyzer::spawn_empty(100);
    engine.seal();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while engine.workers.iter().any(|worker| !worker.is_finished()) {
        assert!(std::time::Instant::now() < deadline);
        thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(!engine.submit(0, Box::new(|| Ok(RgbImage::new(1, 1))), false));
}

#[test]
fn partial_squad_frames_preserve_physical_players() {
    let member = |name: &str, column, legend: &str, damage| summary_ocr::SummarySquadMember {
        player_name: name.into(),
        column: Some(column),
        is_local: column == 1,
        legend: Some(legend.into()),
        damage: Some(damage),
        ..Default::default()
    };
    for names in [
        ["Alpha", "Bravo", "Charlie"],
        ["Team001", "Team002", "Team003"],
    ] {
        let cards = vec![
            member(names[0], 0, "Wraith", 340),
            member(names[1], 1, "Horizon", 1800),
            member(names[2], 2, "Lifeline", 500),
        ];
        let mut snap = Snapshot::default();
        for missing in [3, 0, 1] {
            snap.merge_squad(
                cards
                    .iter()
                    .filter(|m| m.column != Some(missing))
                    .cloned()
                    .collect(),
            );
            assert_eq!(snap.squad_members.len(), 3);
            for (actual, expected) in snap.squad_members.iter().zip(&cards) {
                assert_eq!(
                    (
                        &actual.player_name,
                        &actual.legend,
                        actual.damage,
                        actual.is_local
                    ),
                    (
                        &expected.player_name,
                        &expected.legend,
                        expected.damage,
                        expected.is_local
                    )
                );
            }
        }
    }
}
