use std::path::PathBuf;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Idle,
    Countdown,
    InMatch,
    Spectating,
    TentativeEnd,
}
#[derive(Debug, Clone)]
pub struct CompletedRecording {
    pub path: PathBuf,
    pub summary: Option<PathBuf>,
    /// Unix milliseconds.
    pub started_at: i64,
    pub ended_at: i64,
    /// Milliseconds relative to the logical match start.
    pub confirmed_hud: bool,
    pub bookmarks: Vec<u64>,
}
