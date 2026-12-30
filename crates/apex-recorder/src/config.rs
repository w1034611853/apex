use apex_vision::geometry::AspectMode;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum RecordingMode {
    PerMatch,
    FullSession,
    ManualReplay,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RecorderConfig {
    pub target_process: String,
    pub mode: RecordingMode,
    pub output_dir: PathBuf,
    pub db_path: PathBuf,
    pub map_pack: PathBuf,
    pub reference_map: PathBuf,
    pub system_fallback: bool,
    pub microphone: bool,
    pub fps: u32,
    pub resolution: (u32, u32),
    #[serde(default)]
    pub aspect_mode: AspectMode,
    pub auto_analyze: bool,
    pub pre_roll_secs: u32,
    pub pause_analysis_during_match: bool,
}
impl Default for RecorderConfig {
    fn default() -> Self {
        Self {
            target_process: "r5apex_dx12.exe".into(),
            mode: RecordingMode::PerMatch,
            output_dir: "recordings".into(),
            db_path: "matches.sqlite".into(),
            map_pack: PathBuf::new(),
            reference_map: PathBuf::new(),
            system_fallback: false,
            microphone: false,
            fps: 60,
            resolution: (1920, 1080),
            aspect_mode: AspectMode::Auto,
            auto_analyze: true,
            pre_roll_secs: 5,
            pause_analysis_during_match: true,
        }
    }
}
#[derive(Debug, Serialize)]
pub struct PlatformCapabilities {
    pub offline_only: bool,
    pub zero_copy_wgc_mft: bool,
}
impl PlatformCapabilities {
    pub fn current() -> Self {
        #[cfg(windows)]
        let available = crate::windows::supported();
        #[cfg(not(windows))]
        let available = false;
        Self {
            offline_only: !cfg!(windows),
            zero_copy_wgc_mft: available,
        }
    }
}

#[test]
fn ffmpeg_search_order() {
    use replayed_media::binaries::ffmpeg_candidates;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let path = root.join("tools");
    let candidates = ffmpeg_candidates(root, Some(path.as_os_str()));
    for dir in [
        path,
        root.join("resources"),
        root.join("bin"),
        root.to_owned(),
    ] {
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(format!("ffmpeg{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&file, b"stub").unwrap();
        assert_eq!(
            candidates
                .iter()
                .find(|p| p.starts_with(root) && p.is_file()),
            Some(&file)
        );
    }
}
