#![cfg(not(windows))]
use apex_recorder::*;
use std::{
    thread,
    time::{Duration, Instant},
};

fn wait(c: &RecorderController, state: &str) -> RecorderStatus {
    let start = Instant::now();
    loop {
        let s = c.status();
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "waiting for {state}, got {} {:?}",
            s.state,
            s.last_error
        );
        if s.state == state {
            return s;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn watch_excludes_other_runs_and_can_stop() {
    let c = RecorderController::default();
    c.start_auto_watch(Default::default()).unwrap();
    assert!(c.start_manual_recording(Default::default()).is_err());
    assert!(c.add_bookmark("outside".into()).is_err());
    c.stop_manual_recording(false).unwrap();
    assert!(wait(&c, "idle").output.is_none());
}

#[test]
#[ignore = "requires ffmpeg and ffprobe"]
fn manual_stub_writes_playable_mp4_and_labels() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let c = RecorderController::default();
    c.start_manual_recording(RecorderConfig {
        output_dir: dir.path().into(),
        db_path: dir.path().join("test.sqlite"),
        ..Default::default()
    })?;
    wait(&c, "recording");
    c.add_bookmark("高光".into())?;
    thread::sleep(Duration::from_millis(200));
    c.stop_manual_recording(false)?;
    let s = wait(&c, "idle");
    assert_eq!(s.last_error, None);
    assert_eq!(s.saved_matches_count, 1);
    let saved = apex_store::Store::open(dir.path().join("test.sqlite"))?
        .review(s.last_saved_match_id.as_deref().unwrap())?;
    assert!(saved.is_some());
    let deadline = Instant::now() + Duration::from_secs(30);
    while c.status().analysis != "已完成" {
        assert!(
            Instant::now() < deadline && c.status().last_error.is_none(),
            "{:?}",
            c.status().last_error
        );
        thread::sleep(Duration::from_millis(20));
    }
    let path = s.output.unwrap();
    let marks: Vec<(u64, String)> =
        serde_json::from_slice(&std::fs::read(path.with_extension("bookmarks.json"))?)?;
    assert_eq!(marks[0].1, "高光");
    assert!(
        std::process::Command::new("ffprobe")
            .args(["-v", "error"])
            .arg(path)
            .status()?
            .success()
    );
    Ok(())
}
