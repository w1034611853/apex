use crate::*;
use anyhow::Context;
use anyhow::{Result, ensure};
use serde::Serialize;
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Default, Serialize)]
pub struct Diagnostics {
    pub os: String,
    pub zero_copy_supported: bool,
    pub apex_running: bool,
    pub detected_encoders: Vec<String>,
    #[serde(default)]
    pub hardware_encoders_probed: bool,
    pub ffmpeg_available: bool,
    pub native_media_foundation: bool,
}
pub fn probe_capabilities() -> Result<Diagnostics> {
    #[cfg(windows)]
    {
        use replayed_encoder::{Vendor, VideoCodec, mft};
        let detected_encoders: Vec<_> = [Vendor::Nvenc, Vendor::Qsv, Vendor::Amf]
            .into_iter()
            .filter(|v| {
                mft::can_encode_with_textures(*v, VideoCodec::H264, (1920, 1080), 16000, 60)
            })
            .map(|v| v.as_str().to_string())
            .collect();
        Ok(Diagnostics {
            os: "windows".into(),
            zero_copy_supported: !detected_encoders.is_empty(),
            detected_encoders,
            hardware_encoders_probed: true,
            apex_running: replayed_capture::wgc::apex_window()?.is_some(),
            ffmpeg_available: false,
            native_media_foundation: true,
        })
    }
    #[cfg(not(windows))]
    Ok(Diagnostics {
        os: std::env::consts::OS.into(),
        hardware_encoders_probed: true,
        ffmpeg_available: replayed_media::binaries::ffmpeg_command().is_ok_and(|mut cmd| {
            cmd.arg("-version")
                .output()
                .is_ok_and(|o| o.status.success())
        }),
        ..Default::default()
    })
}
#[derive(Clone, Default, Serialize)]
pub struct RecorderToast {
    pub seq: u64,
    pub kind: String,
    pub title: String,
    pub detail: String,
}
#[derive(Clone, Default, Serialize)]
pub struct QueueStatus {
    pub queued_count: usize,
    pub active_video: Option<PathBuf>,
    pub last_analyzed_match_id: Option<String>,
    pub last_analysis_error: Option<String>,
}
#[derive(Clone, Default, Serialize)]
pub struct RecorderStatus {
    pub rank_tier: Option<String>,
    pub rank_points: Option<i64>,
    #[serde(default)]
    pub live_player_name: Option<String>,
    #[serde(default)]
    pub live_legend: Option<String>,
    #[serde(default)]
    pub live_rank_tier: Option<String>,
    #[serde(default)]
    pub live_lobby_rank_tier: Option<String>,
    #[serde(default)]
    pub live_lobby_rank_points: Option<i64>,
    #[serde(default)]
    pub live_lobby_observed_at: Option<i64>,
    #[serde(default)]
    pub live_lobby_account_name: Option<String>,
    #[serde(default)]
    pub live_map_name: Option<String>,
    #[serde(default)]
    pub live_rings_count: u32,
    #[serde(default)]
    pub live_ring_round: u32,
    #[serde(default)]
    pub live_ring_source: String,
    #[serde(default)]
    pub live_ring_confidence: f64,
    #[serde(default)]
    pub live_hud_ring_round: u32,
    #[serde(default)]
    pub live_spectating: bool,
    #[serde(default)]
    pub live_player_alive: bool,
    #[serde(skip)]
    ring_hinted_round: u32,
    #[serde(default)]
    pub live_match_elapsed_secs: u64,
    #[serde(default)]
    pub live_summary_captured: bool,
    #[serde(default)]
    pub live_ranked_captured: bool,
    #[serde(default)]
    pub live_ranked_watching: bool,
    #[serde(default)]
    pub live_placement: Option<i64>,
    #[serde(default)]
    pub live_rp_delta: Option<i64>,
    #[serde(default)]
    pub overlay_notice: Option<String>,
    #[serde(default)]
    pub overlay_hint: Option<String>,
    pub live_kills: i64,
    pub live_knocks: i64,
    pub live_assists: i64,
    #[serde(default)]
    pub live_participations: u32,
    #[serde(default)]
    pub live_damage: u32,
    pub live_deaths: i64,
    pub live_summary_detected: bool,
    pub saved_matches_count: u64,
    pub ranked_revision: u64,
    pub last_saved_match_id: Option<String>,
    #[serde(default)]
    pub last_saved_account_name: Option<String>,
    pub audio_status: String,
    pub save_failures: std::collections::BTreeMap<PathBuf, String>,
    pub can_cancel_shutdown: bool,
    pub draining: bool,
    pub shutdown_error: Option<String>,
    pub last_live_error: Option<String>,
    pub queue_status: QueueStatus,
    pub scene_kind: String,
    pub match_state: String,
    pub actual_fps: f32,
    pub dropped_frames: u64,
    pub templates_loaded: bool,
    pub bundled_packs_count: usize,
    #[serde(default)]
    pub bundled_maps_count: usize,
    pub map_scans: u32,
    pub live_map: Option<String>,
    pub last_event: Option<RecorderToast>,
    #[serde(flatten)]
    pub capabilities: Diagnostics,
    pub state: &'static str,
    pub output: Option<PathBuf>,
    pub bookmark_count: usize,
    pub analysis: String,
    pub last_error: Option<String>,
    pub auto: bool,
}
impl RecorderStatus {
    fn toast(&mut self, kind: &str, title: &str, detail: String) {
        let seq = self.last_event.as_ref().map_or(1, |e| e.seq + 1);
        self.last_event = Some(RecorderToast {
            seq,
            kind: kind.into(),
            title: title.into(),
            detail,
        });
    }
    pub fn refresh_overlay_prompts(&mut self) {
        self.overlay_hint = if self.live_ranked_watching && !self.live_ranked_captured {
            Some("💡 切到「排位」页停留 1 秒，自动记录加减分".into())
        } else if self.scene_kind == "summary" && !self.live_summary_captured {
            Some("💡 停留「总结」页 1 秒，自动记录战绩".into())
        } else {
            let hud_round = self.live_hud_ring_round.max(1);
            let calibrated = self.live_ring_round > 0
                && (self.live_ring_source == "full_map" || self.live_ring_confidence >= 0.25);
            let round_needs_calibration = hud_round > self.live_ring_round || !calibrated;
            if self.state == "recording"
                && matches!(self.scene_kind.as_str(), "in_match" | "in_match_hud")
                && self.live_match_elapsed_secs >= 30
                && self.live_player_alive
                && !self.live_spectating
                && round_needs_calibration
                && self.ring_hinted_round < hud_round
            {
                self.ring_hinted_round = hud_round;
                if self.live_map_name.is_none() && self.live_map.is_none() {
                    Some("💡 按一下 M 开大地图，辅助识别地图与毒圈".into())
                } else {
                    Some("💡 按一下 M 开大地图，可记录本轮毒圈".into())
                }
            } else {
                None
            }
        };

        self.overlay_notice = if self.live_ranked_captured {
            let mut details = Vec::new();
            if let Some(tier) = self.live_rank_tier.as_deref().or(self.rank_tier.as_deref()) {
                details.push(tier.to_string());
            }
            if let Some(delta) = self.live_rp_delta {
                details.push(format!("{delta:+} RP"));
            } else if let Some(points) = self.rank_points {
                details.push(format!("{points} RP"));
            }
            Some(if details.is_empty() {
                "✓ 排位已更新".into()
            } else {
                format!("✓ 排位已更新（{}）", details.join(" · "))
            })
        } else if self.live_summary_captured {
            let mut details = Vec::new();
            if let Some(place) = self.live_placement {
                details.push(format!("#{place}"));
            }
            details.push(format!("{}/{}", self.live_kills, self.live_assists));
            details.push(format!("{}伤", self.live_damage));
            Some(format!("✓ 本局战绩已入库（{}）", details.join(" · ")))
        } else if self.live_rings_count > 0 {
            Some(format!("✓ 已记录第 {} 轮毒圈", self.live_rings_count))
        } else if self.state == "recording"
            && self.live_match_elapsed_secs < 6
            && self.scene_kind != "spectating"
            && self.match_state != "spectating"
            && !self.live_spectating
        {
            Some(
                if self.auto {
                    "🎬 已开始录制新对局"
                } else {
                    "🎬 手动录制已开启"
                }
                .into(),
            )
        } else {
            None
        };
    }
}
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn clear_live_lobby(status: &mut RecorderStatus) {
    status.live_lobby_rank_tier = None;
    status.live_lobby_rank_points = None;
    status.live_lobby_observed_at = None;
    status.live_lobby_account_name = None;
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
#[derive(Clone, Default)]
struct LobbyRpTracker {
    quarantined: bool,
    generation: u64,
    history_at: Option<i64>,
    last: Option<apex_vision::lobby::LobbyRank>,
    pending_match: Option<String>,
    // Unlike the differential, protection lasts for the whole lobby.
    protected_match: Option<String>,
    active: Option<String>,
    owner: Option<String>,
    after_ms: i64,
    image: Option<(Instant, std::sync::Arc<image::RgbImage>)>,
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
struct LobbyBackfill {
    match_id: String,
    rank: apex_vision::lobby::LobbyRank,
    diff: i64,
}

#[cfg_attr(not(any(windows, test)), allow(dead_code))]
impl LobbyRpTracker {
    fn accepts_commit(&self, next: &Self) -> bool {
        self.generation == next.generation && self.active == next.active
    }
    fn reset(&mut self) {
        *self = Self {
            generation: self.generation + 1,
            ..Default::default()
        };
    }
    fn invalidate(&mut self) {
        self.generation += 1;
        self.last = None;
        self.history_at = None;
        self.quarantined = true;
    }
    fn begin(&mut self, id: String) {
        self.quarantined = false;
        self.generation += 1;
        if self.active.is_some() || self.pending_match.is_some() {
            self.history_at = None;
            self.last = None;
        }
        self.protected_match = None;
        self.pending_match = None;
        self.active = Some(id);
        self.image = None;
    }
    fn saved(&mut self, id: String, account: String, end: i64, image: Option<image::RgbImage>) {
        self.generation += 1;
        if self.owner.as_ref().is_some_and(|prev| prev != &account) {
            self.last = None;
            self.history_at = None;
        }
        self.owner = Some(account);
        self.active = None;
        self.protected_match = Some(id.clone());
        self.pending_match = Some(id);
        self.after_ms = end;
        self.image = image.map(|img| (Instant::now(), std::sync::Arc::new(img)));
    }
    fn expire_image(&mut self) {
        if self
            .image
            .as_ref()
            .is_some_and(|(when, _)| when.elapsed() > Duration::from_secs(60))
        {
            self.image = None;
        }
    }
    fn accepts(&self, ms: i64) -> bool {
        self.active.is_none() && ms >= self.after_ms
    }

    fn observe(&mut self, rank: apex_vision::lobby::LobbyRank) -> Option<LobbyBackfill> {
        self.image = None;
        let previous = self.last.replace(rank.clone());
        let match_id = self.pending_match.take()?;
        let diff = rank.rank_points - previous?.rank_points;
        if !(-150..=800).contains(&diff) {
            self.quarantined = true;
            self.last = None;
            self.history_at = None;
            return None;
        }
        Some(LobbyBackfill {
            match_id,
            rank,
            diff,
        })
    }
}

#[derive(Default)]
struct Inner {
    retries: std::collections::BTreeMap<PathBuf, (PathBuf, apex_store::Review)>,
    feeding_scene: bool,
    cancel_requested: bool,
    pending_saves: Vec<PathBuf>,
    exports: Vec<PathBuf>,
    status: RecorderStatus,
    session_account_name: Option<String>,
    identity_confirmed: bool,
    identity_vote: Option<(String, String)>,
    account_candidate: Option<String>,
    session_account_quality: u8,
    session_account_pid: Option<u32>,
    #[cfg(any(windows, test))]
    session_start_ms: Option<i64>,
    session_match_ids: Vec<String>,
    lobby_rp: LobbyRpTracker,
    lobby_save_in_progress: bool,
    stop: Option<bool>,
    start: Option<Instant>,
    marks: Vec<(u64, String)>,
    #[cfg(windows)]
    last_poll: Option<Instant>,
    #[cfg(windows)]
    detected_pid: Option<u32>,
}
type Shared = Arc<Mutex<Inner>>;

// Admission spans feed_live (which can arm a writer) through publication of match_state.
#[cfg(any(windows, test))]
struct SceneAdmission(Shared);
#[cfg(any(windows, test))]
impl SceneAdmission {
    fn enter(s: &Shared) -> Option<Self> {
        let mut i = s.lock().unwrap();
        if i.stop.is_some() || i.status.draining {
            return None;
        }
        i.feeding_scene = true;
        Some(Self(s.clone()))
    }
}
#[cfg(any(windows, test))]
impl Drop for SceneAdmission {
    fn drop(&mut self) {
        self.0.lock().unwrap().feeding_scene = false;
    }
}
#[derive(Clone)]
pub struct RecorderController(Shared);
impl Default for RecorderController {
    fn default() -> Self {
        let shared = Shared::default();
        {
            let mut i = shared.lock().unwrap();
            i.status.state = "idle";
            i.status.scene_kind = "other".into();
            i.status.match_state = "idle".into();
        }
        let weak = Arc::downgrade(&shared);
        thread::spawn(move || {
            #[cfg(windows)]
            let result: Result<Diagnostics> = Ok(Diagnostics {
                os: "windows".into(),
                native_media_foundation: true,
                ..Default::default()
            });
            #[cfg(not(windows))]
            let result = probe_capabilities();
            let maps = apex_pipeline::embedded_maps().count();
            let loaded = crate::session::bundled_matcher().is_ok();
            if let Some(s) = weak.upgrade() {
                let mut i = s.lock().unwrap();
                i.status.templates_loaded = loaded;
                i.status.bundled_packs_count = apex_pipeline::EMBEDDED_PACK_COUNT;
                i.status.bundled_maps_count = maps;
                match result {
                    Ok(d) => i.status.capabilities = d,
                    Err(e) => i.status.last_error = Some(e.to_string()),
                }
            }
            #[cfg(windows)]
            let mut absent = replayed_capture::target::ExitDebounce::default();
            #[cfg(windows)]
            loop {
                thread::sleep(Duration::from_millis(1500));
                let Some(s) = weak.upgrade() else { break };
                {
                    let i = s.lock().unwrap();
                    if i.status.state == "waiting"
                        || i.status.state == "idle"
                            && i.last_poll
                                .is_none_or(|t| t.elapsed() > Duration::from_secs(3))
                    {
                        continue;
                    }
                }
                let pid = s.lock().unwrap().detected_pid;
                if let Ok((target, present)) = replayed_capture::wgc::apex_presence(pid) {
                    let mut i = s.lock().unwrap();
                    if i.detected_pid != pid || !absent.observe(pid, present) {
                        continue;
                    }
                    i.detected_pid = target.map(|window| window.pid);
                    i.status.capabilities.apex_running = i.detected_pid.is_some()
                } else {
                    absent = Default::default();
                }
            }
        });
        Self(shared)
    }
}
impl Drop for RecorderController {
    fn drop(&mut self) {
        if Arc::strong_count(&self.0) == 1 {
            let _ = self.stop_manual_recording(false);
        }
    }
}
impl RecorderController {
    pub fn status(&self) -> RecorderStatus {
        #[cfg(windows)]
        {
            self.0.lock().unwrap().last_poll = Some(Instant::now());
        }
        self.status_snapshot()
    }
    /// Overlay refreshes must not keep the idle Windows discovery loop running.
    pub fn status_snapshot(&self) -> RecorderStatus {
        let i = self.0.lock().unwrap();
        let mut s = i.status.clone();
        if let Some(start) = i.start {
            s.live_match_elapsed_secs = start.elapsed().as_secs();
        }
        s.refresh_overlay_prompts();
        s
    }
    pub fn probe_hardware_encoders(&self) -> Result<RecorderStatus> {
        self.probe_hardware_with(probe_capabilities)
    }

    fn probe_hardware_with(
        &self,
        probe: impl FnOnce() -> Result<Diagnostics>,
    ) -> Result<RecorderStatus> {
        let diagnostics = probe()?;
        self.0.lock().unwrap().status.capabilities = diagnostics;
        Ok(self.status_snapshot())
    }

    pub fn start_manual_recording(&self, mut c: RecorderConfig) -> Result<()> {
        c.mode = RecordingMode::FullSession;
        self.start(c)
    }
    pub fn start_auto_watch(&self, mut c: RecorderConfig) -> Result<()> {
        c.mode = RecordingMode::PerMatch;
        self.start(c)
    }
    fn start(&self, c: RecorderConfig) -> Result<()> {
        let mut i = self.0.lock().unwrap();
        ensure!(
            !i.status.draining && i.status.state == "idle",
            "recorder busy"
        );
        i.status.audio_status.clear();
        ensure!((1..=120).contains(&c.fps), "invalid FPS");
        i.identity_confirmed = false;
        i.identity_vote = None;
        i.session_account_name = None;
        i.account_candidate = None;
        i.session_account_quality = 0;
        i.session_account_pid = None;
        i.session_match_ids.clear();
        i.lobby_rp.reset();
        i.lobby_save_in_progress = false;
        i.status.actual_fps = 0.;
        i.status.dropped_frames = 0;
        i.status.scene_kind = "other".into();
        i.status.match_state = "idle".into();
        i.status.live_ranked_watching = false;
        i.status.live_lobby_rank_tier = None;
        i.status.live_lobby_rank_points = None;
        i.status.live_lobby_observed_at = None;
        i.status.live_lobby_account_name = None;
        i.status.live_match_elapsed_secs = 0;
        i.stop = None;
        i.marks.clear();
        i.status.bookmark_count = 0;
        i.status.output = None;
        i.status.last_error = None;
        i.status.auto = c.mode == RecordingMode::PerMatch;
        i.status.state = if i.status.auto { "waiting" } else { "starting" };
        if i.status.auto {
            i.status
                .toast("auto_watch_started", "自动录制已开启", String::new());
        }
        let s = self.0.clone();
        thread::spawn(move || {
            let result = record(&c, &s);
            let mut i = s.lock().unwrap();
            if let Err(e) = result {
                i.status.toast("error", "录制失败", format!("{e:#}"));
                i.status.last_error = Some(format!("{e:#}"))
            }
            i.start = None;
            i.identity_confirmed = false;
            i.identity_vote = None;
            i.session_account_name = None;
            i.account_candidate = None;
            i.session_account_quality = 0;
            i.session_account_pid = None;
            i.session_match_ids.clear();
            i.lobby_rp.reset();
            i.lobby_save_in_progress = false;
            clear_live_lobby(&mut i.status);
            i.status.state = "idle";
            i.status.actual_fps = 0.;
            i.status.match_state = "idle".into();
            i.status.live_ranked_watching = false;
            i.status.refresh_overlay_prompts();
        });
        Ok(())
    }
    pub fn stop_manual_recording(&self, run_analysis: bool) -> Result<()> {
        let mut i = self.0.lock().unwrap();
        ensure!(
            i.status.state != "idle" && i.stop.is_none(),
            "no active recorder"
        );
        i.stop = Some(run_analysis);
        i.status.state = "stopping";
        Ok(())
    }
    pub fn add_bookmark(&self, label: String) -> Result<()> {
        let mut i = self.0.lock().unwrap();
        ensure!(i.status.state == "recording", "outside recording");
        let t = i.start.unwrap().elapsed().as_millis() as u64;
        i.status
            .toast("bookmark_added", "已添加标记", label.clone());
        i.marks.push((t, label));
        i.status.bookmark_count = i.marks.len();
        Ok(())
    }
}
#[cfg(test)]
fn queue(c: &RecorderConfig, s: &Shared) -> Queue {
    let (q, events) = Queue::spawn(c.clone());
    let s = s.clone();
    thread::spawn(move || {
        for e in events {
            let mut i = s.lock().unwrap();
            i.status.analysis = match e {
                Status::Queued => {
                    i.status.queue_status.queued_count += 1;
                    "排队中"
                }
                Status::Analyzing(path) => {
                    let q = &mut i.status.queue_status;
                    q.queued_count = q.queued_count.saturating_sub(1);
                    q.active_video = Some(path);
                    i.status
                        .toast("analysis_started", "正在分析", String::new());
                    "分析中"
                }
                Status::Completed { match_id } => {
                    let q = &mut i.status.queue_status;
                    q.active_video = None;
                    q.last_analysis_error = None;
                    q.last_analyzed_match_id = Some(match_id.clone());
                    i.status.toast("analysis_ready", "复盘已就绪", match_id);
                    "已完成"
                }
                Status::Failed { error } => {
                    i.status.queue_status.active_video = None;
                    i.status.queue_status.last_analysis_error = Some(error.clone());
                    i.status.toast("error", "分析失败", error.clone());

                    "失败"
                }
            }
            .into();
        }
    });
    q
}
fn begin(s: &Shared, path: PathBuf, start: Instant) {
    let mut i = s.lock().unwrap();
    i.status
        .toast("match_started", "开始录制", path.display().to_string());
    i.status.map_scans = 0;
    i.status.live_map = None;
    i.status.live_map_name = None;
    i.status.live_legend = None;
    i.status.live_rings_count = 0;
    i.status.live_ring_round = 0;
    i.status.live_ring_source.clear();
    i.status.live_ring_confidence = 0.;
    i.status.live_hud_ring_round = 0;
    i.status.live_spectating = false;
    i.status.live_player_alive = true;
    i.status.ring_hinted_round = 0;
    i.status.live_match_elapsed_secs = 0;
    i.status.live_summary_captured = false;
    i.status.live_ranked_captured = false;
    i.status.live_ranked_watching = false;
    i.status.live_placement = None;
    i.status.live_rp_delta = None;
    i.status.rank_tier = None;
    i.status.rank_points = None;
    i.status.live_kills = 0;
    i.status.live_knocks = 0;
    i.status.live_assists = 0;
    i.status.live_participations = 0;
    i.status.live_damage = 0;
    i.status.live_deaths = 0;
    i.status.live_summary_detected = false;
    i.status.analysis = "实时识别中".into();
    i.start = Some(start);
    i.lobby_rp.begin(
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    );
    i.lobby_save_in_progress = false;
    i.status.output = Some(path);
    i.status.bookmark_count = 0;
    i.marks.clear();
    if i.stop.is_none() {
        i.status.state = "recording"
    }
    i.status.refresh_overlay_prompts();
}
#[cfg(any(windows, test))]
fn set_ranked_watching(s: &Shared, watching: bool) {
    let mut i = s.lock().unwrap();
    if i.status.live_ranked_watching != watching {
        i.status.live_ranked_watching = watching;
        i.status.refresh_overlay_prompts();
    }
}
fn markers(s: &Shared, path: &std::path::Path, duration: u64) -> Result<Vec<u64>> {
    let mut i = s.lock().unwrap();
    i.start = None;
    i.status.analysis.clear();
    if i.stop.is_none() {
        i.status.state = "watching"
    }
    i.status.toast(
        "match_ended",
        "录制结束，正在保存",
        path.display().to_string(),
    );
    let mut marks = std::mem::take(&mut i.marks);
    marks.retain(|m| m.0 < duration);
    i.status.bookmark_count = marks.len();
    drop(i);
    if !marks.is_empty() {
        fs::write(
            path.with_extension("bookmarks.json"),
            serde_json::to_vec(&marks)?,
        )?
    }
    Ok(marks.into_iter().map(|m| m.0).collect())
}
fn epoch() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
#[cfg(not(windows))]
fn manual_done(
    c: &RecorderConfig,
    s: &Shared,
    path: PathBuf,
    started_at: i64,
    start: Instant,
) -> Result<()> {
    let duration = start.elapsed().as_millis() as u64;
    markers(s, &path, duration)?;
    // The non-Windows fixture generates a test pattern, never gameplay.
    let id = format!("apex-{started_at}");
    apex_store::Store::open(&c.db_path)?.save(&apex_store::Review {
        game: apex_store::Match {
            id: id.clone(),
            started_at,
            ended_at: Some(started_at + duration as i64),
            video_path: Some(path.display().to_string()),
            status: "complete".into(),
            map_name: "测试画面".into(),
            ..Default::default()
        },
        ..Default::default()
    })?;
    let mut guard = s.lock().unwrap();
    guard.status.saved_matches_count += 1;
    guard.status.last_saved_match_id = Some(id.clone());
    guard.status.last_saved_account_name = Some(String::new());
    guard.status.last_live_error = None;
    guard.status.queue_status.last_analyzed_match_id = Some(id);
    guard.status.analysis = "已完成".into();
    guard
        .status
        .toast("analysis_ready", "测试录像已保存", String::new());
    Ok(())
}
#[cfg(not(windows))]
fn record(c: &RecorderConfig, s: &Shared) -> Result<()> {
    let auto = c.mode == RecordingMode::PerMatch;
    let ts = epoch();
    let path = c.output_dir.join(format!("apex-{ts}.mp4"));
    let start = Instant::now();
    if !auto {
        fs::create_dir_all(&c.output_dir)?;
        begin(s, path.clone(), start)
    }
    while s.lock().unwrap().stop.is_none() {
        thread::sleep(Duration::from_millis(20))
    }
    if auto {
        return Ok(());
    }
    let status = replayed_media::binaries::ffmpeg_command()?
        .args([
            "-nostdin",
            "-v",
            "error",
            "-n",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=10",
            "-t",
            &start.elapsed().as_secs_f64().max(0.2).to_string(),
            "-c:v",
            "mpeg4",
        ])
        .arg(&path)
        .status()?;
    ensure!(status.success(), "stub MP4 generation failed");
    manual_done(c, s, path, ts, start)
}

#[cfg(windows)]
fn record(c: &RecorderConfig, s: &Shared) -> Result<()> {
    let mut attempts = 0;
    loop {
        let result = record_target(c, s);
        if c.mode != RecordingMode::PerMatch || s.lock().unwrap().stop.is_some() {
            return result;
        }
        if let Err(e) = &result
            && recoverable(e)
        {
            if attempts >= 4 {
                return result;
            }
            attempts += 1;
            thread::sleep(Duration::from_millis(100 << attempts));
            let mut i = s.lock().unwrap();
            if i.stop.is_some() {
                return result;
            }
            i.start = None;
            i.session_start_ms = Some(epoch());
            i.lobby_rp.reset();
            i.lobby_save_in_progress = false;
            clear_live_lobby(&mut i.status);
            i.status.match_state = "idle".into();
            i.status.state = "waiting";
            continue;
        }
        if result.is_err() && s.lock().unwrap().detected_pid.is_some() {
            return result;
        }
        let mut i = s.lock().unwrap();
        if i.stop.is_some() {
            return result;
        }
        if let Err(e) = result {
            i.status.toast("error", "录制失败", format!("{e:#}"));
            i.status.last_error = Some(format!("{e:#}"))
        }
        i.start = None;
        i.identity_confirmed = false;
        i.identity_vote = None;
        i.session_account_name = None;
        i.account_candidate = None;
        i.session_account_quality = 0;
        i.session_account_pid = None;
        i.session_match_ids.clear();
        i.lobby_rp.reset();
        i.lobby_save_in_progress = false;
        clear_live_lobby(&mut i.status);
        i.status.live_player_name = None;
        i.status.actual_fps = 0.;
        i.status.match_state = "idle".into();
        i.status.scene_kind = "other".into();
        i.status.live_ranked_watching = false;
        i.status.state = "waiting";
        i.status.refresh_overlay_prompts();
    }
}
#[cfg(windows)]
fn record_target(c: &RecorderConfig, s: &Shared) -> Result<()> {
    use apex_events::cv::Image;
    use replayed_capture::wgc::{apex_window, scene_bgr};
    let auto = c.mode == RecordingMode::PerMatch;
    let mut stability = replayed_capture::target::ApexTargetStability::default();
    let mut exit = replayed_capture::target::ExitDebounce::default();
    let (target, pid) = loop {
        if s.lock().unwrap().stop.is_some() {
            return Ok(());
        }
        let candidate = if auto {
            let previous = s.lock().unwrap().session_account_pid;
            match replayed_capture::wgc::apex_presence(previous) {
                Ok((window, present)) => {
                    if previous.is_some() && exit.observe(previous, present) {
                        let mut i = s.lock().unwrap();
                        i.session_account_pid = None;
                        i.detected_pid = None;
                        i.identity_confirmed = false;
                        i.identity_vote = None;
                        i.session_account_name = None;
                        i.account_candidate = None;
                        i.session_account_quality = 0;
                        i.session_match_ids.clear();
                        i.lobby_rp.reset();
                        i.status.live_player_name = None;
                    }
                    window
                }
                Err(_) => {
                    exit = Default::default();
                    None
                }
            }
        } else {
            apex_window()?
        };
        let detected = if auto {
            stability.observe(candidate)
        } else {
            candidate
        };
        if let Some(window) = detected {
            let pid = window.pid;
            let mut target =
                replayed_capture::target::CaptureTarget::from_config(0, "Apex Legends");
            target.window_id = Some(window.hwnd);
            bind_session_pid(s, pid);
            let mut i = s.lock().unwrap();
            i.status
                .toast("apex_detected", "已检测到 Apex", pid.to_string());
            i.detected_pid = Some(pid);
            i.status.capabilities.apex_running = true;
            break (target, Some(pid));
        }
        if !auto {
            break (Default::default(), None);
        }
        s.lock().unwrap().status.capabilities.apex_running = false;
        thread::sleep(Duration::from_millis(1500))
    };
    fs::create_dir_all(&c.output_dir)?;
    let _runtime = apex_pipeline::decode::Runtime::start()?;
    let ts = epoch();
    check_space(&c.output_dir, &c.db_path)?;
    let mut sink = windows::NativeSink::new(c.output_dir.clone(), ts, c.aspect_mode);
    let (mut live, mut samples) = windows::LiveCapture::open(
        c,
        target,
        pid,
        |gpu| {
            let (w, h, data) = scene_bgr(gpu)?;
            Image::new(w, h, 3, data)
        },
        sink.clone(),
    )?;
    let start = Instant::now();
    if !auto {
        drop(samples);
        let path = c.output_dir.join(format!("apex-{ts}.mp4"));
        sink.start(0)?;
        begin(s, path.clone(), start);
        let result = loop {
            if s.lock().unwrap().stop.is_some() {
                break Ok(());
            }
            if let Err(e) = pump(&mut live, s) {
                break Err(e);
            }
        };
        let stopped = live.stop();
        let finished = sink.finish(0);
        let capture = crate::mf_writer::after_cleanup(result, stopped);
        finished?;
        let duration = start.elapsed().as_millis() as u64;
        let saved = markers(s, &path, duration);
        let finalized = sink.check_finalize().and_then(|_| {
            ensure!(path.is_file(), "missing video file");
            Ok(())
        });
        let state = recording_end(&finalized, capture.is_err());
        persist_recording(
            sink.completed(),
            c,
            s,
            &path,
            ts + duration as i64,
            0,
            false,
            state,
            None,
        );
        return finalized.and(capture).and(saved.map(|_| ()));
    }
    {
        let mut i = s.lock().unwrap();
        if i.stop.is_none() {
            i.status.state = "watching";
        }
    }

    let mut session = Session::live(sink.clone(), ts)?;
    let status = s.clone();
    session.before_enqueue = Some(Box::new(move |job| {
        match markers(&status, &job.path, (job.ended_at - job.started_at) as u64) {
            Ok(marks) => job.bookmarks = marks,
            Err(error) => {
                let mut guard = status.lock().unwrap();
                guard.status.last_error = Some(format!("书签保存失败: {error:#}"));
            }
        }
        Ok(())
    }));
    let (save_tx, save_worker) = start_save_worker(c, s);
    let (lobby_tx, lobby_join) = lobby_worker(
        c.db_path.clone(),
        s.clone(),
        apex_vision::summary_ocr::default_ocr_backend(),
        ts,
        pid,
    );
    sink.watch_lobby(lobby_tx);

    let matcher = session.take_matcher();
    let aspect_mode = c.aspect_mode;
    let (tx, rx) = std::sync::mpsc::channel();
    let consumer = thread::spawn(move || -> Result<()> {
        replayed_capture::platform::lower_analysis_priority();
        loop {
            match samples.sample() {
                Ok(Some((t, img))) => {
                    let scene = crate::session::classify(&matcher, img, aspect_mode)?;
                    if tx.send((t, scene)).is_err() {
                        break;
                    }
                }
                Ok(None) => thread::sleep(Duration::from_millis(20)),
                Err(e) => {
                    if e.downcast_ref::<std::sync::mpsc::TryRecvError>().is_some() {
                        break;
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    });
    let mut tails = TailBatch::default();
    let mut feed = |t, scene: apex_events::SceneFrame, interrupted: bool| -> Result<()> {
        let defer = save_tx.depth.load(std::sync::atomic::Ordering::SeqCst)
            + crate::live_analyzer::late_workers()
            >= 2;
        sink.defer_analysis(defer);
        sink.lobby_scene(scene.kind == "lobby");
        let boundary = matches!(scene.kind, "lobby" | "pre_match" | "in_match_hud");
        if boundary {
            sink.stop_ranked();
            set_ranked_watching(s, false);
        }
        let Some(_admission) = SceneAdmission::enter(s) else {
            return Ok(());
        };
        if let Some(job) = session.feed_live(t, &scene, None)? {
            s.lock().unwrap().lobby_save_in_progress = true;
            let finalized = sink.check_finalize().and_then(|_| {
                ensure!(job.path.is_file(), "missing video file");
                Ok(())
            });
            let saved_tx = std::sync::mpsc::sync_channel(1).0;
            let (owner_generation, bookmarks, target_lost) = {
                let guard = s.lock().unwrap();
                (
                    guard.lobby_rp.generation,
                    guard.status.bookmark_count,
                    guard.detected_pid != pid,
                )
            };
            tails.owner_generation = Some(owner_generation);
            save_tx.send(SaveJob {
                outcome: recording_end(&finalized, target_lost || interrupted),
                marker_count: bookmarks.max(job.bookmarks.len()),
                confirmed_hud: job.confirmed_hud,
                tails: std::mem::take(&mut tails),
                engine: sink.completed(),
                path: job.path,
                end: job.ended_at,
                saved: saved_tx,
            })?;
            finalized?;
        }
        if scene.match_context
            && !boundary
            && session.state() == State::TentativeEnd
            && !defer
            && tails.readers.iter().filter(|h| !h.is_finished()).count() < 2
            && !sink.ranked_watching()
        {
            let output = tails.open();
            let (frames, reader) = ranked_reader(
                format!("apex-{}", ts + session.start_ms() as i64),
                c.db_path.clone(),
                s.clone(),
                apex_vision::summary_ocr::default_ocr_backend(),
                None,
                sink.geometry.clone(),
                aspect_mode,
                Some(output),
            );
            tails.readers.push(reader);
            sink.watch_ranked(t, frames);
            set_ranked_watching(s, true);
        }
        sink.post_match(
            t,
            scene.match_context || scene.kind == "lobby",
            session.state() == State::TentativeEnd,
        );
        if matches!(
            session.state(),
            State::InMatch | State::Spectating | State::TentativeEnd
        ) && s.lock().unwrap().start.is_none()
        {
            let offset = session.start_ms();
            begin(
                s,
                c.output_dir
                    .join(format!("apex-{}.mp4", ts + offset as i64)),
                start + Duration::from_millis(offset),
            )
        }

        let mut i = s.lock().unwrap();
        i.status.scene_kind = match scene.kind {
            "pre_match" if scene.scores.contains_key("legend_select") => "legend_select",
            "pre_match" => "countdown",
            "in_match_hud" => "in_match",
            _ if scene.match_context => "summary",
            k => k,
        }
        .into();
        i.status.match_state = match session.state() {
            State::Idle => "idle",
            State::Countdown => "countdown",
            State::InMatch => "in_match",
            State::Spectating => "spectating",
            State::TentativeEnd => "tentative_end",
        }
        .into();
        i.status.refresh_overlay_prompts();
        Ok(())
    };
    let result = (|| -> Result<()> {
        loop {
            {
                let i = s.lock().unwrap();
                if i.stop.is_some() || i.detected_pid != pid {
                    break;
                }
            }
            pump(&mut live, s)?;
            for (t, scene) in rx.try_iter() {
                feed(t, scene, false)?;
            }
            ensure!(!consumer.is_finished(), "scene worker stopped");
        }
        Ok(())
    })();
    let stopped = live.stop();
    let joined = consumer
        .join()
        .map_err(|_| anyhow::anyhow!("scene consumer crashed"))
        .and_then(|r| r);
    let mut outcome = joined.and(result);
    for (t, scene) in rx {
        if let Err(e) = feed(t, scene, outcome.is_err() || stopped.is_err()) {
            outcome = Err(e);
            break;
        }
    }
    drop(feed);
    sink.stop_ranked();
    sink.stop_lobby();
    let finish = (|| -> Result<()> {
        if let Some(job) = session.finish(start.elapsed().as_millis() as u64)? {
            s.lock().unwrap().lobby_save_in_progress = true;
            let finalized = sink.check_finalize().and_then(|_| {
                ensure!(job.path.is_file(), "missing video file");
                Ok(())
            });
            let saved_tx = std::sync::mpsc::sync_channel(1).0;
            let (owner_generation, bookmarks, target_lost) = {
                let guard = s.lock().unwrap();
                (
                    guard.lobby_rp.generation,
                    guard.status.bookmark_count,
                    guard.detected_pid != pid,
                )
            };
            tails.owner_generation = Some(owner_generation);
            save_tx.send(SaveJob {
                outcome: recording_end(
                    &finalized,
                    outcome.is_err() || stopped.is_err() || target_lost,
                ),
                marker_count: bookmarks.max(job.bookmarks.len()),
                confirmed_hud: job.confirmed_hud,
                tails: std::mem::take(&mut tails),
                engine: sink.completed(),
                path: job.path,
                end: job.ended_at,
                saved: saved_tx,
            })?;
            finalized?;
        }
        Ok(())
    })();
    drop(save_tx);
    let saved = save_worker.join();
    let lobby = lobby_join.join();
    ensure!(saved.is_ok() && lobby.is_ok(), "保存线程异常结束");
    if outcome.as_ref().is_err_and(recoverable) {
        if let Err(e) = finish {
            return outcome.context(format!("收尾失败: {e:#}"));
        }
        return outcome;
    }
    finish.and(outcome).and(stopped)
}

#[cfg(any(windows, test))]
fn persist_ranked_stats(
    id: &str,
    db: &std::path::Path,
    shared: &Shared,
    stats: apex_vision::summary_ocr::SummaryStats,
    saved: &mut apex_vision::summary_ocr::SummaryStats,
) {
    let mut next = saved.clone();
    next.merge_from(&stats);
    if next == *saved {
        return;
    }
    let account_name = {
        let guard = shared.lock().unwrap();
        (guard.status.last_saved_match_id.as_deref() == Some(id))
            .then(|| guard.status.last_saved_account_name.clone())
            .flatten()
    };
    let source = if stats.rp_verified && stats.rp_delta.is_some() {
        "verified_ranked_page"
    } else {
        "ranked_breakdown"
    };
    let review_required = stats
        .field_conflicts
        .iter()
        .any(|c| c.field.contains("rp") || matches!(c.field, "rank_points" | "rank_tier"));
    let result = apex_store::Store::open(db).and_then(|mut store| {
        let changed = store.update_match_ranked_stats_with_source_for_account(
            id,
            stats.rank_tier.as_deref(),
            stats.rank_points,
            stats.rp_delta,
            account_name.as_deref(),
            source,
            review_required,
        )?;
        Ok((changed, store.stats(id)?))
    });
    let mut guard = shared.lock().unwrap();
    let status = &mut guard.status;
    let (changed, actual) = match result {
        Ok(value) => value,
        Err(e) => {
            status.last_live_error = Some(format!("排位数据保存失败: {e}"));
            return;
        }
    };
    if let Some(actual) = actual {
        next.rank_tier = actual.rank_tier;
        next.rank_points = actual.rank_points;
        next.rp_delta = actual.rp_delta;
    } else {
        return;
    }
    *saved = next;
    if changed {
        status.ranked_revision += 1;
    }
    if status.state == "recording" || status.last_saved_match_id.as_deref() != Some(id) {
        return;
    }
    if let Some(tier) = &saved.rank_tier {
        status.live_rank_tier = Some(tier.clone());
    }
    if status.last_saved_match_id.as_deref() == Some(id) && status.state != "recording" {
        if saved.rank_tier.is_some() {
            status.rank_tier = saved.rank_tier.clone();
        }
        status.rank_points = saved.rank_points.or(status.rank_points);
        if saved.rp_delta.is_some() {
            status.live_rp_delta = saved.rp_delta;
        }
        status.live_ranked_captured = true;
        status.refresh_overlay_prompts();
    }
}

#[cfg(any(windows, test))]
fn accumulate_ranked_stats(
    pending: &mut apex_vision::summary_ocr::SummaryStats,
    stats: apex_vision::summary_ocr::SummaryStats,
) {
    if pending.rp_verified {
        return;
    }
    if stats.rp_verified {
        *pending = stats;
    } else {
        pending.merge_from(&stats);
    }
}

// A closed sender drains only frames captured for this saved id. Neither
// inference nor SQLite access runs on the WGC thread.
#[cfg(test)]
fn ranked_worker(
    id: String,
    db: PathBuf,
    shared: Shared,
    ocr: impl apex_vision::summary_ocr::OcrBackend + Send + 'static,
    saved: Option<std::sync::mpsc::Receiver<bool>>,
    session: crate::live_analyzer::SessionGeometry,
    aspect_mode: apex_vision::geometry::AspectMode,
) -> std::sync::mpsc::SyncSender<(i64, crate::live_analyzer::ReadFrame)> {
    ranked_reader(id, db, shared, ocr, saved, session, aspect_mode, None).0
}
#[cfg(any(windows, test))]
type TailResult = (String, u64, apex_vision::summary_ocr::SummaryStats);
#[cfg(any(windows, test))]
fn ranked_reader(
    id: String,
    db: PathBuf,
    shared: Shared,
    ocr: impl apex_vision::summary_ocr::OcrBackend + Send + 'static,
    saved: Option<std::sync::mpsc::Receiver<bool>>,
    session: crate::live_analyzer::SessionGeometry,
    aspect_mode: apex_vision::geometry::AspectMode,
    output: Option<(u64, std::sync::mpsc::Sender<TailResult>)>,
) -> (
    std::sync::mpsc::SyncSender<(i64, crate::live_analyzer::ReadFrame)>,
    thread::JoinHandle<()>,
) {
    let (tx, rx) = std::sync::mpsc::sync_channel::<(i64, crate::live_analyzer::ReadFrame)>(2);
    let (placement, kills, assists) = {
        let guard = shared.lock().unwrap();
        (
            guard.status.live_placement,
            Some(guard.status.live_kills),
            Some(guard.status.live_assists),
        )
    };
    let join = thread::spawn(move || {
        #[cfg(windows)]
        let _runtime = apex_pipeline::decode::Runtime::start().ok();
        let (ocr_tx, ocr_rx) = std::sync::mpsc::sync_channel(2);
        let capture = crate::live_analyzer::spawn_flash_capture(rx, ocr_tx, session, aspect_mode);
        let save_gate = saved;
        let mut pending = apex_vision::summary_ocr::SummaryStats::default();
        let mut persisted = apex_vision::summary_ocr::SummaryStats::default();
        let mut observer = crate::live_analyzer::RankedObserver::default();
        for frame in ocr_rx {
            let Some(stats) = observer.observe_for_match(
                frame.t,
                frame.image.as_ref(),
                frame.geometry,
                &ocr,
                true,
                placement,
                kills,
                assists,
            ) else {
                continue;
            };
            if save_gate.is_none() && output.is_none() {
                persist_ranked_stats(&id, &db, &shared, stats, &mut persisted);
            } else {
                accumulate_ranked_stats(&mut pending, stats);
            }
        }
        capture.join().expect("flash capture worker panicked");
        if let Some(stats) = observer.observe_for_match(
            i64::MAX,
            &image::RgbImage::new(1, 1),
            apex_vision::geometry::FrameGeometry::new(1, 1, aspect_mode),
            &ocr,
            false,
            placement,
            kills,
            assists,
        ) {
            if save_gate.is_none() && output.is_none() {
                persist_ranked_stats(&id, &db, &shared, stats, &mut persisted);
            } else {
                accumulate_ranked_stats(&mut pending, stats);
            }
        }
        if let Some((generation, tx)) = output {
            if tx.send((id, generation, pending)).is_err() {
                eprintln!("ranked result after drain deadline");
            }
            return;
        }
        if let Some(saved) = save_gate {
            if !saved.recv_timeout(Duration::from_secs(30)).unwrap_or(false) {
                return;
            }
            persist_ranked_stats(&id, &db, &shared, pending, &mut persisted);
        }
        let mut guard = shared.lock().unwrap();
        if guard.status.last_saved_match_id.as_ref() == Some(&id)
            && guard.status.state != "recording"
        {
            guard.status.live_ranked_watching = false;
            guard.status.refresh_overlay_prompts();
        }
    });
    (tx, join)
}

#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code))]
fn lobby_worker(
    db: PathBuf,
    shared: Shared,
    ocr: impl apex_vision::summary_ocr::OcrBackend + Send + 'static,
    epoch: i64,
    pid: Option<u32>,
) -> (
    std::sync::mpsc::SyncSender<(i64, crate::live_analyzer::ReadFrame)>,
    thread::JoinHandle<()>,
) {
    let (tx, rx) = std::sync::mpsc::sync_channel::<(i64, crate::live_analyzer::ReadFrame)>(1);
    let join = thread::spawn(move || {
        #[cfg(windows)]
        let _runtime = apex_pipeline::decode::Runtime::start().ok();
        #[cfg(windows)]
        replayed_capture::platform::lower_analysis_priority();
        let mut stabilizer = apex_vision::lobby::LobbyRankStabilizer::default();
        loop {
            let generation = shared.lock().unwrap().lobby_rp.generation;
            let (t, read) = match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(frame) => frame,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                Err(_) => {
                    let mut guard = shared.lock().unwrap();
                    if guard.session_account_pid != pid {
                        break;
                    }
                    if guard.lobby_rp.generation != generation {
                        continue;
                    }
                    guard.lobby_rp.expire_image();
                    clear_live_lobby(&mut guard.status);
                    continue;
                }
            };
            let frame_generation = shared.lock().unwrap().lobby_rp.generation;
            let Ok(img) = read() else { continue };
            let reading = apex_vision::lobby::read_lobby_rank_panel(&img, &ocr);
            let (mut next, backfill, image, rank, account, pending) = {
                let mut guard = shared.lock().unwrap();
                guard.lobby_rp.expire_image();
                if guard.session_account_pid != pid {
                    break;
                }
                if guard.lobby_rp.generation != frame_generation {
                    stabilizer = Default::default();
                    continue;
                }
                if guard.account_candidate.is_some()
                    || guard.lobby_rp.quarantined
                    || guard.lobby_save_in_progress
                    || guard.status.match_state != "idle"
                    || !guard.lobby_rp.accepts(epoch + t)
                {
                    clear_live_lobby(&mut guard.status);
                    stabilizer = Default::default();
                    continue;
                }
                let Some(rank) = stabilizer.observe(t, reading) else {
                    continue;
                };
                guard.status.live_lobby_rank_tier = Some(rank.rank_tier.clone());
                guard.status.live_lobby_rank_points = Some(rank.rank_points);
                guard.status.live_lobby_observed_at = Some(epoch + t);
                let account = guard.lobby_rp.owner.clone().unwrap_or_default();
                guard.status.live_lobby_account_name =
                    (!account.is_empty()).then_some(account.clone());
                let mut next = guard.lobby_rp.clone();
                // A late return to a ranked lobby is only a fresh baseline.
                if next.pending_match.is_some() && epoch + t - next.after_ms > 60_000 {
                    next.history_at = None;
                    next.last = None;
                }
                let image = next.image.take();
                let backfill = next.observe(rank.clone());
                next.owner = (!account.is_empty()).then_some(account.clone());
                (
                    next,
                    backfill,
                    image,
                    rank,
                    account,
                    guard.lobby_rp.protected_match.clone(),
                )
            };
            let result = apex_store::Store::open(&db).and_then(|mut store| {
                let conflict = if let Some(id) = &pending {
                    store.protected_balance_conflict(id, &rank.rank_tier, rank.rank_points)?
                } else {
                    false
                };
                if conflict {
                    next.quarantined = true;
                    next.last = None;
                    next.history_at = None;
                }
                let changed = if conflict {
                    true
                } else if let Some(backfill) = &backfill {
                    store.apply_lobby_differential(
                        &backfill.match_id,
                        &backfill.rank.rank_tier,
                        backfill.rank.rank_points,
                        backfill.diff,
                    )?
                } else {
                    false
                };
                if let Some(b) = &backfill
                    && store
                        .review(&b.match_id)?
                        .is_some_and(|r| r.game.needs_review)
                {
                    next.quarantined = true;
                    next.last = None;
                    next.history_at = None;
                }
                let eligible = next.last.is_some();
                let recorded = eligible
                    && !account.is_empty()
                    && store.record_session_lobby_rank(
                        &account,
                        &rank.rank_tier,
                        rank.rank_points,
                        epoch + t,
                        next.history_at,
                    )?;
                if eligible && !account.is_empty() {
                    next.history_at = Some(epoch + t);
                }
                if changed
                    && let Some(backfill) = &backfill
                    && let Some((when, img)) = image
                    && when.elapsed() <= Duration::from_secs(60)
                    && let Ok(Some(mut review)) = store.review(&backfill.match_id)
                    && review.game.needs_review
                    && review.game.review_snapshot_path.is_none()
                {
                    crate::live_analyzer::save_review_snapshot(&mut review, Some(&img), &db);
                    if let Some(path) = review.game.review_snapshot_path
                        && let Err(error) = store.attach_review_snapshot(&backfill.match_id, &path)
                    {
                        eprintln!("待核对快照关联失败: {error}");
                    }
                }
                let actual = match &backfill {
                    Some(backfill) => store.stats(&backfill.match_id)?,
                    None => None,
                };
                Ok((recorded || changed, actual))
            });
            let mut guard = shared.lock().unwrap();
            if guard.session_account_pid != pid {
                continue;
            }
            if let Some(backfill) = &backfill
                && guard.lobby_rp.pending_match.as_ref() != Some(&backfill.match_id)
            {
                continue;
            }
            if !guard.lobby_rp.accepts_commit(&next) || guard.account_candidate.is_some() {
                continue;
            }
            if matches!(result, Ok((true, _))) {
                guard.status.ranked_revision += 1;
            }
            if result.is_ok() {
                next.generation += 1;
                guard.lobby_rp = next;
            }
            let status = &mut guard.status;
            match &result {
                Ok((true, _)) => {}
                Ok((false, _)) => continue,
                Err(error) => {
                    status.last_live_error = Some(format!("大厅排位分校对失败: {error}"));
                    continue;
                }
            }
            if let Some(backfill) = backfill
                && status.last_saved_match_id.as_deref() == Some(backfill.match_id.as_str())
            {
                let Ok((_, Some(actual))) = &result else {
                    continue;
                };
                status.live_rank_tier = actual.rank_tier.clone();
                status.rank_tier = actual.rank_tier.clone();
                status.rank_points = actual.rank_points;
                status.live_rp_delta = actual.rp_delta;
                status.live_ranked_captured = true;
                status.refresh_overlay_prompts();
            }
        }
    });
    (tx, join)
}

#[cfg(any(windows, test))]
fn bind_session_pid(s: &Shared, pid: u32) {
    let mut guard = s.lock().unwrap();
    if guard.session_account_pid != Some(pid) {
        guard.session_start_ms = Some(epoch());
        guard.identity_confirmed = false;
        guard.identity_vote = None;
        guard.session_account_name = None;
        guard.account_candidate = None;
        guard.session_account_quality = 0;
        guard.session_match_ids.clear();
        guard.lobby_rp.reset();
        guard.lobby_save_in_progress = false;
        guard.status.live_player_name = None;
        clear_live_lobby(&mut guard.status);
    }
    guard.session_account_pid = Some(pid);
}

#[cfg(any(windows, test))]
#[derive(Default)]
struct TailBatch {
    owner_generation: Option<u64>,
    readers: Vec<thread::JoinHandle<()>>,
    generation: u64,
    channel: Option<(
        std::sync::mpsc::Sender<TailResult>,
        std::sync::mpsc::Receiver<TailResult>,
    )>,
}
#[cfg(any(windows, test))]
impl TailBatch {
    fn open(&mut self) -> (u64, std::sync::mpsc::Sender<TailResult>) {
        self.generation += 1;
        (
            self.generation,
            self.channel
                .get_or_insert_with(std::sync::mpsc::channel)
                .0
                .clone(),
        )
    }
    fn finish(
        self,
        id: &str,
        save_deadline: Instant,
    ) -> (Option<apex_vision::summary_ocr::SummaryStats>, bool) {
        let Some((tx, rx)) = self.channel else {
            return (None, false);
        };
        drop(tx);
        let deadline = save_deadline.min(Instant::now() + Duration::from_secs(6));
        let joined = crate::live_analyzer::finish_workers(self.readers, deadline);
        let mut best = None;
        let mut completed = std::collections::HashSet::new();
        loop {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok((key, g, stats))
                    if key == id
                        && g > 0
                        && g <= self.generation
                        && completed.insert(g)
                        && (stats.rp_delta.is_some()
                            || stats.rank_points.is_some()
                            || stats.rank_tier.is_some()) =>
                {
                    let priority = (stats.rp_verified, g);
                    if best.as_ref().is_none_or(|(p, _)| priority > *p) {
                        best = Some((priority, stats));
                    }
                }
                Ok(_) => (),
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return (
                        best.map(|(_, s)| s),
                        !joined || completed.len() as u64 != self.generation,
                    );
                }
                Err(_) => {
                    eprintln!("ranked drain timeout {id}");
                    return (best.map(|(_, s)| s), true);
                }
            }
        }
    }
}
#[cfg(any(windows, test))]
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RecordingEnd {
    #[default]
    Normal,
    Interrupted,
    NoSamples,
    FinalizeFailed,
    Pending,
}
#[cfg(any(windows, test))]
#[derive(Debug)]
pub(crate) struct NoSamples;
#[cfg(any(windows, test))]
impl std::fmt::Display for NoSamples {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("no video samples")
    }
}
#[cfg(any(windows, test))]
impl std::error::Error for NoSamples {}
#[cfg(any(windows, test))]
fn recording_end(finalized: &Result<()>, interrupted: bool) -> RecordingEnd {
    match finalized {
        Err(e) if e.is::<NoSamples>() => RecordingEnd::NoSamples,
        Err(_) => RecordingEnd::FinalizeFailed,
        Ok(_) if interrupted => RecordingEnd::Interrupted,
        _ => RecordingEnd::Normal,
    }
}
#[cfg(any(windows, test))]
pub(crate) fn requires_new_writer(_resize: Option<(u32, u32)>, device_changed: bool) -> bool {
    device_changed
}
#[cfg(any(windows, test))]
struct SaveJob {
    outcome: RecordingEnd,
    tails: TailBatch,
    marker_count: usize,
    confirmed_hud: bool,
    engine: Option<crate::live_analyzer::LiveMatchAnalyzer>,
    path: PathBuf,
    end: i64,
    saved: std::sync::mpsc::SyncSender<bool>,
}

#[cfg(any(windows, test))]
struct SaveQueue {
    shared: Shared,
    tx: std::sync::mpsc::SyncSender<(Instant, SaveJob)>,
    depth: Arc<std::sync::atomic::AtomicUsize>,
}
#[cfg(any(windows, test))]
impl SaveQueue {
    fn send(&self, mut job: SaveJob) -> Result<()> {
        if let Some(engine) = job.engine.as_mut() {
            if engine.deferred() && job.outcome == RecordingEnd::Normal {
                job.outcome = RecordingEnd::Pending;
            }
            engine.seal();
        }
        let depth = self.depth.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        // The sole producer leaves the pump on overload. Reserve space for
        // the rollover and EOF while the save worker retains every handle.
        if depth > 10 && job.outcome == RecordingEnd::Normal {
            job.outcome = RecordingEnd::Pending;
        }
        self.shared
            .lock()
            .unwrap()
            .pending_saves
            .push(job.path.clone());
        self.tx
            .send((Instant::now(), job))
            .map_err(|_| anyhow::anyhow!("save worker stopped"))?;
        ensure!(
            depth <= 10,
            "save queue saturated; recordings retained for review"
        );
        Ok(())
    }
}
#[cfg(any(windows, test))]
fn start_save_worker(c: &RecorderConfig, s: &Shared) -> (SaveQueue, thread::JoinHandle<()>) {
    let (tx, rx) = std::sync::mpsc::sync_channel(14);
    let depth = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let queue = SaveQueue {
        shared: s.clone(),
        tx,
        depth: depth.clone(),
    };
    let c = c.clone();
    let s = s.clone();
    let owner_pid = s.lock().unwrap().session_account_pid;
    let worker = thread::spawn(move || {
        for (queued, mut job) in rx {
            if queued.elapsed() > Duration::from_secs(5) {
                eprintln!("save backlog {:?}", queued.elapsed());
            }
            let complete = job
                .engine
                .as_mut()
                .is_some_and(|engine| engine.finish_until(queued + Duration::from_secs(12)));
            let owner_generation = job.tails.owner_generation;
            let (tail, uncertain) = job.tails.finish(
                job.path
                    .file_stem()
                    .and_then(|v| v.to_str())
                    .unwrap_or_default(),
                queued + Duration::from_secs(12),
            );
            if let Some(engine) = job.engine.as_mut() {
                engine.tail_result = tail;
            }
            if (!complete || uncertain) && job.outcome == RecordingEnd::Normal {
                job.outcome = RecordingEnd::Pending;
            }
            let saved = if job.outcome == RecordingEnd::NoSamples || !job.path.is_file() {
                let mut guard = s.lock().unwrap();
                guard
                    .status
                    .save_failures
                    .insert(job.path.clone(), "无视频样本或文件".into());
                if owner_pid == guard.session_account_pid
                    && owner_generation.is_none_or(|g| g == guard.lobby_rp.generation)
                {
                    guard.status.last_live_error =
                        Some(format!("无视频样本或文件: {}", job.path.display()));
                    guard.lobby_save_in_progress = false;
                    guard.lobby_rp.invalidate();
                    guard.session_start_ms = Some(job.end);
                }
                false
            } else {
                persist_recording(
                    job.engine,
                    &c,
                    &s,
                    &job.path,
                    job.end,
                    job.marker_count,
                    job.confirmed_hud,
                    job.outcome,
                    Some((owner_pid, owner_generation)),
                )
                .is_some()
                    && job.outcome == RecordingEnd::Normal
            };
            s.lock().unwrap().pending_saves.retain(|p| *p != job.path);
            depth.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            let _ = job.saved.send(saved);
        }
    });
    (queue, worker)
}

#[cfg(any(windows, test))]
fn remove_discarded_recording(path: &std::path::Path) -> Result<()> {
    for file in [path.to_path_buf(), path.with_extension("bookmarks.json")] {
        match fs::remove_file(&file) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).context(format!("清理无效录像失败: {}", file.display()));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
fn persist(
    engine: Option<crate::live_analyzer::LiveMatchAnalyzer>,
    c: &RecorderConfig,
    s: &Shared,
    path: &std::path::Path,
    end: i64,
) -> Option<String> {
    persist_evidence(engine, c, s, path, end, 0, false)
}
#[cfg(test)]
fn persist_evidence(
    engine: Option<crate::live_analyzer::LiveMatchAnalyzer>,
    c: &RecorderConfig,
    s: &Shared,
    path: &std::path::Path,
    end: i64,
    marker_count: usize,
    confirmed_hud: bool,
) -> Option<String> {
    persist_recording(
        engine,
        c,
        s,
        path,
        end,
        marker_count,
        confirmed_hud,
        RecordingEnd::Normal,
        None,
    )
}
#[cfg(any(windows, test))]
fn persist_recording(
    engine: Option<crate::live_analyzer::LiveMatchAnalyzer>,
    c: &RecorderConfig,
    s: &Shared,
    path: &std::path::Path,
    end: i64,
    marker_count: usize,
    confirmed_hud: bool,
    mut outcome: RecordingEnd,
    owner: Option<(Option<u32>, Option<u64>)>,
) -> Option<String> {
    let (session_account_name, session_account_quality, session_match_ids) = {
        let guard = s.lock().unwrap();
        (
            guard.session_account_name.clone(),
            guard.session_account_quality,
            guard.session_match_ids.clone(),
        )
    };

    let mut confirmed = false;
    let mut stale = false;
    let mut generation = 0;
    let result = engine
        .context("实时分析器不可用")
        .and_then(|engine| engine.finalize_with_snapshot(path, end, None))
        .and_then(|mut snapshot| {
            ensure!(outcome != RecordingEnd::NoSamples, "no video samples");
            if snapshot.incomplete && outcome == RecordingEnd::Normal {
                outcome = RecordingEnd::Pending;
            }

            if outcome != RecordingEnd::Normal {
                snapshot.review.game.status = match outcome {
                    RecordingEnd::Interrupted => "interrupted",
                    RecordingEnd::FinalizeFailed => "finalize_failed",
                    _ => "pending_analysis",
                }
                .into();
                snapshot.review.game.needs_review = true;
                snapshot.review.game.review_note = Some("录制或分析未完整结束，请核对录像".into());
            }
            let mut guard = s.lock().unwrap();
            let name = &mut snapshot.review.game.account_name;
            let same_session = owner.is_none_or(|(pid, _)| pid == guard.session_account_pid);
            stale = !same_session
                || owner
                    .and_then(|(_, g)| g)
                    .is_some_and(|g| g != guard.lobby_rp.generation)
                || guard.status.output.as_deref().is_some_and(|p| p != path)
                || guard
                    .lobby_rp
                    .active
                    .as_deref()
                    .is_some_and(|id| Some(id) != path.file_stem().and_then(|s| s.to_str()));
            // begin advances lobby ownership, but ordered saves still vote within this PID.
            if outcome == RecordingEnd::Normal && same_session && !name.is_empty() {
                confirmed = guard
                    .identity_vote
                    .as_ref()
                    .is_some_and(|(v, id)| v == name && id != &snapshot.review.game.id);
                guard.identity_vote = Some((name.clone(), snapshot.review.game.id.clone()));
            }
            if outcome == RecordingEnd::Normal
                && same_session
                && let Some(old) = &session_account_name
            {
                if name.is_empty() {
                    if guard.account_candidate.is_none() {
                        name.clone_from(old);
                        snapshot.account_quality = session_account_quality;
                    }
                } else if old == name {
                    if !stale {
                        guard.account_candidate = None;
                    }
                    snapshot.account_quality =
                        snapshot.account_quality.max(session_account_quality);
                } else {
                    if !stale {
                        guard.lobby_rp.invalidate();
                        guard.session_start_ms = Some(end);
                        guard.account_candidate = (!confirmed).then(|| name.clone());
                    }
                    if !confirmed {
                        if guard.identity_confirmed {
                            name.clone_from(old);
                        } else {
                            name.clear();
                        }
                        snapshot.account_quality = session_account_quality;
                    }
                }
            }
            generation = guard.lobby_rp.generation;
            let conflict = !same_session || (!stale && guard.account_candidate.is_some());
            if !conflict {
                snapshot.review.game.session_start_ms = guard.session_start_ms;
            }
            drop(guard);
            if outcome == RecordingEnd::Normal
                && marker_count == 0
                && !confirmed_hud
                && crate::live_analyzer::should_discard_short_empty_recording(
                    c.mode == RecordingMode::PerMatch,
                    end.saturating_sub(snapshot.review.game.started_at),
                    &snapshot.review,
                    snapshot.summary_captured,
                )
            {
                remove_discarded_recording(path)?;
                return Ok(None);
            }
            if let Err(error) = crate::live_analyzer::save_finalized_review(
                &mut snapshot.review,
                snapshot.review_image.as_ref(),
                &c.db_path,
            ) {
                s.lock()
                    .unwrap()
                    .retries
                    .insert(path.to_owned(), (c.db_path.clone(), snapshot.review));
                return Err(error);
            }
            if !conflict
                && confirmed
                && !snapshot.review.game.account_name.is_empty()
                && !session_match_ids.is_empty()
            {
                apex_store::Store::open(&c.db_path)?.backfill_session_account(
                    &session_match_ids,
                    &snapshot.review.game.account_name,
                )?;
            }
            Ok(Some(snapshot))
        });
    let mut guard = s.lock().unwrap();
    let guard = &mut *guard;
    let status = &mut guard.status;
    match result {
        Ok(Some(snapshot)) => {
            let account_quality = snapshot.account_quality;
            let review = snapshot.review;
            let account_name = review.game.account_name.clone();
            if outcome != RecordingEnd::Normal {
                if !stale && guard.lobby_rp.generation == generation {
                    guard.lobby_save_in_progress = false;
                    guard.lobby_rp.invalidate();
                    guard.session_start_ms = Some(end);
                    status.last_live_error = Some(match review.game.status.as_str() {
                        "pending_analysis" => "录像分析待补齐，原片已保留".into(),
                        "interrupted" => "录像中断，原片待核对".into(),
                        "finalize_failed" => "录像封装失败，请检查原片".into(),
                        _ => "录像待核对，请检查原片".into(),
                    });
                    status.analysis = "录像待核对".into();
                }
                return None;
            }
            if owner.is_some_and(|(pid, _)| pid != guard.session_account_pid) {
                return Some(review.game.id);
            }
            if !account_name.is_empty() {
                guard.identity_confirmed |= confirmed;
                guard.session_account_name = Some(account_name.clone());
                guard.session_account_quality = account_quality;
            }
            guard.session_match_ids.push(review.game.id.clone());
            status.saved_matches_count += 1;
            status.last_saved_match_id = Some(review.game.id.clone());
            status.last_saved_account_name = Some(account_name.clone());
            // The sink path is the recording generation, independent of the DB id.
            if stale
                || guard.lobby_rp.generation != generation
                || status
                    .output
                    .as_deref()
                    .is_some_and(|current| current != path)
            {
                return Some(review.game.id);
            }
            guard.lobby_rp.saved(
                review.game.id.clone(),
                account_name,
                end,
                snapshot.review_image,
            );
            guard.lobby_save_in_progress = false;
            if !review.game.account_name.is_empty() {
                status.live_player_name = Some(review.game.account_name.clone());
            }
            if review.game.legend != "未知传奇" && status.live_legend.is_none() {
                status.live_legend = Some(review.game.legend);
            }
            if review.game.map_name != "未知地图" && status.live_map_name.is_none() {
                status.live_map_name = Some(review.game.map_name.clone());
                status.live_map = Some(review.game.map_name);
            }
            status.live_rings_count = status.live_rings_count.max(review.ring_zones.len() as u32);
            status.live_summary_captured |= snapshot.summary_captured;
            let mut parts = vec![];
            if let Some(stats) = review.stats {
                if let Some(v) = stats.placement {
                    status.live_placement = Some(v);
                    parts.push(format!("第 {v} 名"))
                }
                if let Some(v) = stats.kills {
                    status.live_kills = v;
                    parts.push(format!("{v} 杀"))
                }
                if let Some(v) = stats.assists {
                    status.live_assists = v;
                }
                if let Some(v) = stats.participations.and_then(|v| u32::try_from(v).ok()) {
                    status.live_participations = v;
                }
                if let Some(v) = stats.damage {
                    if let Ok(dmg) = u32::try_from(v) {
                        status.live_damage = dmg;
                    }
                    parts.push(format!("{v} 伤害"))
                }
                if let Some(tier) = stats.rank_tier {
                    status.live_rank_tier = Some(tier.clone());
                    status.rank_tier = Some(tier);
                }
                if let Some(pts) = stats.rank_points {
                    status.rank_points = Some(pts);
                }
                if let Some(v) = stats.rp_delta {
                    status.live_rp_delta = Some(v);
                    parts.push(format!("{v:+} RP"))
                }
                if stats.rp_delta.is_some() || stats.rank_points.is_some() {
                    status.live_ranked_captured = true;
                }
            }
            status.last_live_error = None;
            status.analysis = "复盘已就绪".into();
            status.toast("analysis_ready", "复盘已就绪", parts.join(" · "));
            status.refresh_overlay_prompts();
            status.last_saved_match_id.clone()
        }
        Ok(None) => {
            eprintln!("已忽略短暂非对局画面并清理录像: {}", path.display());
            if stale
                || owner.is_some_and(|(pid, g)| {
                    pid != guard.session_account_pid
                        || g.is_some_and(|v| v != guard.lobby_rp.generation)
                })
                || status.output.as_deref().is_some_and(|p| p != path)
            {
                return None;
            }
            guard.lobby_save_in_progress = false;
            guard.lobby_rp.invalidate();
            guard.session_start_ms = Some(end);
            guard.lobby_rp.active = None;
            guard.lobby_rp.pending_match = None;
            guard.lobby_rp.image = None;
            guard.lobby_rp.after_ms = end;
            status.output = None;
            status.last_live_error = None;
            status.analysis = "已忽略短暂非对局画面".into();
            status.toast(
                "auto_discarded",
                "已忽略非对局画面",
                "自动录制不足 45 秒且未识别到对局信息，已清理临时录像".into(),
            );
            status.refresh_overlay_prompts();
            None
        }
        Err(e) => {
            status
                .save_failures
                .insert(path.to_owned(), format!("{e:#}"));
            if stale
                || owner.is_some_and(|(pid, g)| {
                    pid != guard.session_account_pid
                        || g.is_some_and(|v| v != guard.lobby_rp.generation)
                })
                || status.output.as_deref().is_some_and(|p| p != path)
            {
                return None;
            }
            guard.lobby_save_in_progress = false;
            guard.lobby_rp.invalidate();
            guard.session_start_ms = Some(end);
            status.last_live_error = Some(format!("{e:#}"));
            status.analysis = "保存失败".into();
            status.toast("error", "复盘保存失败", e.to_string());
            status.refresh_overlay_prompts();
            None
        }
    }
}
#[cfg(any(windows, test))]
fn update_live_counts(s: &Shared, c: crate::live_analyzer::Counts) {
    let mut guard = s.lock().unwrap();
    let guard = &mut *guard;
    let status = &mut guard.status;
    if c.kills > status.live_kills {
        status.toast("kill", "击杀", format!("本局 {} 杀", c.kills))
    } else if c.knocks > status.live_knocks {
        status.toast("knock", "击倒", format!("本局 {} 次", c.knocks))
    }
    if let Some(name) = guard.lobby_rp.owner.clone().filter(|n| !n.is_empty()) {
        status.live_player_name = Some(name);
    } else if let Some(name) = c
        .player_name
        .map(|name| name.trim().to_owned())
        .filter(|name| {
            crate::live_analyzer::account_name_score(
                name,
                crate::live_analyzer::AccountNameSource::LegendSelect,
            )
            .is_some()
        })
    {
        status.live_player_name = Some(name);
    }
    if let Some(legend) = c.legend {
        status.live_legend = Some(legend);
    }
    if let Some(tier) = &c.rank_tier {
        status.live_rank_tier = Some(tier.clone());
    }
    status.map_scans = c.map_scans;
    if let Some(map) = c.map {
        status.live_map = Some(map.clone());
        status.live_map_name = Some(map);
    }
    status.live_rings_count = c.rings_count;
    status.live_ring_round = c.ring_round;
    status.live_ring_source = c.ring_source;
    status.live_ring_confidence = c.ring_confidence;
    status.live_hud_ring_round = c.hud_ring_round;
    status.live_spectating = c.spectating;
    status.live_player_alive = c.player_alive;
    status.rank_tier = c.rank_tier;
    status.rank_points = c.rank_points;
    status.live_kills = c.kills;
    status.live_knocks = c.knocks;
    status.live_assists = c.assists;
    status.live_participations = c.participations;
    status.live_damage = c.damage;
    status.live_deaths = c.deaths;
    status.live_summary_detected = c.summary;
    status.live_summary_captured |= c.summary_captured;
    status.live_ranked_captured |= c.ranked_captured;
    if c.placement.is_some() {
        status.live_placement = c.placement;
    }
    if c.rp_delta.is_some() {
        status.live_rp_delta = c.rp_delta;
    }
    status.refresh_overlay_prompts();
}
#[cfg(windows)]
fn pump(live: &mut windows::LiveCapture, s: &Shared) -> Result<()> {
    live.pump(Duration::from_millis(15))?;
    if let Some(c) = live.counts() {
        update_live_counts(s, c);
    }
    let watching = live.ranked_watching();
    let metrics = live.metrics();
    if metrics.is_some() || s.lock().unwrap().status.live_ranked_watching != watching {
        let mut i = s.lock().unwrap();
        if let Some((fps, drops)) = metrics {
            i.status.audio_status = live.audio_status();
            i.status.actual_fps = fps;
            i.status.dropped_frames += drops;
        }
        if let Some(start) = i.start {
            i.status.live_match_elapsed_secs = start.elapsed().as_secs();
        }
        i.status.live_ranked_watching = watching;
        i.status.refresh_overlay_prompts();
    }
    Ok(())
}

#[test]
fn auto_match_toasts() -> Result<()> {
    use apex_events::SceneFrame;
    let d = tempfile::tempdir()?;
    let config = RecorderConfig {
        db_path: d.path().join("review.sqlite"),
        output_dir: d.path().into(),
        ..Default::default()
    };
    let shared = Shared::default();
    let path = d.path().join("frames");
    fs::create_dir(&path)?;
    image::RgbImage::new(640, 360).save(path.join("000.png"))?;
    let mut session = Session::new(
        FileSink([path.clone()].into()),
        10000,
        queue(&config, &shared),
    )?;
    session.feed(0, &SceneFrame::new("lobby"), None)?;
    assert_eq!(session.state(), State::Idle);
    session.feed(1000, &SceneFrame::new("pre_match"), None)?;
    assert_eq!(session.state(), State::Countdown);
    session.feed(2000, &SceneFrame::new("in_match_hud"), None)?;
    assert_eq!(session.state(), State::InMatch);
    begin(&shared, path, Instant::now());
    let event = || shared.lock().unwrap().status.last_event.clone().unwrap();
    assert_eq!(event().kind, "match_started");
    let mut summary = SceneFrame::new("other");
    summary.match_context = true;
    let snapshot = d.path().join("summary.png");
    image::GrayImage::new(640, 360).save(&snapshot)?;
    session.feed(3000, &summary, Some(snapshot.clone()))?;
    for t in 4..6 {
        session.feed(t * 1000, &SceneFrame::new("lobby"), None)?;
    }
    let status = shared.clone();
    session.before_enqueue = Some(Box::new(move |job| {
        assert_eq!(job.summary.as_ref(), Some(&snapshot));
        markers(&status, &job.path, 2000)?;
        assert_eq!(
            status
                .lock()
                .unwrap()
                .status
                .last_event
                .as_ref()
                .unwrap()
                .kind,
            "match_ended"
        );
        Ok(())
    }));
    session
        .feed(6000, &SceneFrame::new("lobby"), None)?
        .unwrap();

    assert_eq!(session.state(), State::Idle);

    let deadline = Instant::now() + Duration::from_secs(30);
    while event().kind != "analysis_ready" {
        assert!(Instant::now() < deadline, "{}", event().detail);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(event().seq, 4);
    let id = event().detail;
    assert_eq!(
        shared
            .lock()
            .unwrap()
            .status
            .queue_status
            .last_analyzed_match_id
            .as_ref(),
        Some(&id)
    );
    assert!(
        apex_store::Store::open(config.db_path)?
            .review(&id)?
            .is_some()
    );
    Ok(())
}

#[test]
fn continuous_live_matches_update_counts_finalize_and_persist() -> Result<()> {
    use apex_events::SceneFrame;
    let d = tempfile::tempdir()?;
    let config = RecorderConfig {
        db_path: d.path().join("review.sqlite"),
        output_dir: d.path().into(),
        auto_analyze: false,
        ..Default::default()
    };
    let shared = Shared::default();
    let first = d.path().join("first.mp4");
    let second = d.path().join("second.mp4");
    let (queue, _events) = Queue::spawn(config.clone());
    let mut session = Session::new(
        FileSink([first.clone(), second.clone()].into()),
        10000,
        queue,
    )?;
    session.auto_analyze = false;
    let mut summary = SceneFrame::new("summary");
    summary.match_context = true;

    session.feed(0, &SceneFrame::new("in_match_hud"), None)?;
    let engine = crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(10000);
    let skull = image::load_from_memory(include_bytes!("../../../templates/apex/icons/skull.png"))?
        .to_rgb8();
    let mut frame = image::RgbImage::new(1920, 1080);
    image::imageops::replace(&mut frame, &skull, 800, 760);
    engine.push(0, frame.clone(), false)?;
    engine.push(250, frame, false)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(counts) = engine.counts().filter(|c| c.kills == 1) {
            update_live_counts(&shared, counts);
            break;
        }
        assert!(Instant::now() < deadline, "live kill was not recognized");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(shared.lock().unwrap().status.live_kills, 1);
    session.feed(1000, &summary, None)?;
    for t in 2..4 {
        session.feed(t * 1000, &SceneFrame::new("lobby"), None)?;
    }
    let first_job = session
        .feed(4000, &SceneFrame::new("lobby"), None)?
        .unwrap();
    assert_eq!(first_job.path, first);
    persist(
        Some(engine),
        &config,
        &shared,
        &first_job.path,
        first_job.ended_at,
    );

    for t in 5..=8 {
        session.feed(t * 1000, &SceneFrame::new("in_match_hud"), None)?;
    }
    session.feed(9000, &summary, None)?;
    let second_job = (10..=12)
        .find_map(|t| {
            session
                .feed(t * 1000, &SceneFrame::new("lobby"), None)
                .transpose()
        })
        .transpose()?
        .expect("second match finalizes in the lobby");
    assert_eq!(second_job.path, second);
    let second_engine = crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(second_job.started_at);
    let mut frame = image::RgbImage::new(1920, 1080);
    image::imageops::replace(&mut frame, &skull, 800, 760);
    second_engine.push(0, frame.clone(), false)?;
    second_engine.push(250, frame, false)?;
    persist(
        Some(second_engine),
        &config,
        &shared,
        &second_job.path,
        second_job.ended_at,
    );

    let mut store = apex_store::Store::open(&config.db_path)?;
    let saved = store.list(apex_store::Filter::default())?;
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].id, "apex-15000");
    assert_eq!(saved[1].id, "apex-10000");
    assert_eq!(saved[0].ended_at, Some(20000));
    assert_eq!(saved[1].ended_at, Some(12000));
    assert_eq!(
        store.review("apex-10000")?.unwrap().stats.unwrap().kills,
        Some(1)
    );
    // Ranked OCR can finish after the new Legend Select has started; its save
    // worker still owns the completed match id.
    struct Ranked;
    impl apex_vision::summary_ocr::OcrBackend for Ranked {
        fn read(&self, image: &image::GrayImage) -> std::io::Result<String> {
            Ok(match image.get_pixel(0, 0)[0] {
                20 => "小队排名 第12 造成伤害 664 排位",
                21 => "Gold III -20 RP Total RP 429",
                _ => "Gold III -38 RP Total RP 429",
            }
            .into())
        }
    }
    let tx = ranked_worker(
        "apex-15000".into(),
        config.db_path.clone(),
        shared.clone(),
        Ranked,
        None,
        Default::default(),
        Default::default(),
    );
    for (t, v) in [(0, 20), (500, 21), (1000, 22), (1500, 22)] {
        tx.send((
            t,
            Box::new(move || Ok(image::RgbImage::from_pixel(640, 360, image::Rgb([v; 3])))),
        ))
        .unwrap();
    }
    drop(tx);
    let deadline = Instant::now() + Duration::from_secs(5);
    while shared.lock().unwrap().status.ranked_revision < 2 {
        assert!(Instant::now() < deadline, "ranked observer timed out");
        thread::sleep(Duration::from_millis(10));
    }
    let stats = store.stats("apex-15000")?.unwrap();
    assert_eq!(
        (
            stats.rank_tier.as_deref(),
            stats.rank_points,
            stats.rp_delta
        ),
        (Some("Gold III"), None, Some(-38))
    );
    assert_eq!(store.stats("apex-10000")?.unwrap().rp_delta, None);
    let status = &shared.lock().unwrap().status;
    assert_eq!(status.saved_matches_count, 2);
    assert_eq!(status.last_saved_match_id.as_deref(), Some("apex-15000"));
    assert_eq!(status.last_live_error, None);
    Ok(())
}

#[test]
fn three_consecutive_matches_requeue_inherit_account_and_save_immediately() -> Result<()> {
    use apex_events::SceneFrame;
    let d = tempfile::tempdir()?;
    let config = RecorderConfig {
        db_path: d.path().join("review.sqlite"),
        output_dir: d.path().into(),
        auto_analyze: false,
        ..Default::default()
    };
    let shared = Shared::default();
    let paths = ["first.mp4", "second.mp4", "third.mp4"].map(|name| d.path().join(name));
    let mut session = Session::live(FileSink(paths.clone().into()), 10000)?;
    session.auto_analyze = false;
    let (save_tx, save_worker) = start_save_worker(&config, &shared);
    let save = |job: &CompletedRecording,
                engine: crate::live_analyzer::LiveMatchAnalyzer|
     -> Result<std::sync::mpsc::Receiver<bool>> {
        let (saved_tx, saved_rx) = std::sync::mpsc::sync_channel(1);
        fs::write(&job.path, b"fixture")?;
        save_tx
            .send(SaveJob {
                outcome: RecordingEnd::Normal,
                tails: Default::default(),
                marker_count: job.bookmarks.len(),
                confirmed_hud: job.confirmed_hud,
                engine: Some(engine),
                path: job.path.clone(),
                end: job.started_at + 45_000,
                saved: saved_tx,
            })
            .map_err(|_| anyhow::anyhow!("save worker stopped"))?;
        Ok(saved_rx)
    };
    let select = SceneFrame::legend_select();
    let hud = SceneFrame::new("in_match_hud");
    let lobby = SceneFrame::new("lobby");
    let mut summary = SceneFrame::new("summary");
    summary.match_context = true;

    session.feed(0, &select, None)?;
    session.feed(1000, &hud, None)?;
    session.feed(10000, &summary, None)?;
    let first = session
        .feed(11000, &select, None)?
        .expect("new Legend Select finalizes the first match");
    let first_engine =
        crate::live_analyzer::LiveMatchAnalyzer::spawn_named(first.started_at, "MisakaMikoto6606");
    let first_saved = save(&first, first_engine)?;
    assert_eq!(session.state(), State::InMatch);

    ensure!(first_saved.recv()?, "first match did not save");
    assert_eq!(shared.lock().unwrap().status.saved_matches_count, 1);
    session.feed(12000, &hud, None)?;
    session.feed(20000, &summary, None)?;
    let second = (21..=28)
        .find_map(|t| session.feed(t * 1000, &lobby, None).transpose())
        .transpose()?
        .expect("second match finalizes after returning to lobby");
    let second_saved = save(
        &second,
        crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(second.started_at),
    )?;
    assert_eq!(session.state(), State::Idle);

    session.feed(29000, &select, None)?;
    assert_eq!(session.state(), State::InMatch);
    ensure!(second_saved.recv()?, "second match did not save");
    assert_eq!(shared.lock().unwrap().status.saved_matches_count, 2);
    session.feed(40000, &summary, None)?;
    let third = (41..=48)
        .find_map(|t| session.feed(t * 1000, &lobby, None).transpose())
        .transpose()?
        .expect("third match finalizes after returning to lobby");
    let third_saved = save(
        &third,
        crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(third.started_at),
    )?;
    ensure!(third_saved.recv()?, "third match did not save");
    drop(save_tx);
    save_worker
        .join()
        .map_err(|_| anyhow::anyhow!("save worker crashed"))?;

    let status = shared.lock().unwrap().status.clone();
    assert_eq!(status.saved_matches_count, 3);
    assert_eq!(status.last_saved_match_id.as_deref(), Some("apex-39000"));
    drop(status);
    let saved = apex_store::Store::open(&config.db_path)?.list(apex_store::Filter::default())?;
    assert_eq!(saved.len(), 3);
    assert_eq!(
        saved.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["apex-39000", "apex-21000", "apex-10000"]
    );
    assert!(saved.iter().all(|m| m.account_name == "MisakaMikoto6606"));
    assert_eq!(paths[0], first.path);
    assert_eq!(paths[1], second.path);
    assert_eq!(paths[2], third.path);
    Ok(())
}

#[test]
fn pid_bound_account_lock_rejects_garbled_ocr_and_separates_game_launches() -> Result<()> {
    let d = tempfile::tempdir()?;
    let config = RecorderConfig {
        db_path: d.path().join("review.sqlite"),
        output_dir: d.path().into(),
        auto_analyze: false,
        ..Default::default()
    };
    let shared = Shared::default();
    bind_session_pid(&shared, 100);
    for index in 0..4 {
        let start = 10000 + index * 10000;
        let engine = match index {
            0 => crate::live_analyzer::LiveMatchAnalyzer::spawn_named(start, "MisakaMikoto6606"),
            1 => crate::live_analyzer::LiveMatchAnalyzer::spawn_summary_named(
                start,
                "MisakaMoto86口6",
            ),
            2 => crate::live_analyzer::LiveMatchAnalyzer::spawn_named(start, "MisakaMoto86口6"),
            _ => crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(start),
        };
        persist(
            Some(engine),
            &config,
            &shared,
            &d.path().join(format!("match-{index}.mp4")),
            start + 45_000,
        );
        let guard = shared.lock().unwrap();
        assert_eq!(
            guard.session_account_name.as_deref(),
            Some("MisakaMikoto6606")
        );
        assert_eq!(guard.session_account_pid, Some(100));
        assert_eq!(
            guard.status.last_saved_account_name.as_deref(),
            Some("MisakaMikoto6606")
        );
    }
    let mut store = apex_store::Store::open(&config.db_path)?;
    let first_launch = store.list(apex_store::Filter::default())?;
    assert_eq!(first_launch.len(), 4);
    assert!(
        first_launch
            .iter()
            .all(|game| game.account_name == "MisakaMikoto6606")
    );

    bind_session_pid(&shared, 200);
    assert_eq!(shared.lock().unwrap().session_account_name, None);
    persist(
        Some(
            crate::live_analyzer::LiveMatchAnalyzer::spawn_summary_named(50000, "MisakaMikoto008"),
        ),
        &config,
        &shared,
        &d.path().join("new-pid.mp4"),
        95_000,
    );
    assert_eq!(
        shared.lock().unwrap().session_account_name.as_deref(),
        Some("MisakaMikoto008")
    );
    assert_eq!(
        store.review("apex-50000")?.unwrap().game.account_name,
        "MisakaMikoto008"
    );
    Ok(())
}

#[test]
fn summary_account_conflict_preserves_nonempty_pid_matches() -> Result<()> {
    let d = tempfile::tempdir()?;
    let config = RecorderConfig {
        db_path: d.path().join("review.sqlite"),
        ..Default::default()
    };
    let shared = Shared::default();
    bind_session_pid(&shared, 100);
    persist(
        Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_named(
            10000,
            "MisakaMoto86口6",
        )),
        &config,
        &shared,
        std::path::Path::new("garbled.mp4"),
        55_000,
    );
    assert_eq!(shared.lock().unwrap().session_account_name, None);
    persist(
        Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_named(
            20000,
            "MisakaMoto86",
        )),
        &config,
        &shared,
        std::path::Path::new("noisy.mp4"),
        65_000,
    );
    persist(
        Some(
            crate::live_analyzer::LiveMatchAnalyzer::spawn_summary_named(30000, "MisakaMikoto6606"),
        ),
        &config,
        &shared,
        std::path::Path::new("summary.mp4"),
        75_000,
    );
    let mut store = apex_store::Store::open(&config.db_path)?;
    assert_eq!(store.review("apex-10000")?.unwrap().game.account_name, "");
    assert_eq!(store.review("apex-30000")?.unwrap().game.account_name, "");
    for id in ["apex-20000"] {
        assert_eq!(store.review(id)?.unwrap().game.account_name, "MisakaMoto86");
    }

    bind_session_pid(&shared, 200);
    persist(
        Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(40000)),
        &config,
        &shared,
        std::path::Path::new("other-pid.mp4"),
        85_000,
    );
    assert_eq!(store.review("apex-40000")?.unwrap().game.account_name, "");
    Ok(())
}

#[test]
fn short_empty_auto_recording_is_removed_without_saving_history() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = RecorderConfig {
        mode: RecordingMode::PerMatch,
        db_path: dir.path().join("review.db"),
        output_dir: dir.path().into(),
        auto_analyze: false,
        ..Default::default()
    };
    let shared = Shared::default();
    let path = dir.path().join("apex-10000.mp4");
    fs::write(&path, b"temporary")?;
    fs::write(path.with_extension("bookmarks.json"), b"[]")?;
    begin(&shared, path.clone(), Instant::now());
    assert_eq!(
        persist(
            Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(10000)),
            &config,
            &shared,
            &path,
            22000,
        ),
        None
    );
    assert!(!path.exists());
    assert!(!path.with_extension("bookmarks.json").exists());
    assert!(
        apex_store::Store::open(&config.db_path)?
            .list(apex_store::Filter::default())?
            .is_empty()
    );
    assert_eq!(
        apex_store::Store::open(&config.db_path)?
            .hwapex_outbox_summary("", "")?
            .pending_count,
        0
    );
    let guard = shared.lock().unwrap();
    assert_eq!(guard.status.saved_matches_count, 0);
    assert_eq!(guard.status.last_saved_match_id, None);
    assert_eq!(guard.status.output, None);
    assert!(!guard.lobby_save_in_progress);
    assert_eq!(
        guard.status.last_event.as_ref().unwrap().kind,
        "auto_discarded"
    );
    Ok(())
}

#[test]
fn short_empty_manual_recording_is_always_saved() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = RecorderConfig {
        mode: RecordingMode::FullSession,
        db_path: dir.path().join("review.db"),
        auto_analyze: false,
        ..Default::default()
    };
    let shared = Shared::default();
    let path = dir.path().join("manual.mp4");
    fs::write(&path, b"manual")?;
    begin(&shared, path.clone(), Instant::now());
    assert_eq!(
        persist(
            Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(10000)),
            &config,
            &shared,
            &path,
            22000,
        )
        .as_deref(),
        Some("apex-10000")
    );
    assert!(path.exists());
    assert!(
        apex_store::Store::open(&config.db_path)?
            .review("apex-10000")?
            .is_some()
    );
    Ok(())
}

#[test]
fn short_real_fight_is_not_discarded() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = RecorderConfig {
        mode: RecordingMode::PerMatch,
        db_path: dir.path().join("review.db"),
        auto_analyze: false,
        ..Default::default()
    };
    let shared = Shared::default();
    let path = dir.path().join("fight.mp4");
    fs::write(&path, b"fight")?;
    let engine = crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(10000);
    let skull = image::load_from_memory(include_bytes!("../../../templates/apex/icons/skull.png"))?
        .to_rgb8();
    let mut frame = image::RgbImage::new(1920, 1080);
    image::imageops::replace(&mut frame, &skull, 800, 760);
    engine.push(0, frame.clone(), false)?;
    engine.push(250, frame, false)?;
    assert_eq!(
        persist(Some(engine), &config, &shared, &path, 12000).as_deref(),
        Some("apex-10000")
    );
    assert!(path.exists());
    let review = apex_store::Store::open(&config.db_path)?
        .review("apex-10000")?
        .unwrap();
    assert!(!review.combat_events.is_empty());
    Ok(())
}

#[test]
fn missing_live_analyzer_surfaces_a_save_error() -> Result<()> {
    let d = tempfile::tempdir()?;
    let config = RecorderConfig {
        db_path: d.path().join("review.sqlite"),
        ..Default::default()
    };
    let shared = Shared::default();
    persist(None, &config, &shared, &d.path().join("match.mp4"), 1000);
    let status = &shared.lock().unwrap().status;
    assert_eq!(status.saved_matches_count, 0);
    assert!(
        status
            .last_live_error
            .as_deref()
            .is_some_and(|error| error.contains("实时分析器不可用"))
    );
    Ok(())
}

#[test]
fn legend_select_rank_immediately_replaces_previous_live_rank() {
    let shared = Shared::default();
    {
        let mut guard = shared.lock().unwrap();
        guard.status.live_rank_tier = Some("钻石 III".into());
        guard.status.rank_tier = Some("钻石 III".into());
    }
    update_live_counts(
        &shared,
        crate::live_analyzer::Counts {
            rank_tier: Some("钻石 IV".into()),
            ..Default::default()
        },
    );
    let status = &shared.lock().unwrap().status;
    assert_eq!(status.live_rank_tier.as_deref(), Some("钻石 IV"));
    assert_eq!(status.rank_tier.as_deref(), Some("钻石 IV"));
}

#[test]
fn recorder_status_tracks_live_identity_prompts_and_resets_per_match_cleanly() -> Result<()> {
    let d = tempfile::tempdir()?;
    let config = RecorderConfig {
        db_path: d.path().join("review.sqlite"),
        output_dir: d.path().into(),
        ..Default::default()
    };
    let shared = Shared::default();
    shared.lock().unwrap().status.auto = true;

    // 1. Match 1 starts: initial start notice, empty per-match fields.
    begin(&shared, d.path().join("match-1.mp4"), Instant::now());
    {
        let s = &shared.lock().unwrap().status;
        assert_eq!(s.state, "recording");
        assert_eq!(s.live_match_elapsed_secs, 0);
        assert_eq!(s.overlay_notice.as_deref(), Some("🎬 已开始录制新对局"));
        assert_eq!(s.overlay_hint, None);
    }

    // 2. Legend Select / early HUD locks player name, legend, and pre-match rank badge.
    update_live_counts(
        &shared,
        crate::live_analyzer::Counts {
            player_name: Some("MisakaMikoto008".into()),
            legend: Some("动力小子".into()),
            rank_tier: Some("钻石 IV".into()),
            ..Default::default()
        },
    );
    {
        let s = &shared.lock().unwrap().status;
        assert_eq!(s.live_player_name.as_deref(), Some("MisakaMikoto008"));
        assert_eq!(s.live_legend.as_deref(), Some("动力小子"));
        assert_eq!(s.live_rank_tier.as_deref(), Some("钻石 IV"));
        assert_eq!(s.live_map_name, None);
        assert_eq!(s.live_rings_count, 0);
        assert!(!s.live_summary_captured);
        // Pre-match rank badge must not prematurely mark post-match Ranked RP captured.
        assert!(!s.live_ranked_captured);
    }

    // 3. In-match >= 30s with unknown map & 0 rings -> map + ring M-key hint.
    {
        let mut guard = shared.lock().unwrap();
        guard.status.scene_kind = "in_match".into();
        guard.status.live_match_elapsed_secs = 32;
        guard.status.refresh_overlay_prompts();
        assert_eq!(
            guard.status.overlay_hint.as_deref(),
            Some("💡 按一下 M 开大地图，辅助识别地图与毒圈")
        );
    }

    // 4. Map locks ("电涌区"), but the R1 hint is not repeated.
    update_live_counts(
        &shared,
        crate::live_analyzer::Counts {
            map: Some("电涌区".into()),
            kills: 2,
            assists: 1,
            damage: 664,
            ..Default::default()
        },
    );
    {
        let s = &shared.lock().unwrap().status;
        assert_eq!(s.live_map_name.as_deref(), Some("电涌区"));
        assert_eq!(s.overlay_hint, None);
    }

    // 5. Player presses M -> ring 1 captured; hint clears and notice confirms ring 1.
    update_live_counts(
        &shared,
        crate::live_analyzer::Counts {
            map: Some("电涌区".into()),
            rings_count: 1,
            kills: 2,
            assists: 1,
            damage: 664,
            ..Default::default()
        },
    );
    {
        let s = &shared.lock().unwrap().status;
        assert_eq!(s.live_rings_count, 1);
        assert_eq!(s.overlay_hint, None);
        assert_eq!(s.overlay_notice.as_deref(), Some("✓ 已记录第 1 轮毒圈"));
    }

    // 6. Post-match summary scene before card stats captured -> summary pause hint.
    {
        let mut guard = shared.lock().unwrap();
        guard.status.scene_kind = "summary".into();
        guard.status.refresh_overlay_prompts();
        assert_eq!(
            guard.status.overlay_hint.as_deref(),
            Some("💡 停留「总结」页 1 秒，自动记录战绩")
        );
    }

    // 7. Summary card captured & match persisted -> saved confirmation + Ranked observer watching.
    update_live_counts(
        &shared,
        crate::live_analyzer::Counts {
            map: Some("电涌区".into()),
            rings_count: 1,
            kills: 2,
            assists: 1,
            damage: 664,
            placement: Some(12),
            summary: true,
            summary_captured: true,
            ..Default::default()
        },
    );
    {
        let s = &shared.lock().unwrap().status;
        assert!(s.live_summary_captured);
        assert_eq!(s.overlay_hint, None);
        assert_eq!(
            s.overlay_notice.as_deref(),
            Some("✓ 本局战绩已入库（#12 · 2/1 · 664伤）")
        );
    }

    let engine = crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(20000);
    let match1_path = d.path().join("match-1.mp4");
    markers(&shared, &match1_path, 45000)?;
    let match_id = persist(Some(engine), &config, &shared, &match1_path, 65000).unwrap();
    set_ranked_watching(&shared, true);
    {
        let s = &shared.lock().unwrap().status;
        assert_eq!(s.state, "watching");
        assert!(s.live_ranked_watching);
        assert!(!s.live_ranked_captured);
        assert_eq!(
            s.overlay_hint.as_deref(),
            Some("💡 切到「排位」页停留 1 秒，自动记录加减分")
        );
    }

    // 8. Ranked observer captures Ranked page -> live_ranked_captured = true, rank & delta updated.
    struct RankedPage;
    impl apex_vision::summary_ocr::OcrBackend for RankedPage {
        fn read(&self, _: &image::GrayImage) -> std::io::Result<String> {
            Ok("钻石 III +207 RP 总RP 13120".into())
        }
    }
    let tx = ranked_worker(
        match_id,
        config.db_path.clone(),
        shared.clone(),
        RankedPage,
        None,
        Default::default(),
        Default::default(),
    );
    for t in [0, 500] {
        tx.send((
            t,
            Box::new(|| Ok(image::RgbImage::from_pixel(640, 360, image::Rgb([20; 3])))),
        ))
        .unwrap();
    }
    drop(tx);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let done = {
            let s = &shared.lock().unwrap().status;
            s.live_ranked_captured && !s.live_ranked_watching
        };
        if done {
            break;
        }
        assert!(Instant::now() < deadline, "ranked worker did not settle");
        thread::sleep(Duration::from_millis(10));
    }
    {
        let s = &shared.lock().unwrap().status;
        assert!(s.live_ranked_captured);
        assert!(!s.live_ranked_watching);
        assert_eq!(s.live_rank_tier.as_deref(), Some("钻石 III"));
        assert_eq!(s.live_rp_delta, Some(207));
        assert_eq!(s.overlay_hint, None);
        assert_eq!(
            s.overlay_notice.as_deref(),
            Some("✓ 排位已更新（钻石 III · +207 RP）")
        );
        let json = serde_json::to_value(s)?;
        assert_eq!(json["live_player_name"], "MisakaMikoto008");
        assert_eq!(json["live_rank_tier"], "钻石 III");
        assert_eq!(json["live_ranked_captured"], true);
    }

    // 9. Match 2 starts -> per-match fields reset cleanly while player name & rank tier persist.
    begin(&shared, d.path().join("match-2.mp4"), Instant::now());
    {
        let s = &shared.lock().unwrap().status;
        assert_eq!(s.state, "recording");
        assert_eq!(s.live_player_name.as_deref(), Some("MisakaMikoto008"));
        assert_eq!(s.live_rank_tier.as_deref(), Some("钻石 III"));
        assert_eq!(s.live_legend, None);
        assert_eq!(s.live_map_name, None);
        assert_eq!(s.live_rings_count, 0);
        assert_eq!(s.live_match_elapsed_secs, 0);
        assert!(!s.live_summary_captured);
        assert!(!s.live_ranked_captured);
        assert!(!s.live_ranked_watching);
        assert_eq!(s.live_placement, None);
        assert_eq!(s.live_rp_delta, None);
        assert_eq!(s.live_kills, 0);
        assert_eq!(s.live_damage, 0);
    }
    Ok(())
}

#[cfg(test)]
fn lobby_rank(points: i64) -> apex_vision::lobby::LobbyRank {
    apex_vision::lobby::LobbyRank {
        rank_tier: apex_rank::tier_for_points(points, apex_rank::Language::English).unwrap(),
        rank_points: points,
    }
}

#[test]
fn lobby_differential_backfills_missing_post_match_rp() -> Result<()> {
    let mut store = apex_store::Store::open(":memory:")?;
    store.save(&apex_store::Review {
        game: apex_store::Match {
            id: "match".into(),
            status: "complete".into(),
            ..Default::default()
        },
        stats: Some(apex_store::Stats::default()),
        ..Default::default()
    })?;
    let mut tracker = LobbyRpTracker::default();
    assert!(tracker.observe(lobby_rank(10000)).is_none());
    tracker.pending_match = Some("match".into());
    let backfill = tracker.observe(lobby_rank(10128)).unwrap();
    assert_eq!((backfill.match_id.as_str(), backfill.diff), ("match", 128));
    assert!(store.apply_lobby_differential(
        &backfill.match_id,
        &backfill.rank.rank_tier,
        backfill.rank.rank_points,
        backfill.diff,
    )?);
    let stats = store.stats("match")?.unwrap();
    assert_eq!(stats.rank_points, Some(10128));
    assert_eq!(stats.rp_delta, Some(128));
    assert_eq!(stats.rank_tier.as_deref(), Some("Platinum II"));
    Ok(())
}

#[test]
fn implausible_lobby_jump_breaks_the_baseline() {
    let mut tracker = LobbyRpTracker::default();
    tracker.observe(lobby_rank(10000));
    tracker.pending_match = Some("match".into());
    assert!(tracker.observe(lobby_rank(11500)).is_none());
    assert!(tracker.last.is_none());
    assert_eq!(tracker.pending_match, None);
    tracker.pending_match = Some("next".into());
    assert!(tracker.observe(lobby_rank(11450)).is_none());
}

#[test]
fn lobby_differential_corrects_wildly_different_ocr_delta() -> Result<()> {
    let mut store = apex_store::Store::open(":memory:")?;
    store.save(&apex_store::Review {
        game: apex_store::Match {
            id: "match".into(),
            ..Default::default()
        },
        stats: Some(apex_store::Stats {
            rp_delta: Some(250),
            ..Default::default()
        }),
        ..Default::default()
    })?;
    assert!(store.apply_lobby_differential("match", "Platinum II", 10128, 128)?);
    assert_eq!(store.stats("match")?.unwrap().rp_delta, Some(128));
    let game = store.review("match")?.unwrap().game;
    assert!(game.needs_review);
    assert_eq!(game.review_note.as_deref(), Some("排位分待核对"));
    Ok(())
}

#[test]
fn lobby_baseline_cannot_span_two_games_or_accounts() {
    let mut rp = LobbyRpTracker::default();
    rp.observe(lobby_rank(10000));
    rp.begin("a".into());
    rp.saved("a".into(), "one".into(), 100, None);
    assert!(!rp.accepts(99));
    let mut attempt = rp.clone();
    assert_eq!(attempt.observe(lobby_rank(10010)).unwrap().diff, 10);
    // Dropping an unsuccessful attempt leaves the original pending.
    assert_eq!(rp.pending_match.as_deref(), Some("a"));
    rp.begin("b".into());
    rp.saved("b".into(), "one".into(), 200, None);
    assert!(rp.observe(lobby_rank(10025)).is_none());
    rp.begin("c".into());
    rp.saved("c".into(), "two".into(), 300, None);
    assert!(rp.observe(lobby_rank(10100)).is_none());
}

#[test]
fn late_save_keeps_current_recording_live_fields() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: dir.path().join("rec.db"),
        ..Default::default()
    };
    let shared = Shared::default();
    begin(&shared, "apex-1.mp4".into(), Instant::now());
    begin(&shared, "apex-2.mp4".into(), Instant::now());
    persist(
        Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_named(
            1, "Previous",
        )),
        &cfg,
        &shared,
        std::path::Path::new("apex-1.mp4"),
        45_001,
    );
    let guard = shared.lock().unwrap();
    assert_eq!(guard.status.saved_matches_count, 1);
    assert!(guard.status.live_player_name.is_none());
    assert_eq!(guard.status.analysis, "实时识别中");
    assert_eq!(guard.lobby_rp.active.as_deref(), Some("apex-2"));
    Ok(())
}

#[test]
fn lobby_worker_retries_database_failure_then_attaches_candidate() -> Result<()> {
    struct Panel;
    impl apex_vision::summary_ocr::OcrBackend for Panel {
        fn read(&self, _: &image::GrayImage) -> std::io::Result<String> {
            Ok("Platinum I Total RP 11,450".into())
        }
    }
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("missing/review.db");
    let shared = Shared::default();
    bind_session_pid(&shared, 7);
    {
        let mut guard = shared.lock().unwrap();
        guard.status.match_state = "idle".into();
        guard.lobby_rp.observe(lobby_rank(11400));
        guard.lobby_rp.saved(
            "a".into(),
            "One".into(),
            100,
            Some(image::RgbImage::new(16, 16)),
        );
    }
    let (tx, _join) = lobby_worker(db.clone(), shared.clone(), Panel, 0, Some(7));
    let send = |t| {
        tx.send((t, Box::new(|| Ok(image::RgbImage::new(640, 360)))))
            .unwrap()
    };
    let wait = |done: fn(&Inner) -> bool| {
        let start = Instant::now();
        while !done(&shared.lock().unwrap()) {
            assert!(start.elapsed() < Duration::from_secs(5));
            thread::sleep(Duration::from_millis(10));
        }
    };
    send(500);
    send(1000);
    wait(|s| s.status.last_live_error.is_some());
    assert!(shared.lock().unwrap().lobby_rp.pending_match.is_some());
    fs::create_dir_all(db.parent().unwrap())?;
    let mut store = apex_store::Store::open(&db)?;
    store.save(&apex_store::Review {
        game: apex_store::Match {
            id: "a".into(),
            account_name: "One".into(),
            ..Default::default()
        },
        stats: Some(apex_store::Stats {
            rp_delta: Some(10),
            ..Default::default()
        }),
        ..Default::default()
    })?;
    send(1500);
    wait(|s| s.lobby_rp.pending_match.is_none());
    let row = store.review("a")?.unwrap();
    assert_eq!(row.stats.unwrap().rp_delta, Some(50));
    assert!(row.game.needs_review);
    assert!(PathBuf::from(row.game.review_snapshot_path.unwrap()).is_file());
    let status = shared.lock().unwrap().status.clone();
    assert_eq!(status.live_lobby_rank_tier.as_deref(), Some("Platinum I"));
    assert_eq!(status.live_lobby_rank_points, Some(11450));
    assert_eq!(status.live_lobby_observed_at, Some(1500));
    assert_eq!(status.live_lobby_account_name.as_deref(), Some("One"));
    assert_eq!(store.latest_lobby_rank("One")?, None);
    Ok(())
}

#[test]
fn new_pid_never_falls_back_to_previous_account_for_lobby_history() -> Result<()> {
    struct Panel(i64);
    impl apex_vision::summary_ocr::OcrBackend for Panel {
        fn read(&self, _: &image::GrayImage) -> std::io::Result<String> {
            Ok(format!("Platinum II Total RP {}", self.0))
        }
    }
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("review.db");
    let mut store = apex_store::Store::open(&db)?;
    store.upsert_hwapex_binding(&apex_store::HwapexBinding {
        origin: "http://localhost:18080".into(),
        user_id: "7".into(),
        local_account_name: "A".into(),
        remote_account_id: "05c2de62-d548-42f6-9442-48d189a1a2b8".into(),
        remote_account_name: "A".into(),
        sync_rank: true,
        is_primary: false,
        is_published: false,
        updated_at: 0,
    })?;
    store.save(&apex_store::Review {
        game: apex_store::Match {
            id: "a".into(),
            account_name: "A".into(),
            capture: "live".into(),
            mode: "ranked".into(),
            status: "complete".into(),
            needs_review: true,
            review_note: Some("排位分待核对".into()),
            ..Default::default()
        },
        stats: Some(apex_store::Stats::default()),
        ..Default::default()
    })?;
    let shared = Shared::default();
    bind_session_pid(&shared, 7);
    {
        let mut guard = shared.lock().unwrap();
        guard.session_account_name = Some("A".into());
        guard.status.last_saved_account_name = Some("A".into());
        guard.status.match_state = "idle".into();
        guard.lobby_rp.owner = Some("A".into());
    }
    let (tx, _join) = lobby_worker(db.clone(), shared.clone(), Panel(10000), 0, Some(7));
    for t in [0, 100] {
        tx.send((t, Box::new(|| Ok(image::RgbImage::new(640, 360)))))
            .unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while store.latest_lobby_rank("A")?.is_none() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(10));
    }
    drop(tx);
    bind_session_pid(&shared, 8);
    let (tx, _join) = lobby_worker(db.clone(), shared.clone(), Panel(10100), 0, Some(8));
    for t in [200, 300] {
        tx.send((t, Box::new(|| Ok(image::RgbImage::new(640, 360)))))
            .unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let guard = shared.lock().unwrap();
        if guard.status.live_lobby_rank_points == Some(10100) {
            assert_eq!(guard.status.live_lobby_account_name, None);
            break;
        }
        assert!(Instant::now() < deadline);
        drop(guard);
        thread::sleep(Duration::from_millis(10));
    }
    drop(tx);
    assert_eq!(
        store.latest_lobby_rank("A")?,
        Some(("Platinum II".into(), 10000, 100))
    );
    assert!(
        store
            .next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
            .is_none()
    );
    Ok(())
}

#[test]
fn ranked_worker_flushes_cached_frame_on_close_and_tab_switch() -> Result<()> {
    struct Page;
    impl apex_vision::summary_ocr::OcrBackend for Page {
        fn read(&self, img: &image::GrayImage) -> std::io::Result<String> {
            Ok(if img.get_pixel(0, 0)[0] > 100 {
                "普通总结"
            } else {
                "钻石 III +207 RP 总RP 13120"
            }
            .into())
        }
    }
    for (id, tab_switch) in [("tail-close", false), ("tab-switch", true)] {
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("review.db");
        let mut store = apex_store::Store::open(&db)?;
        store.save(&apex_store::Review {
            game: apex_store::Match {
                id: id.into(),
                account_name: "A".into(),
                capture: "live".into(),
                mode: "ranked".into(),
                status: "complete".into(),
                ..Default::default()
            },
            stats: Some(apex_store::Stats::default()),
            ..Default::default()
        })?;
        let shared = Shared::default();
        {
            let mut guard = shared.lock().unwrap();
            guard.status.last_saved_match_id = Some(id.into());
            guard.status.last_saved_account_name = Some("A".into());
            guard.status.match_state = "idle".into();
            guard.status.live_ranked_watching = true;
        }
        let tx = ranked_worker(
            id.into(),
            db.clone(),
            shared.clone(),
            Page,
            None,
            Default::default(),
            Default::default(),
        );
        tx.send((
            0,
            Box::new(|| Ok(image::RgbImage::from_pixel(640, 360, image::Rgb([20; 3])))),
        ))
        .unwrap();
        if tab_switch {
            for t in [250, 500, 750, 1000] {
                tx.send((
                    t,
                    Box::new(move || {
                        Ok(image::RgbImage::from_pixel(
                            640,
                            360,
                            image::Rgb([if t == 250 { 0 } else { 255 }; 3]),
                        ))
                    }),
                ))
                .unwrap();
            }
        }
        drop(tx);
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let saved = store.review(id)?.unwrap();
            if !shared.lock().unwrap().status.live_ranked_watching
                && saved
                    .stats
                    .as_ref()
                    .is_some_and(|stats| stats.rp_delta.is_some())
            {
                assert_eq!(saved.stats.unwrap().rp_delta, Some(207));
                assert!(saved.game.needs_review);
                assert_eq!(saved.game.review_note.as_deref(), Some("排位分待核对"));
                assert_eq!(saved.game.rp_source, "ranked_breakdown");
                assert_eq!(shared.lock().unwrap().status.ranked_revision, 1);
                break;
            }
            assert!(Instant::now() < deadline, "{id} did not flush");
            thread::sleep(Duration::from_millis(10));
        }
    }
    Ok(())
}

#[cfg(test)]
struct FlashRankedPage {
    animated: bool,
    started: Option<std::sync::mpsc::Sender<()>>,
    release: Option<std::sync::Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>>,
}

#[cfg(test)]
impl apex_vision::summary_ocr::OcrBackend for FlashRankedPage {
    fn read(&self, img: &image::GrayImage) -> std::io::Result<String> {
        Ok(if img.height() == 34 {
            if img.get_pixel(0, 0)[0] == 40 {
                "-5"
            } else {
                "-55"
            }
        } else {
            "310 RP"
        }
        .into())
    }

    fn recognize_layout(
        &self,
        img: &image::RgbImage,
        _: apex_vision::ppocr::OcrLayout,
    ) -> std::io::Result<Vec<apex_vision::summary_ocr::OcrBox>> {
        if let Some(started) = &self.started {
            let _ = started.send(());
        }
        if let Some(release) = &self.release {
            let (lock, wake) = &**release;
            let mut released = lock.lock().unwrap();
            while !*released {
                released = wake.wait(released).unwrap();
            }
        }
        let pixel = img.get_pixel(0, 0)[0];
        if !matches!(pixel, 40 | 80) {
            return Ok(vec![]);
        }
        let mut boxes = crate::live_analyzer::ranked_observer_test_boxes();
        if self.animated {
            boxes[1].text = "-5".into();
        }
        Ok(boxes)
    }
}

#[cfg(test)]
fn save_live_match(store: &mut apex_store::Store, id: &str) -> Result<()> {
    store.save(&apex_store::Review {
        game: apex_store::Match {
            id: id.into(),
            account_name: "A".into(),
            capture: "live".into(),
            mode: "ranked".into(),
            status: "complete".into(),
            ..Default::default()
        },
        stats: Some(apex_store::Stats::default()),
        ..Default::default()
    })?;
    Ok(())
}

#[cfg(test)]
fn ranked_flash_150ms(animated: bool) -> Result<apex_store::Review> {
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("review.sqlite");
    let mut store = apex_store::Store::open(&db)?;
    save_live_match(&mut store, "old")?;
    let shared = Shared::default();
    {
        let mut guard = shared.lock().unwrap();
        guard.status.last_saved_match_id = Some("old".into());
        guard.status.last_saved_account_name = Some("A".into());
        guard.status.match_state = "idle".into();
        guard.status.live_ranked_watching = true;
    }
    let (saved_tx, saved_rx) = std::sync::mpsc::sync_channel(1);
    let tx = ranked_worker(
        "old".into(),
        db,
        shared.clone(),
        FlashRankedPage {
            animated,
            started: None,
            release: None,
        },
        Some(saved_rx),
        Default::default(),
        Default::default(),
    );
    let pixel = if animated { 40 } else { 80 };
    for (t, value) in [(0, 0), (50, pixel), (100, pixel), (150, 0)] {
        tx.send((
            t,
            Box::new(move || {
                Ok(image::RgbImage::from_pixel(
                    1920,
                    1080,
                    image::Rgb([value; 3]),
                ))
            }),
        ))
        .unwrap();
    }
    drop(tx);
    assert_eq!(store.stats("old")?.unwrap().rp_delta, None);
    saved_tx.send(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let review = store.review("old")?.unwrap();
        if review
            .stats
            .as_ref()
            .is_some_and(|stats| stats.rp_delta == Some(-55))
            && !shared.lock().unwrap().status.live_ranked_watching
        {
            assert_eq!(review.game.rp_source, "ranked_breakdown");
            return Ok(review);
        }
        assert!(
            Instant::now() < deadline,
            "150ms ranked flash did not drain"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn ranked_flash_150ms_saves_delta_tier_and_points_after_lobby_close() -> Result<()> {
    let review = ranked_flash_150ms(false)?;
    let stats = review.stats.unwrap();
    assert_eq!(stats.rp_delta, Some(-55));
    assert_eq!(stats.rank_tier.as_deref(), Some("钻石 IV"));
    assert_eq!(stats.rank_points, Some(12060));
    Ok(())
}

#[test]
fn ranked_flash_150ms_prefers_static_breakdown_over_rolling_top() -> Result<()> {
    let review = ranked_flash_150ms(true)?;
    let stats = review.stats.unwrap();
    assert_eq!(stats.rp_delta, Some(-55));
    assert_ne!(stats.rp_delta, Some(-5));
    Ok(())
}

#[test]
fn pending_verified_rank_supersedes_early_and_late_fallbacks() {
    let mut pending = apex_vision::summary_ocr::SummaryStats::default();
    accumulate_ranked_stats(
        &mut pending,
        apex_vision::summary_ocr::SummaryStats {
            rp_delta: Some(-55),
            field_conflicts: vec![apex_vision::summary_ocr::FieldConflict {
                field: "rp_delta",
                code: "early_exit_fallback",
                message: String::new(),
            }],
            ..Default::default()
        },
    );
    accumulate_ranked_stats(
        &mut pending,
        apex_vision::summary_ocr::SummaryStats {
            rp_delta: Some(-55),
            rp_verified: true,
            ..Default::default()
        },
    );
    accumulate_ranked_stats(
        &mut pending,
        apex_vision::summary_ocr::SummaryStats {
            rp_delta: Some(-5),
            ..Default::default()
        },
    );
    assert!(pending.rp_verified);
    assert_eq!(pending.rp_delta, Some(-55));
    assert!(pending.field_conflicts.is_empty());
}

#[test]
fn late_ranked_ocr_writes_only_old_match_and_respects_protected_fields() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("review.sqlite");
    let mut store = apex_store::Store::open(&db)?;
    for id in ["old", "new", "verified", "manual"] {
        save_live_match(&mut store, id)?;
    }
    for (id, edited, source) in [
        ("verified", false, "verified_ranked_page"),
        ("manual", true, "manual"),
    ] {
        let mut review = store.review(id)?.unwrap();
        review.game.edited = edited;
        review.game.rp_source = source.into();
        review.stats = Some(apex_store::Stats {
            rp_delta: Some(80),
            ..Default::default()
        });
        store.save(&review)?;
    }
    let shared = Shared::default();
    {
        let mut guard = shared.lock().unwrap();
        guard.status.last_saved_match_id = Some("old".into());
        guard.status.last_saved_account_name = Some("A".into());
        guard.status.match_state = "idle".into();
    }
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let release = std::sync::Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let tx = ranked_worker(
        "old".into(),
        db.clone(),
        shared.clone(),
        FlashRankedPage {
            animated: true,
            started: Some(started_tx),
            release: Some(release.clone()),
        },
        None,
        Default::default(),
        Default::default(),
    );
    for (t, pixel) in [(0, 0), (50, 40), (100, 40), (150, 0)] {
        tx.send((
            t,
            Box::new(move || {
                Ok(image::RgbImage::from_pixel(
                    1920,
                    1080,
                    image::Rgb([pixel; 3]),
                ))
            }),
        ))
        .unwrap();
    }
    drop(tx);
    started_rx.recv_timeout(Duration::from_secs(15))?;
    begin(&shared, PathBuf::from("apex-new.mp4"), Instant::now());
    shared.lock().unwrap().status.last_saved_match_id = Some("new".into());
    {
        let (lock, wake) = &*release;
        *lock.lock().unwrap() = true;
        wake.notify_all();
    }
    let deadline = Instant::now() + Duration::from_secs(15);
    while store.stats("old")?.unwrap().rp_delta != Some(-55) {
        assert!(
            Instant::now() < deadline,
            "late old-match OCR did not finish"
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(store.stats("new")?.unwrap().rp_delta, None);
    assert_eq!(shared.lock().unwrap().status.live_rp_delta, None);
    for id in ["verified", "manual"] {
        persist_ranked_stats(
            id,
            &db,
            &shared,
            apex_vision::summary_ocr::SummaryStats {
                rp_delta: Some(-55),
                ..Default::default()
            },
            &mut apex_vision::summary_ocr::SummaryStats::default(),
        );
        assert_eq!(store.stats(id)?.unwrap().rp_delta, Some(80), "{id}");
    }
    Ok(())
}

#[test]
fn ring_hint_is_once_per_hud_round_and_never_while_spectating() {
    let mut status = RecorderStatus::default();
    status.state = "recording";
    status.scene_kind = "in_match".into();
    status.live_match_elapsed_secs = 90;
    status.live_map_name = Some("电涌区".into());
    status.live_player_alive = true;
    status.live_hud_ring_round = 1;
    status.refresh_overlay_prompts();
    assert!(status.overlay_hint.is_some());
    status.refresh_overlay_prompts();
    assert_eq!(status.overlay_hint, None);

    status.live_rings_count = 1;
    status.live_ring_round = 1;
    status.live_ring_source = "full_map".into();
    status.live_ring_confidence = 0.8;
    status.refresh_overlay_prompts();
    assert_eq!(status.overlay_hint, None);
    status.live_hud_ring_round = 2;
    status.refresh_overlay_prompts();
    assert!(status.overlay_hint.is_some());
    status.refresh_overlay_prompts();
    assert_eq!(status.overlay_hint, None);

    status.live_rings_count = 2;
    status.live_ring_round = 2;
    status.refresh_overlay_prompts();
    assert_eq!(status.overlay_hint, None);
    status.live_hud_ring_round = 3;
    status.live_spectating = true;
    status.refresh_overlay_prompts();
    assert_eq!(status.overlay_hint, None);
    status.live_spectating = false;
    status.live_player_alive = false;
    status.refresh_overlay_prompts();
    assert_eq!(status.overlay_hint, None);
}

#[test]
fn diagnostic_controller_clone_does_not_stop_recording_when_dropped() {
    let controller = RecorderController(Shared::default());
    controller.0.lock().unwrap().status.state = "recording";
    drop(controller.clone());
    assert_eq!(controller.status_snapshot().state, "recording");
    controller.0.lock().unwrap().status.state = "idle";
}

#[test]
fn hardware_encoder_probe_runs_only_on_explicit_request() {
    use std::cell::Cell;

    let controller = RecorderController(Shared::default());
    let calls = Cell::new(0);
    assert_eq!(calls.get(), 0);
    assert!(
        !controller
            .status_snapshot()
            .capabilities
            .hardware_encoders_probed
    );

    let status = controller
        .probe_hardware_with(|| {
            calls.set(calls.get() + 1);
            Ok(Diagnostics {
                detected_encoders: vec!["nvenc".into()],
                hardware_encoders_probed: true,
                zero_copy_supported: true,
                ..Default::default()
            })
        })
        .unwrap();
    assert_eq!(calls.get(), 1);
    assert!(status.capabilities.hardware_encoders_probed);
    assert_eq!(status.capabilities.detected_encoders, ["nvenc"]);
    assert_eq!(calls.get(), 1);
}

#[test]
fn ranked_tail_keeps_review_and_displays_committed_delta() -> Result<()> {
    use apex_vision::summary_ocr::{FieldConflict, OcrBackend, OcrBox, SummaryStats};
    struct Page(bool);
    impl OcrBackend for Page {
        fn read(&self, _: &image::GrayImage) -> std::io::Result<String> {
            Ok(String::new())
        }
        fn recognize_layout(
            &self,
            _: &image::RgbImage,
            _: apex_vision::ppocr::OcrLayout,
        ) -> std::io::Result<Vec<OcrBox>> {
            let mut boxes = crate::live_analyzer::ranked_observer_test_boxes();
            boxes[1].text = if self.0 { "-8" } else { "-5" }.into();
            if self.0 {
                boxes.drain(8..10);
            }
            Ok(boxes)
        }
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("db");
    let mut store = apex_store::Store::open(&path)?;
    let shared = Shared::default();
    shared.lock().unwrap().status.last_saved_match_id = Some("tail".into());
    store.upsert_hwapex_binding(&apex_store::HwapexBinding {
        origin: "http://localhost:18080".into(),
        user_id: "7".into(),
        local_account_name: "A".into(),
        remote_account_id: "05c2de62-d548-42f6-9442-48d189a1a2b8".into(),
        remote_account_name: "A".into(),
        sync_rank: true,
        is_primary: false,
        is_published: false,
        updated_at: 0,
    })?;
    store.save(&apex_store::Review {
        game: apex_store::Match {
            id: "tail".into(),
            account_name: "A".into(),
            capture: "live".into(),
            mode: "ranked".into(),
            status: "complete".into(),
            ..Default::default()
        },
        stats: Some(Default::default()),
        ..Default::default()
    })?;
    let mut observer = crate::live_analyzer::RankedObserver::default();
    let img = image::RgbImage::new(1920, 1080);
    let mut saved = SummaryStats::default();
    observer.observe(0, &img, &Page(false));
    for (t, code, delta) in [
        (500, "rp_sum_mismatch", -5),
        (1000, "incomplete_rp_proof", -8),
    ] {
        let stats = observer.observe(t, &img, &Page(t == 1000)).unwrap();
        assert_eq!(stats.rp_delta, Some(delta));
        assert!(
            stats.field_conflicts.iter().any(|c| c.code == code),
            "{stats:?}"
        );
        persist_ranked_stats("tail", &path, &shared, stats, &mut saved);
        assert!(store.review("tail")?.unwrap().game.needs_review);
        assert!(
            store
                .next_hwapex_outbox_job("http://localhost:18080", "7", 0)?
                .is_none()
        );
    }
    store.update_match_ranked_stats_with_source_for_account(
        "tail",
        None,
        None,
        Some(80),
        None,
        "verified_ranked_page",
        false,
    )?;
    persist_ranked_stats(
        "tail",
        &path,
        &shared,
        SummaryStats {
            rp_delta: Some(8),
            field_conflicts: vec![FieldConflict {
                field: "rp_delta",
                code: "early_exit_fallback",
                message: String::new(),
            }],
            ..Default::default()
        },
        &mut SummaryStats::default(),
    );
    assert_eq!(store.stats("tail")?.unwrap().rp_delta, Some(80));
    assert_eq!(shared.lock().unwrap().status.live_rp_delta, Some(80));
    Ok(())
}

#[test]
fn marked_twelve_second_auto_recording_survives() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let config = RecorderConfig {
        mode: RecordingMode::PerMatch,
        db_path: dir.path().join("review.db"),
        ..Default::default()
    };
    let shared = Shared::default();
    let path = dir.path().join("short.mp4");
    fs::write(&path, b"temporary")?;
    shared.lock().unwrap().marks.push((5000, "manual".into()));
    let marks = markers(&shared, &path, 12000)?;
    let (tx, worker) = start_save_worker(&config, &shared);
    let (saved, rx) = std::sync::mpsc::sync_channel(1);
    tx.send(SaveJob {
        outcome: RecordingEnd::Normal,
        tails: Default::default(),
        engine: Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(10000)),
        path: path.clone(),
        end: 22000,
        marker_count: marks.len(),
        confirmed_hud: false,
        saved,
    })
    .unwrap();
    drop(tx);
    worker.join().unwrap();
    assert!(rx.recv()?);
    assert!(path.exists());
    assert!(path.with_extension("bookmarks.json").exists());
    Ok(())
}

#[test]
fn selected_short_game_locks_hud_with_or_without_marker() -> Result<()> {
    use apex_events::SceneFrame;
    let dir = tempfile::tempdir()?;
    for marked in [false, true] {
        let path = dir.path().join(format!("{marked}.mp4"));
        fs::write(&path, b"video")?;
        let config = RecorderConfig {
            mode: RecordingMode::PerMatch,
            db_path: dir.path().join(format!("{marked}.db")),
            ..Default::default()
        };
        let mut s = Session::live(FileSink([path.clone()].into()), 10000)?;
        for t in 0..2 {
            s.feed_live(t * 1000, &SceneFrame::legend_select(), None)?;
        }
        for t in 2..6 {
            s.feed_live(t * 1000, &SceneFrame::new("in_match_hud"), None)?;
        }
        if marked {
            s.bookmark(5000)?;
        }
        for t in 6..8 {
            s.feed_live(t * 1000, &SceneFrame::new("lobby"), None)?;
        }
        let job = s.feed_live(8000, &SceneFrame::new("lobby"), None)?.unwrap();
        assert!(job.confirmed_hud);
        assert_eq!(job.bookmarks.len(), usize::from(marked));
        assert!(
            persist_evidence(
                Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(10000)),
                &config,
                &Shared::default(),
                &path,
                job.ended_at,
                job.bookmarks.len(),
                job.confirmed_hud
            )
            .is_some()
        );
        assert!(path.exists());
    }
    Ok(())
}

#[test]
fn ten_matches_with_clock_jitter_missed_settlements_and_identity_conflict() -> Result<()> {
    use crate::live_analyzer::LiveMatchAnalyzer as Engine;
    use apex_events::SceneFrame;
    let dir = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: dir.path().join("matches.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let shared = Shared::default();
    bind_session_pid(&shared, 7);
    let base = epoch() + 10;
    let paths = (0..10)
        .map(|n| dir.path().join(format!("apex-{}.mp4", base + n * 900000)))
        .collect();
    let mut session = Session::live(FileSink(paths), base)?;
    let (queue, worker) = start_save_worker(&cfg, &shared);
    let mut clock = replayed_capture::CaptureClock::new();
    let mut jobs = vec![];
    for i in 0..=540000u64 {
        let stamp = Duration::from_micros(i * 1000000 / 60);
        let delay = match i % 600 {
            1 => 18,
            2 => 12,
            3 => 6,
            _ => 0,
        };
        let now = stamp + Duration::from_millis(delay);
        let at = clock.at(Some(stamp), now);
        assert!(at.abs_diff(now) <= Duration::from_millis(50));
        if i % 60 != 0 {
            continue;
        }
        let sec = i / 60;
        if matches!(sec, 5400 | 9000) {
            assert_eq!(at, stamp);
        }
        let k = sec % 900;
        let n = sec / 900 + 1;
        let f = if k < 3 && n <= 10 {
            SceneFrame::legend_select()
        } else if n == 4 && k >= 400 {
            SceneFrame::new("spectating")
        } else if n == 3 && k == 60 {
            SceneFrame::new("lobby")
        } else if n == 3 && (61..100).contains(&k) || k >= 890 && matches!(n, 6 | 7) {
            SceneFrame::new("other")
        } else if k >= 890 || n == 10 && k >= 880 {
            let mut f = SceneFrame::new("summary");
            f.match_context = true;
            f
        } else {
            SceneFrame::new("in_match_hud")
        };
        if sec == 9000 {
            break;
        }
        if let Some(job) = session.feed_live(at.as_millis() as u64, &f, None)? {
            jobs.push(job);
        }
        if n == 3 && k == 95 {
            assert_eq!(session.state(), State::InMatch);
        }
    }
    jobs.push(session.finish(8998000)?.unwrap());
    assert_eq!(jobs.len(), 10);
    for (idx, j) in jobs.into_iter().enumerate() {
        let start = base + idx as i64 * 900000;
        assert_eq!(
            (j.started_at, j.ended_at),
            (start, start + if idx == 9 { 899000 } else { 900000 })
        );
        let e = if idx < 5 {
            Engine::spawn_named(start, "CorrectName")
        } else {
            Engine::spawn_summary_named(start, if idx == 5 { "WrongName" } else { "CorrectName" })
        };
        let mut tails = TailBatch::default();
        let id = format!("apex-{start}");
        for v in [0, 1] {
            let (g, tx) = tails.open();
            tx.send((
                id.clone(),
                g,
                apex_vision::summary_ocr::SummaryStats {
                    rp_delta: Some(idx as i64 + v),
                    rank_tier: Some("钻石 IV".into()),
                    rank_points: Some(12000 + idx as i64 + v),
                    rp_verified: true,
                    ..Default::default()
                },
            ))
            .unwrap();
        }
        let (saved, rx) = std::sync::mpsc::sync_channel(1);
        fs::write(&j.path, b"fixture")?;
        queue
            .send(SaveJob {
                outcome: RecordingEnd::Normal,
                tails,
                engine: Some(e),
                path: j.path,
                end: j.ended_at,
                marker_count: 0,
                confirmed_hud: j.confirmed_hud,
                saved,
            })
            .unwrap();
        assert!(rx.recv_timeout(Duration::from_secs(10))?);
    }
    drop(queue);
    worker.join().unwrap();
    let mut db = apex_store::Store::open(&cfg.db_path)?;
    assert_eq!(db.list(Default::default())?.len(), 10);
    for idx in 0..10 {
        let id = format!("apex-{}", base + idx * 900000);
        let row = db.review(&id)?.unwrap();
        assert_eq!(row.game.account_name, "CorrectName");
        let stats = row.stats.unwrap();
        assert_eq!(
            (stats.rank_points, stats.rp_delta),
            (Some(12001 + idx), Some(idx + 1))
        );
        db.apply_lobby_differential(&id, "钻石 IV", 12200, 160)?;
        let row = db.review(&id)?.unwrap();
        assert!(row.game.needs_review);
        assert_eq!(row.stats.unwrap().rank_points, Some(12001 + idx));
    }
    Ok(())
}

#[test]
fn delayed_tail_keeps_unmarked_short_recording_and_ignores_wrong_generation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: dir.path().join("short.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let path = dir.path().join("apex-10000.mp4");
    fs::write(&path, b"fixture")?;
    let (queue, worker) = start_save_worker(&cfg, &Shared::default());
    let mut tails = TailBatch::default();
    let (early, tx) = tails.open();
    let (last, late) = tails.open();
    let (saved, rx) = std::sync::mpsc::sync_channel(1);
    queue.send(SaveJob {
        outcome: RecordingEnd::Normal,
        tails,
        marker_count: 0,
        confirmed_hud: false,
        engine: Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(10000)),
        path: path.clone(),
        end: 22000,
        saved,
    })?;
    assert!(rx.recv_timeout(Duration::from_millis(20)).is_err());
    for (key, g, value) in [
        ("apex-10000", last, 42),
        ("apex-10000", early, 11),
        ("wrong", last, 99),
        ("apex-10000", last + 1, 100),
    ] {
        late.send((
            key.into(),
            g,
            apex_vision::summary_ocr::SummaryStats {
                rp_delta: Some(value),
                rp_verified: true,
                ..Default::default()
            },
        ))
        .unwrap();
    }
    drop(tx);
    drop(late);
    drop(queue);
    worker.join().unwrap();
    assert!(rx.recv()? && path.exists());
    assert_eq!(
        apex_store::Store::open(&cfg.db_path)?
            .stats("apex-10000")?
            .unwrap()
            .rp_delta,
        Some(42)
    );
    Ok(())
}

#[test]
fn repeated_equal_quality_name_corrects_first_read_without_renaming_history() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: dir.path().join("identity.db"),
        ..Default::default()
    };
    let s = Shared::default();
    bind_session_pid(&s, 77);
    for (n, name) in ["FirstRead", "Confirmed", "Confirmed"]
        .into_iter()
        .enumerate()
    {
        let start = 100000 * n as i64 + 100;
        let e = crate::live_analyzer::LiveMatchAnalyzer::spawn_summary_named(start, name);
        persist(
            Some(e),
            &cfg,
            &s,
            &dir.path().join(format!("apex-{start}.mp4")),
            start + 50000,
        )
        .unwrap();
        assert_eq!(s.lock().unwrap().account_candidate.is_some(), n == 1);
    }
    assert_eq!(
        s.lock().unwrap().session_account_name.as_deref(),
        Some("Confirmed")
    );
    let mut db = apex_store::Store::open(&cfg.db_path)?;
    assert_eq!(
        db.review("apex-100")?.unwrap().game.account_name,
        "FirstRead"
    );
    assert_eq!(
        db.review("apex-200100")?.unwrap().game.account_name,
        "Confirmed"
    );
    Ok(())
}

#[test]
fn delayed_lobby_commit_is_rejected_even_without_backfill() {
    let mut current = LobbyRpTracker::default();
    let stale = current.clone();
    current.begin("fresh".into());
    assert!(!current.accepts_commit(&stale));
    current.reset();
    assert!(!current.accepts_commit(&stale));
}

#[test]
fn jittered_eof_saves_at_both_long_session_checkpoints() -> Result<()> {
    use apex_events::SceneFrame;
    let dir = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: dir.path().join("clock.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let shared = Shared::default();
    let (queue, worker) = start_save_worker(&cfg, &shared);
    for minutes in [90u64, 150] {
        for positive in [false, true] {
            let start = (minutes * 10000000) as i64 + i64::from(positive);
            let path = dir.path().join(format!("apex-{start}.mp4"));
            let mut session = Session::live(FileSink([path].into()), start)?;
            let mut clock = replayed_capture::CaptureClock::new();
            let mut last = Duration::ZERO;
            for i in 0..=minutes * 3600 {
                let stamp = Duration::from_micros(i * 1000000 / 60);
                let delay = match (positive, i % 600) {
                    (true, 1) => 18,
                    (true, 2) => 12,
                    (true, 3) => 6,
                    (false, 1) => 12,
                    _ => 0,
                };
                let now = stamp + Duration::from_millis(delay);
                let at = clock.at(Some(stamp), now);
                assert!(at >= last && at.abs_diff(now) <= Duration::from_millis(18));
                last = at;
                if i % 60 == 0 {
                    session.feed_live(
                        at.as_millis() as u64,
                        &SceneFrame::new("in_match_hud"),
                        None,
                    )?;
                }
            }
            assert_eq!(last, Duration::from_secs(minutes * 60));
            let job = session.finish(minutes * 60000 - 1)?.unwrap();
            assert_eq!(job.ended_at, start + (minutes * 60000) as i64);
            let (saved, rx) = std::sync::mpsc::sync_channel(1);
            fs::write(&job.path, b"fixture")?;
            queue.send(SaveJob {
                outcome: RecordingEnd::Normal,
                tails: Default::default(),
                marker_count: 0,
                confirmed_hud: job.confirmed_hud,
                engine: Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(start)),
                path: job.path,
                end: job.ended_at,
                saved,
            })?;
            assert!(rx.recv_timeout(Duration::from_secs(5))?);
        }
    }
    drop(queue);
    worker.join().unwrap();
    assert_eq!(
        apex_store::Store::open(&cfg.db_path)?
            .list(Default::default())?
            .len(),
        4
    );
    Ok(())
}

#[test]
fn blocked_first_tail_does_not_hold_following_analyzers_open() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: dir.path().join("backlog.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let shared = Shared::default();
    let (queue, worker) = start_save_worker(&cfg, &shared);
    let (release, wait) = std::sync::mpsc::channel();
    let (started, ready) = std::sync::mpsc::channel();
    let mut wait = Some(wait);
    let mut receipts = Vec::new();
    for n in 0..10 {
        let start = 1000 + n * 60000;
        let engine = crate::live_analyzer::LiveMatchAnalyzer::spawn_named(start, "Player");
        if let Some(wait) = wait.take() {
            let started = started.clone();
            assert!(engine.submit_tail(
                0,
                Box::new(move || {
                    started.send(()).unwrap();
                    wait.recv().unwrap();
                    Ok(image::GrayImage::new(1, 1))
                })
            ));
            ready.recv_timeout(Duration::from_secs(5))?;
        }
        let (saved, rx) = std::sync::mpsc::sync_channel(1);
        receipts.push(rx);
        fs::write(dir.path().join(format!("apex-{start}.mp4")), b"fixture")?;
        queue.send(SaveJob {
            outcome: RecordingEnd::Normal,
            tails: Default::default(),
            marker_count: 0,
            confirmed_hud: true,
            engine: Some(engine),
            path: dir.path().join(format!("apex-{start}.mp4")),
            end: start + 50000,
            saved,
        })?;
    }
    assert_eq!(shared.lock().unwrap().status.saved_matches_count, 0);
    release.send(()).unwrap();
    drop(queue);
    worker.join().unwrap();
    for rx in receipts {
        assert!(rx.recv()?);
    }
    assert_eq!(
        apex_store::Store::open(&cfg.db_path)?
            .list(Default::default())?
            .len(),
        10
    );
    Ok(())
}

#[test]
fn final_audit_identity() -> Result<()> {
    use crate::live_analyzer::LiveMatchAnalyzer as E;
    let dir = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: dir.path().join("a.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let s = Shared::default();
    bind_session_pid(&s, 7);
    for i in 0..8 {
        let t = i * 100000 + 10;
        let e = match i {
            0..=4 => E::spawn_empty(t),
            5 => E::spawn_summary_named(t, "WrongName"),
            _ => E::spawn_summary_named(t, "CorrectName"),
        };
        let p = dir.path().join(format!("apex-{t}.mp4"));
        begin(&s, p.clone(), Instant::now());
        markers(&s, &p, 60000)?;
        persist_evidence(Some(e), &cfg, &s, &p, t + 60000, 0, true).unwrap();
    }
    let mut store = apex_store::Store::open(&cfg.db_path)?;
    let names = (0..8)
        .map(|i| {
            store
                .review(&format!("apex-{}", i * 100000 + 10))
                .unwrap()
                .unwrap()
                .game
                .account_name
        })
        .collect::<Vec<_>>();
    assert_eq!(names[5], "WrongName");
    assert!(names[..5].iter().all(|n| n == "CorrectName"));
    assert!(names[6..].iter().all(|n| n == "CorrectName"));
    Ok(())
}
#[test]
fn final_audit_select() -> Result<()> {
    use apex_events::SceneFrame;
    let mut session = Session::live(FileSink(["one.mp4".into(), "two.mp4".into()].into()), 100)?;
    for i in 0..=4 {
        let scene = if i == 2 {
            SceneFrame::new("in_match_hud")
        } else {
            SceneFrame::legend_select()
        };
        assert!(session.feed_live(i * 1000, &scene, None)?.is_none());
    }
    assert_eq!(session.finish(90000)?.unwrap().started_at, 100);
    Ok(())
}
#[test]
fn final_audit_lobby() -> Result<()> {
    struct Panel;
    impl apex_vision::summary_ocr::OcrBackend for Panel {
        fn read(&self, _: &image::GrayImage) -> std::io::Result<String> {
            Ok("Platinum I Total RP 11,450".into())
        }
    }
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("review.db");
    let shared = Shared::default();
    bind_session_pid(&shared, 7);
    let mut store = apex_store::Store::open(&db)?;
    let sample = |id: &str, start, end, pts, src: &str| apex_store::Review {
        game: apex_store::Match {
            id: id.into(),
            account_name: "A".into(),
            started_at: start,
            ended_at: Some(end),
            mode: "ranked".into(),
            status: "complete".into(),
            capture: "live".into(),
            rp_source: src.into(),
            session_start_ms: Some(100),
            ..Default::default()
        },
        stats: Some(apex_store::Stats {
            rp_delta: Some(20),
            rank_tier: Some("Platinum I".into()),
            rank_points: pts,
            ..Default::default()
        }),
        ..Default::default()
    };
    store.save(&sample(
        "a",
        2000,
        900000,
        Some(11420),
        "verified_ranked_page",
    ))?;
    {
        let mut guard = shared.lock().unwrap();
        guard.status.match_state = "idle".into();
        guard.lobby_rp.saved("a".into(), "A".into(), 900000, None);
    }
    let (tx, j) = lobby_worker(db.clone(), shared.clone(), Panel, 0, Some(7));
    for t in [900500, 901000] {
        tx.send((t, Box::new(|| Ok(image::RgbImage::new(640, 360)))))
            .unwrap();
    }
    drop(tx);
    j.join().unwrap();
    store.save(&sample("b", 910000, 1800000, None, "ranked_breakdown"))?;
    let prior = store.review("a")?.unwrap();
    let next = store.review("b")?.unwrap();
    assert_eq!(prior.stats.unwrap().rank_points, Some(11420));
    assert!(prior.game.needs_review);
    assert!(store.latest_lobby_rank("A")?.is_none());
    assert_eq!(next.stats.unwrap().rank_points, None);
    Ok(())
}
#[test]
fn final_audit_disconnected_tail() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: dir.path().join("short.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let path = dir.path().join("apex-10000.mp4");
    fs::write(&path, b"fixture")?;
    let (queue, worker) = start_save_worker(&cfg, &Shared::default());
    let mut tails = TailBatch::default();
    drop(tails.open());
    let (saved, rx) = std::sync::mpsc::sync_channel(1);
    queue.send(SaveJob {
        outcome: RecordingEnd::Normal,
        tails,
        marker_count: 0,
        confirmed_hud: false,
        engine: Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(10000)),
        path: path.clone(),
        end: 22000,
        saved,
    })?;
    drop(queue);
    worker.join().unwrap();
    assert!(!rx.recv()?);
    assert!(path.exists());
    assert_eq!(
        apex_store::Store::open(&cfg.db_path)?
            .review("apex-10000")?
            .unwrap()
            .game
            .status,
        "pending_analysis"
    );
    Ok(())
}

#[test]
fn final_audit_real_tail() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: temp.path().join("real-tail.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let shared = Shared::default();
    let path = temp.path().join("apex-10000.mp4");
    fs::write(&path, b"fixture")?;
    let mut tails = TailBatch::default();
    for value in [0, 80] {
        let (tx, join) = ranked_reader(
            "apex-10000".into(),
            cfg.db_path.clone(),
            shared.clone(),
            FlashRankedPage {
                animated: false,
                started: None,
                release: None,
            },
            None,
            Default::default(),
            Default::default(),
            Some(tails.open()),
        );
        tails.readers.push(join);
        for (t, pixel) in [(0, 0), (50, value), (100, value), (150, 0)] {
            tx.send((
                t,
                Box::new(move || {
                    Ok(image::RgbImage::from_pixel(
                        1920,
                        1080,
                        image::Rgb([pixel; 3]),
                    ))
                }),
            ))
            .unwrap();
        }
        drop(tx);
    }
    let (queue, worker) = start_save_worker(&cfg, &shared);
    let (saved, rx) = std::sync::mpsc::sync_channel(1);
    queue.send(SaveJob {
        outcome: RecordingEnd::Normal,
        tails,
        marker_count: 0,
        confirmed_hud: false,
        engine: Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(10000)),
        path: path.clone(),
        end: 22000,
        saved,
    })?;
    drop(queue);
    worker.join().unwrap();
    assert!(rx.recv()? && path.exists());
    let r = apex_store::Store::open(&cfg.db_path)?
        .review("apex-10000")?
        .unwrap();
    assert_eq!(r.stats.as_ref().unwrap().rank_points, Some(12060));
    assert_eq!(r.stats.unwrap().rp_delta, Some(-55));
    Ok(())
}
#[test]
fn final_audit_late_identity() -> Result<()> {
    use crate::live_analyzer::LiveMatchAnalyzer as E;
    let temp = tempfile::tempdir()?;
    let c = RecorderConfig {
        db_path: temp.path().join("late.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let s = Shared::default();
    bind_session_pid(&s, 1);
    let p = |n| temp.path().join(format!("apex-{n}.mp4"));
    let save = |n, name| {
        persist_evidence(
            Some(E::spawn_summary_named(n, name)),
            &c,
            &s,
            &p(n),
            n + 60000,
            0,
            true,
        )
        .unwrap()
    };
    begin(&s, p(10000), Instant::now());
    markers(&s, &p(10000), 60000)?;
    save(10000, "RealName");
    begin(&s, p(80000), Instant::now());
    markers(&s, &p(80000), 60000)?;
    begin(&s, p(150000), Instant::now());
    let generation = s.lock().unwrap().lobby_rp.generation;
    save(80000, "WrongName");
    {
        let g = s.lock().unwrap();
        assert_eq!(generation, g.lobby_rp.generation);
        assert!(!g.lobby_rp.quarantined);
    }
    markers(&s, &p(150000), 60000)?;
    save(150000, "RealName");
    let g = s.lock().unwrap();
    assert_eq!(g.lobby_rp.pending_match.as_deref(), Some("apex-150000"));
    assert!(g.account_candidate.is_none() && !g.lobby_rp.quarantined);
    Ok(())
}
#[test]
fn final_audit_interrupted() -> Result<()> {
    use apex_events::SceneFrame;
    let temp = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: temp.path().join("interrupted.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let s = Shared::default();
    let path = temp.path().join("apex-10000.mp4");
    fs::write(&path, b"fixture")?;
    let mut session = Session::live(FileSink([path.clone()].into()), 10000)?;
    for i in 0..12 {
        let frame = match i {
            0 | 1 => SceneFrame::legend_select(),
            10 | 11 => SceneFrame::new("in_match_hud"),
            _ => SceneFrame::new("other"),
        };
        session.feed_live(i * 1000, &frame, None)?;
    }
    let job = session.finish(12000)?.unwrap();
    let (queue, worker) = start_save_worker(&cfg, &s);
    let (saved, rx) = std::sync::mpsc::sync_channel(1);
    queue.send(SaveJob {
        outcome: RecordingEnd::Interrupted,
        tails: Default::default(),
        marker_count: 0,
        confirmed_hud: job.confirmed_hud,
        engine: Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(10000)),
        path: path.clone(),
        end: job.ended_at,
        saved,
    })?;
    drop(queue);
    worker.join().unwrap();
    assert!(!rx.recv()?);
    assert!(path.exists());
    assert_eq!(
        apex_store::Store::open(&cfg.db_path)?
            .review("apex-10000")?
            .unwrap()
            .game
            .status,
        "interrupted"
    );
    Ok(())
}

#[test]
fn final_audit_pressure() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: temp.path().join("pressure.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let shared = Shared::default();
    let (queue, worker) = start_save_worker(&cfg, &shared);
    let mut release = vec![];
    let mut receipts = vec![];
    for i in 0..10 {
        let t = 100 + i * 100000;
        let e = crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(t);
        let (tx, rx) = std::sync::mpsc::channel();
        let (start, started) = std::sync::mpsc::channel();
        assert!(e.submit_tail(
            0,
            Box::new(move || {
                start.send(()).unwrap();
                rx.recv().unwrap();
                Ok(image::GrayImage::new(1, 1))
            })
        ));
        started.recv_timeout(Duration::from_secs(2))?;
        release.push(tx);
        let (saved, receipt) = std::sync::mpsc::sync_channel(1);
        receipts.push(receipt);
        fs::write(temp.path().join(format!("apex-{t}.mp4")), b"fixture")?;
        queue.send(SaveJob {
            outcome: RecordingEnd::Normal,
            tails: Default::default(),
            marker_count: 0,
            confirmed_hud: true,
            engine: Some(e),
            path: temp.path().join(format!("apex-{t}.mp4")),
            end: t + 90000,
            saved,
        })?;
    }
    for tx in &release[..3] {
        tx.send(())?;
    }
    drop(queue);
    thread::sleep(Duration::from_millis(100));
    assert!(!worker.is_finished());
    let still_blocked = release[3..].iter().filter(|tx| tx.send(()).is_ok()).count();
    worker.join().unwrap();
    let saved = receipts.iter().filter(|rx| rx.recv().unwrap()).count();

    assert_eq!(saved, 10);
    assert_eq!(still_blocked, 7);
    Ok(())
}
#[test]
fn final_audit_missing_video() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: temp.path().join("missing.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let shared = Shared::default();
    let (queue, worker) = start_save_worker(&cfg, &shared);
    let path = temp.path().join("apex-10000.mp4");
    let (saved, rx) = std::sync::mpsc::sync_channel(1);
    let finalized: Result<()> = Err(NoSamples.into());
    queue.send(SaveJob {
        outcome: recording_end(&finalized, true),
        tails: Default::default(),
        marker_count: 0,
        confirmed_hud: false,
        engine: Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(10000)),
        path: path.clone(),
        end: 12000,
        saved,
    })?;
    drop(queue);
    worker.join().unwrap();
    assert!(!rx.recv()?);
    assert!(
        apex_store::Store::open(&cfg.db_path)?
            .review("apex-10000")?
            .is_none()
    );
    assert_eq!(shared.lock().unwrap().status.saved_matches_count, 0);
    Ok(())
}

#[test]
fn manual_resize_keeps_writer() {
    assert!(!requires_new_writer(Some((1280, 720)), false));
    assert!(requires_new_writer(None, true));
}

#[test]
fn failed_mux_takes_priority_over_interruption_and_keeps_existing_file() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: temp.path().join("mux.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let path = temp.path().join("apex-10000.mp4");
    fs::write(&path, b"partial")?;
    let shared = Shared::default();
    let (queue, worker) = start_save_worker(&cfg, &shared);
    let (saved, rx) = std::sync::mpsc::sync_channel(1);
    queue.send(SaveJob {
        outcome: recording_end(&Err(anyhow::anyhow!("mux failure")), true),
        tails: Default::default(),
        marker_count: 0,
        confirmed_hud: false,
        engine: Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(10000)),
        path: path.clone(),
        end: 12000,
        saved,
    })?;
    drop(queue);
    worker.join().unwrap();
    assert!(!rx.recv()? && path.exists());
    assert_eq!(shared.lock().unwrap().status.saved_matches_count, 0);
    assert_eq!(
        apex_store::Store::open(&cfg.db_path)?
            .review("apex-10000")?
            .unwrap()
            .game
            .status,
        "finalize_failed"
    );
    Ok(())
}

#[cfg(test)]
#[test]
fn same_pid_requeue_protects_and_backfills_identity() -> Result<()> {
    use crate::live_analyzer::LiveMatchAnalyzer as E;
    for established in [false, true] {
        let dir = tempfile::tempdir()?;
        let cfg = RecorderConfig {
            db_path: dir.path().join("a.db"),
            mode: RecordingMode::PerMatch,
            ..Default::default()
        };
        let s = Shared::default();
        bind_session_pid(&s, 7);
        let p = |t| dir.path().join(format!("apex-{t}.mp4"));
        let (q, worker) = start_save_worker(&cfg, &s);
        begin(&s, p(10), Instant::now());
        for i in 0..8 {
            let t = i * 100000 + 10;
            let e = match (established, i) {
                (true, 2) => E::spawn_summary_named(t, "WrongName"),
                (true, _) => E::spawn_summary_named(t, "CorrectName"),
                (_, 0..=4) => E::spawn_empty(t),
                (_, 5) => E::spawn_summary_named(t, "WrongName"),
                _ => E::spawn_summary_named(t, "CorrectName"),
            };
            let (release, wait) = std::sync::mpsc::channel();
            assert!(e.submit_tail(
                0,
                Box::new(move || {
                    wait.recv().unwrap();
                    Ok(image::GrayImage::new(1, 1))
                })
            ));
            fs::write(p(t), b"fixture")?;
            markers(&s, &p(t), 60000)?;
            let owner = s.lock().unwrap().lobby_rp.generation;
            let (saved, rx) = std::sync::mpsc::sync_channel(1);
            q.send(SaveJob {
                outcome: RecordingEnd::Normal,
                tails: TailBatch {
                    owner_generation: Some(owner),
                    ..Default::default()
                },
                marker_count: 0,
                confirmed_hud: true,
                engine: Some(e),
                path: p(t),
                end: t + 60000,
                saved,
            })?;
            if i < 7 && (!established || i >= 2) {
                begin(&s, p(t + 100000), Instant::now());
            }
            release.send(())?;
            assert!(rx.recv_timeout(Duration::from_secs(4))?);
            if established && i < 2 {
                begin(&s, p(t + 100000), Instant::now());
            }
        }
        drop(q);
        worker.join().unwrap();
        let mut store = apex_store::Store::open(&cfg.db_path)?;
        let names = (0..8)
            .map(|i| {
                store
                    .review(&format!("apex-{}", i * 100000 + 10))
                    .unwrap()
                    .unwrap()
                    .game
                    .account_name
            })
            .collect::<Vec<_>>();
        if established {
            assert_eq!(names, vec!["CorrectName"; 8]);
        } else {
            assert_eq!(&names[..5], &["CorrectName"; 5]);
            assert_eq!(names[5], "WrongName");
            assert_eq!(names[7], "CorrectName");
        }
    }
    Ok(())
}
#[cfg(test)]
#[test]
fn timed_out_analyzer_does_not_block_next_save() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: dir.path().join("b.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let s = Shared::default();
    let (q, worker) = start_save_worker(&cfg, &s);
    let (release, wait) = std::sync::mpsc::channel();
    let mut rx = Some(wait);
    let mut receipts = vec![];
    for t in [10, 100010] {
        let e = crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(t);
        if let Some(wait) = rx.take() {
            assert!(e.submit_tail(
                0,
                Box::new(move || {
                    wait.recv().unwrap();
                    Ok(image::GrayImage::new(1, 1))
                })
            ));
        }
        let path = dir.path().join(format!("apex-{t}.mp4"));
        fs::write(&path, b"fixture")?;
        let (saved, receipt) = std::sync::mpsc::sync_channel(1);
        receipts.push(receipt);
        q.send(SaveJob {
            outcome: RecordingEnd::Normal,
            tails: Default::default(),
            marker_count: 0,
            confirmed_hud: true,
            engine: Some(e),
            path,
            end: t + 60000,
            saved,
        })?;
    }
    drop(q);
    assert!(!receipts[0].recv_timeout(Duration::from_secs(16))?);
    assert!(receipts[1].recv_timeout(Duration::from_secs(2))?);
    worker.join().unwrap();
    let mut store = apex_store::Store::open(&cfg.db_path)?;
    assert_eq!(
        store.review("apex-10")?.unwrap().game.status,
        "pending_analysis"
    );
    assert_eq!(
        store.review("apex-100010")?.unwrap().game.status,
        "complete"
    );
    assert!(crate::live_analyzer::late_workers() > 0);
    release.send(())?;
    let until = Instant::now() + Duration::from_secs(3);
    while crate::live_analyzer::late_workers() > 0 && Instant::now() < until {
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(crate::live_analyzer::late_workers(), 0);
    Ok(())
}

#[cfg(test)]
#[test]
fn protected_balance_survives_first_lobby_reading() -> Result<()> {
    struct Panel(Arc<std::sync::atomic::AtomicUsize>);
    impl apex_vision::summary_ocr::OcrBackend for Panel {
        fn read(&self, _: &image::GrayImage) -> std::io::Result<String> {
            Ok(format!(
                "Platinum I Total RP {}",
                self.0.load(std::sync::atomic::Ordering::SeqCst)
            ))
        }
    }
    let temp = tempfile::tempdir()?;
    let db = temp.path().join("review.db");
    let shared = Shared::default();
    bind_session_pid(&shared, 7);
    let mut store = apex_store::Store::open(&db)?;
    let sample = |id: &str, start, end, pts, src: &str| apex_store::Review {
        game: apex_store::Match {
            id: id.into(),
            account_name: "A".into(),
            started_at: start,
            ended_at: Some(end),
            mode: "ranked".into(),
            status: "complete".into(),
            capture: "live".into(),
            rp_source: src.into(),
            session_start_ms: Some(100),
            ..Default::default()
        },
        stats: Some(apex_store::Stats {
            rp_delta: Some(20),
            rank_tier: Some("Platinum I".into()),
            rank_points: pts,
            ..Default::default()
        }),
        ..Default::default()
    };
    store.save(&sample(
        "a",
        2000,
        900000,
        Some(11420),
        "verified_ranked_page",
    ))?;
    {
        let mut guard = shared.lock().unwrap();
        guard.status.match_state = "idle".into();
        guard.lobby_rp.saved("a".into(), "A".into(), 900000, None);
    }
    let pts = Arc::new(std::sync::atomic::AtomicUsize::new(11420));
    let (tx, j) = lobby_worker(db.clone(), shared.clone(), Panel(pts.clone()), 0, Some(7));
    for t in [900500, 901000, 901500, 902000] {
        let pts = pts.clone();
        tx.send((
            t,
            Box::new(move || {
                if t > 901000 {
                    pts.store(11450, std::sync::atomic::Ordering::SeqCst);
                }
                Ok(image::RgbImage::new(640, 360))
            }),
        ))
        .unwrap();
    }
    drop(tx);
    j.join().unwrap();
    store.save(&sample("b", 910000, 1800000, None, "ranked_breakdown"))?;
    let prior = store.review("a")?.unwrap();
    let next = store.review("b")?.unwrap();
    assert!(prior.game.needs_review);
    assert!(shared.lock().unwrap().lobby_rp.quarantined);
    assert_ne!(next.stats.unwrap().rank_points, Some(11470));
    Ok(())
}

#[test]
fn manual_timeout_preserves_known_identity_without_ready_notification() -> Result<()> {
    use crate::live_analyzer::LiveMatchAnalyzer as E;
    let dir = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: dir.path().join("manual.db"),
        mode: RecordingMode::FullSession,
        ..Default::default()
    };
    let s = Shared::default();
    bind_session_pid(&s, 7);
    let p = dir.path().join("apex-10000.mp4");
    fs::write(&p, b"fixture")?;
    begin(&s, p.clone(), Instant::now());
    let mut e = E::spawn_summary_named(10000, "KnownName");
    let (release, wait) = std::sync::mpsc::channel();
    let (ready, started) = std::sync::mpsc::channel();
    assert!(e.submit_tail(
        0,
        Box::new(move || {
            ready.send(()).unwrap();
            wait.recv().unwrap();
            Ok(image::GrayImage::new(1, 1))
        })
    ));
    started.recv_timeout(Duration::from_secs(2))?;
    e.seal();
    markers(&s, &p, 60000)?;
    let join = thread::spawn(move || {
        thread::sleep(Duration::from_secs(13));
        release.send(()).unwrap();
    });

    let result = persist_recording(
        Some(e),
        &cfg,
        &s,
        &p,
        70000,
        0,
        false,
        RecordingEnd::Normal,
        None,
    );
    let row = apex_store::Store::open(&cfg.db_path)?
        .review("apex-10000")?
        .unwrap();
    let g = s.lock().unwrap();
    assert!(result.is_none());
    assert_eq!(row.game.account_name, "KnownName");
    assert_eq!(row.game.status, "pending_analysis");
    assert!(row.game.needs_review);
    assert_eq!(g.status.saved_matches_count, 0);
    assert!(!g.status.live_summary_captured);
    assert_eq!(g.status.analysis, "录像待核对");
    drop(g);
    join.join().unwrap();
    Ok(())
}
#[test]
fn first_rollover_publishes_history_without_touching_live_match() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cfg = RecorderConfig {
        db_path: dir.path().join("rollover.db"),
        mode: RecordingMode::PerMatch,
        ..Default::default()
    };
    let s = Shared::default();
    bind_session_pid(&s, 7);
    let (q, worker) = start_save_worker(&cfg, &s);
    let p = dir.path().join("apex-10000.mp4");
    fs::write(&p, b"fixture")?;
    begin(&s, p.clone(), Instant::now());
    let e = crate::live_analyzer::LiveMatchAnalyzer::spawn_summary_named(10000, "KnownName");
    let (release, wait) = std::sync::mpsc::channel();
    assert!(e.submit_tail(
        0,
        Box::new(move || {
            wait.recv().unwrap();
            Ok(image::GrayImage::new(1, 1))
        })
    ));
    markers(&s, &p, 60000)?;
    let owner = s.lock().unwrap().lobby_rp.generation;
    let (saved, rx) = std::sync::mpsc::sync_channel(1);
    q.send(SaveJob {
        outcome: RecordingEnd::Normal,
        tails: TailBatch {
            owner_generation: Some(owner),
            ..Default::default()
        },
        marker_count: 0,
        confirmed_hud: true,
        engine: Some(e),
        path: p,
        end: 70000,
        saved,
    })?;
    begin(&s, dir.path().join("apex-70000.mp4"), Instant::now());
    release.send(())?;
    assert!(rx.recv_timeout(Duration::from_secs(4))?);
    drop(q);
    worker.join().unwrap();
    let g = s.lock().unwrap();
    assert_eq!(g.status.saved_matches_count, 1);
    assert_eq!(g.status.last_saved_match_id.as_deref(), Some("apex-10000"));
    assert_eq!(
        g.status.last_saved_account_name.as_deref(),
        Some("KnownName")
    );
    assert_eq!(g.lobby_rp.active.as_deref(), Some("apex-70000"));
    assert!(g.lobby_rp.pending_match.is_none());
    assert!(g.status.live_player_name.is_none());
    assert!(!g.status.live_summary_captured);
    assert_eq!(g.status.analysis, "实时识别中");
    Ok(())
}

#[cfg(any(windows, test))]
pub(crate) fn covered_frames(pts: i64, next: i64) -> usize {
    ((next - pts).max(0) * 48000 + 9_999_999) as usize / 10_000_000
}
#[cfg(any(windows, test))]
pub(crate) fn fit(
    data: &[u8],
    pitch: usize,
    (sw, sh): (u32, u32),
    (w, h): (u32, u32),
) -> Result<Vec<u8>> {
    ensure!(
        sw.min(sh).min(w).min(h) > 0
            && pitch >= sw as usize * 4
            && data.len() >= pitch * sh as usize,
        "invalid BGRA layout"
    );
    let scale = (w as f64 / sw as f64).min(h as f64 / sh as f64);
    let dw = ((sw as f64 * scale).round() as usize).clamp(1, w as usize);
    let dh = ((sh as f64 * scale).round() as usize).clamp(1, h as usize);
    let stride = w as usize * 4;
    let mut out = vec![0; stride * h as usize];
    let xmap: Vec<_> = (0..dw)
        .map(|x| x * (sw as usize - 1) / (dw - 1).max(1) * 4)
        .collect();
    for y in 0..dh {
        let src = y * (sh as usize - 1) / (dh - 1).max(1) * pitch;
        let dst = (y + (h as usize - dh) / 2) * stride + (w as usize - dw) / 2 * 4;
        if dw == sw as usize {
            out[dst..dst + dw * 4].copy_from_slice(&data[src..src + dw * 4]);
            continue;
        }
        for (pixel, &x) in out[dst..dst + dw * 4].chunks_exact_mut(4).zip(&xmap) {
            pixel.copy_from_slice(&data[src + x..src + x + 4]);
        }
    }
    Ok(out)
}
#[test]
fn restored_audio_never_queues_history() {
    for ms in (8000..19910).step_by(10) {
        assert!(covered_frames(ms * 10000, 199100000) >= 480);
    }
    assert_eq!(covered_frames(199050000, 199100000), 240);
    assert_eq!(covered_frames(200000000, 199100000), 0);
}
#[test]
fn resized_corners_and_bars() {
    let mut pixels = vec![0; 1920 * 1080 * 4];
    for (i, k) in [0, 1919, 1920 * 1079, 1920 * 1080 - 1]
        .into_iter()
        .enumerate()
    {
        pixels[k * 4] = i as u8 + 1
    }
    let out = fit(&pixels, 7680, (1920, 1080), (1280, 720)).unwrap();
    assert_eq!(
        [0, 1279, 1280 * 719, 1280 * 720 - 1].map(|k| out[k * 4]),
        [1, 2, 3, 4]
    );
    assert_eq!(
        fit(&[1; 8], 8, (2, 1), (2, 3)).unwrap(),
        [vec![0; 8], vec![1; 8], vec![0; 8]].concat()
    );
}

#[cfg(windows)]
pub(crate) fn recoverable(e: &anyhow::Error) -> bool {
    e.is::<windows::CaptureChanged>()
        || e.is::<replayed_capture::CaptureLost>()
        || e.downcast_ref::<::windows::core::Error>()
            .is_some_and(|err| replayed_capture::is_device_lost_code(err.code().0))
}

pub struct OutputGuard(Shared, PathBuf);
impl Drop for OutputGuard {
    fn drop(&mut self) {
        let mut i = self.0.lock().unwrap();
        if let Some(n) = i.exports.iter().position(|p| *p == self.1) {
            i.exports.swap_remove(n);
        }
    }
}
impl RecorderController {
    pub fn reserve_output(&self, path: PathBuf) -> Result<OutputGuard> {
        let mut i = self.0.lock().unwrap();
        ensure!(!i.status.draining, "正在安全退出或安装更新");
        ensure!(!i.exports.contains(&path), "文件正在处理");
        i.exports.push(path.clone());
        Ok(OutputGuard(self.0.clone(), path))
    }
    pub fn begin_shutdown(&self) -> Result<()> {
        self.begin_drain(false)
    }
    pub fn begin_install(&self) -> Result<()> {
        self.begin_drain(true)
    }
    fn begin_drain(&self, install: bool) -> Result<()> {
        let mut i = self.0.lock().unwrap();
        ensure!(!i.status.draining, "已在安全收尾");
        if install {
            ensure!(
                !i.feeding_scene
                    && i.start.is_none()
                    && (i.status.state == "idle"
                        || (i.status.auto
                            && matches!(i.status.state, "waiting" | "watching")
                            && i.status.match_state == "idle")),
                "更新已下载，正在进入对局或录制中，请在本局结束后重试安装"
            );
        }
        i.cancel_requested = false;
        i.status.can_cancel_shutdown = true;
        i.status.draining = true;
        i.status.shutdown_error = None;
        if i.status.state != "idle" {
            i.stop.get_or_insert(true);
            i.status.state = "stopping";
        }
        Ok(())
    }
    pub fn wait_shutdown(&self, timeout: Duration) -> Result<()> {
        let start = Instant::now();
        loop {
            {
                let mut i = self.0.lock().unwrap();
                ensure!(i.status.draining, "已取消");
                if i.cancel_requested {
                    i.status.draining = false;
                    i.status.can_cancel_shutdown = false;
                    anyhow::bail!("已取消退出")
                }
                if i.status.state == "idle" && i.exports.is_empty() {
                    i.status.can_cancel_shutdown = false;
                    if !i.retries.is_empty() {
                        i.status.draining = false;
                        let msg = format!(
                            "已取消退出，请先重试保存：{}",
                            i.retries
                                .keys()
                                .map(|p| p.display().to_string())
                                .collect::<Vec<_>>()
                                .join("、")
                        );
                        i.status.shutdown_error = Some(msg.clone());
                        anyhow::bail!(msg)
                    }
                    return Ok(());
                }
                if start.elapsed() >= timeout {
                    let mut paths = i.exports.clone();
                    paths.extend(i.pending_saves.clone());
                    paths.extend(i.status.output.clone());
                    let msg = format!(
                        "已取消退出，仍在封装或保存：{}",
                        paths
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect::<Vec<_>>()
                            .join("、")
                    );
                    i.status.can_cancel_shutdown = false;
                    i.status.draining = false;
                    i.status.shutdown_error = Some(msg.clone());
                    anyhow::bail!(msg)
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
    pub fn cancel_shutdown(&self) {
        let mut i = self.0.lock().unwrap();
        if i.status.can_cancel_shutdown {
            i.cancel_requested = true;
        }
    }
    pub fn release_shutdown(&self) {
        self.0.lock().unwrap().status.draining = false;
    }
    pub fn retry_save(&self, path: PathBuf) -> Result<()> {
        let _guard = self.reserve_output(path.clone())?;
        let (db, review) = self
            .0
            .lock()
            .unwrap()
            .retries
            .remove(&path)
            .context("没有可重试的写库记录，请从原片重新分析")?;
        let result = apex_store::Store::open(&db).and_then(|mut store| store.save(&review));
        let mut i = self.0.lock().unwrap();
        if let Err(e) = result {
            i.status
                .save_failures
                .insert(path.clone(), format!("{e:#}"));
            i.retries.insert(path, (db, review));
            return Err(e.into());
        }
        i.status.save_failures.remove(&path);
        if i.retries.is_empty() {
            i.status.shutdown_error = None;
        }
        i.status.saved_matches_count += 1;
        Ok(())
    }
}
#[test]
fn download_race_and_export_shutdown() {
    let c = RecorderController::default();
    let export = c.reserve_output("clip.mp4".into()).unwrap();
    c.0.lock().unwrap().status.state = "recording";
    c.begin_shutdown().unwrap();
    assert_eq!(c.0.lock().unwrap().stop, Some(true));
    assert!(c.reserve_output("new".into()).is_err());
    c.0.lock().unwrap().status.state = "idle";
    assert!(c.start_auto_watch(Default::default()).is_err());
    assert!(
        c.wait_shutdown(Duration::ZERO)
            .unwrap_err()
            .to_string()
            .contains("clip.mp4")
    );
    drop(export);
    c.begin_shutdown().unwrap();
    c.cancel_shutdown();
    assert!(c.wait_shutdown(Duration::ZERO).is_err());
    c.begin_shutdown().unwrap();
    c.wait_shutdown(Duration::ZERO).unwrap();
}
pub fn check_space(output: &std::path::Path, db: &std::path::Path) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDiskFreeSpaceExW(
                dir: *const u16,
                available: *mut u64,
                total: *mut u64,
                free: *mut u64,
            ) -> i32;
        }
        for (dir, min) in [(output, 512u64), (db.parent().unwrap_or(db), 64)] {
            let root = dir
                .ancestors()
                .find(|p| p.is_dir())
                .unwrap_or(std::path::Path::new("."));
            let wide: Vec<_> = root.as_os_str().encode_wide().chain([0]).collect();
            let mut bytes = 0;
            // SAFETY: terminated path, writable u64, both optional outputs omitted.
            if unsafe {
                GetDiskFreeSpaceExW(
                    wide.as_ptr(),
                    &mut bytes,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            } == 0
            {
                return Err(std::io::Error::last_os_error())
                    .context(format!("无法检查 {}", root.display()));
            }
            ensure!(
                bytes >= min * 1024 * 1024,
                "{} 剩余空间不足 {min} MiB，已停止写入",
                dir.display()
            );
        }
    }
    #[cfg(not(windows))]
    let _ = (output, db);
    Ok(())
}

#[test]
fn stale_save_can_retry_without_overwriting_current_match() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("apex-10000.mp4");
    fs::write(&path, b"video")?;
    let cfg = RecorderConfig {
        db_path: dir.path().join("missing/db.sqlite"),
        ..Default::default()
    };
    let s = Shared::default();
    let current = dir.path().join("next.mp4");
    s.lock().unwrap().status.output = Some(current.clone());
    persist_evidence(
        Some(crate::live_analyzer::LiveMatchAnalyzer::spawn_empty(10000)),
        &cfg,
        &s,
        &path,
        80000,
        1,
        true,
    );
    let c = RecorderController(s);
    assert!(c.status_snapshot().save_failures.contains_key(&path));
    assert_eq!(c.status_snapshot().output, Some(current));
    fs::create_dir(dir.path().join("missing"))?;
    let sidecar = path.with_extension("bookmarks.json");
    fs::write(&sidecar, br#"[[1200,"mark"],[2400,"mark"]]"#)?;
    c.begin_shutdown()?;
    assert!(c.wait_shutdown(Duration::ZERO).is_err());
    c.retry_save(path)?;
    fs::remove_file(sidecar)?;
    let review = apex_store::Store::open(&cfg.db_path)?
        .review("apex-10000")?
        .unwrap();
    let marks: Vec<_> = review
        .combat_events
        .iter()
        .filter(|e| e.kind == "bookmark")
        .collect();
    assert_eq!(marks.len(), 2);
    assert!(marks.iter().all(|e| !e.counted));
    assert_ne!(marks[0].id, marks[1].id);
    assert!(c.status_snapshot().save_failures.is_empty());
    assert!(
        apex_store::Store::open(&cfg.db_path)?
            .review("apex-10000")?
            .is_some()
    );
    Ok(())
}
#[cfg(windows)]
#[test]
fn device_loss_survives_sample_and_mux_context() {
    for stage in ["Map", "WriteSample", "Finalize"] {
        let error =
            ::windows::core::Error::from_hresult(::windows::core::HRESULT(0x887A0005u32 as i32));
        assert!(recoverable(&anyhow::Error::new(error).context(stage)));
    }
    assert!(!recoverable(&anyhow::Error::new(
        ::windows::core::Error::from_hresult(::windows::core::HRESULT(0x80070070u32 as i32))
    )));
}

#[test]
fn install_never_stops_a_match_or_races_scene_admission() {
    let c = RecorderController::default();
    for (state, phase) in [
        ("starting", "idle"),
        ("watching", "countdown"),
        ("recording", "in_match"),
    ] {
        {
            let mut i = c.0.lock().unwrap();
            i.status.auto = true;
            i.status.state = state;
            i.status.match_state = phase.into();
        }
        assert!(c.begin_install().is_err());
        assert_eq!(c.0.lock().unwrap().stop, None);
    }
    {
        let mut i = c.0.lock().unwrap();
        i.status.state = "watching";
        i.status.match_state = "idle".into();
    }
    let scene = SceneAdmission::enter(&c.0).unwrap();
    assert!(c.begin_install().is_err());
    assert_eq!(c.0.lock().unwrap().stop, None);
    drop(scene);
    c.begin_install().unwrap();
    assert!(SceneAdmission::enter(&c.0).is_none());
}
#[test]
fn install_cancel_or_timeout_never_stops_idle_recorder() {
    let c = RecorderController::default();
    let _output = c.reserve_output("clip.mp4".into()).unwrap();
    for cancel in [true, false] {
        c.begin_install().unwrap();
        if cancel {
            c.cancel_shutdown()
        }
        assert!(c.wait_shutdown(Duration::ZERO).is_err());
        assert_eq!(c.0.lock().unwrap().stop, None);
    }
}
