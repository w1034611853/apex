use anyhow::Result;
use apex_events::SceneFrame;
use apex_recorder::*;
use std::{sync::mpsc::Receiver, time::Duration};
fn fixture() -> Result<(tempfile::TempDir, Session<FileSink>, Receiver<Status>)> {
    let d = tempfile::tempdir()?;
    let p = d.path();
    let config = RecorderConfig {
        db_path: p.join("games.db"),
        output_dir: p.into(),
        map_pack: std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packs/schema/map-pack.example.json"),
        reference_map: p.join("map.png"),
        ..Default::default()
    };
    image::GrayImage::new(128, 128).save(&config.reference_map)?;
    let mut sink = FileSink(Default::default());
    for name in ["one", "two"] {
        let dir = p.join(name);
        std::fs::create_dir(&dir)?;
        image::RgbImage::new(640, 360).save(dir.join("000.png"))?;
        sink.0.push_back(dir);
    }
    let (q, rx) = Queue::spawn(config);
    Ok((d, Session::new(sink, 100000, q)?, rx))
}
fn complete(rx: &Receiver<Status>, id: &str) -> Result<()> {
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(15))?,
        Status::Analyzing(_)
    ));
    for status in [Status::Completed {
        match_id: id.into(),
    }] {
        assert_eq!(rx.recv_timeout(Duration::from_secs(15))?, status)
    }
    Ok(())
}
#[test]
fn lifecycle() -> Result<()> {
    let (d, mut s, rx) = fixture()?;
    assert_eq!(s.state(), State::Idle);
    s.feed(0, &SceneFrame::new("pre_match"), None)?;
    assert_eq!(s.state(), State::Countdown);
    s.feed(1000, &SceneFrame::new("in_match_hud"), None)?;
    assert_eq!(s.state(), State::InMatch);
    s.bookmark(1623)?;
    let mut summary = SceneFrame::new("other");
    summary.match_context = true;
    s.feed(2000, &summary, None)?;
    assert_eq!(s.state(), State::TentativeEnd);
    for t in 3..5 {
        s.feed(t * 1000, &SceneFrame::new("lobby"), None)?;
    }
    let job = s.feed(5000, &SceneFrame::new("lobby"), None)?.unwrap();
    assert_eq!(job.bookmarks, [1623]);
    assert_eq!(s.state(), State::Idle);
    assert_eq!(rx.recv()?, Status::Queued);
    complete(&rx, "apex-100000")?;
    let review = apex_store::Store::open(d.path().join("games.db"))?
        .review("apex-100000")?
        .unwrap();
    assert_eq!(review.game.ended_at, Some(103000));
    assert_eq!(review.game.video_path.as_deref(), job.path.to_str());
    Ok(())
}
#[test]
fn split_and_defer() -> Result<()> {
    let (_d, mut s, rx) = fixture()?;
    s.feed(0, &SceneFrame::new("in_match_hud"), None)?;
    let mut summary = SceneFrame::new("summary");
    summary.match_context = true;
    s.feed(11000, &summary, None)?;
    let first = s.feed(12000, &SceneFrame::legend_select(), None)?.unwrap();
    assert_eq!(rx.recv()?, Status::Queued);
    s.feed(13000, &SceneFrame::new("in_match_hud"), None)?;
    assert_eq!(s.state(), State::InMatch);
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(50)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ));
    let second = s.finish(15000)?.unwrap();
    assert_ne!(first.path, second.path);
    assert_eq!(first.ended_at, second.started_at);
    assert_eq!(rx.recv()?, Status::Queued);
    complete(&rx, "apex-100000")?;
    complete(&rx, "apex-112000")
}

#[test]
#[ignore = "requires ffmpeg on PATH with libx264"]
fn muxed_video_end_to_end() -> Result<()> {
    let d = tempfile::tempdir()?;
    let p = d.path();
    let c = RecorderConfig {
        db_path: p.join("games.db"),
        output_dir: p.into(),
        map_pack: std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../packs/schema/map-pack.example.json"),
        reference_map: p.join("map.png"),
        ..Default::default()
    };
    image::GrayImage::new(128, 128).save(&c.reference_map)?;
    let video = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=size=640x360:rate=4:duration=2",
            "-c:v",
            "libx264",
            "-g",
            "4",
            "-bf",
            "0",
            "-movflags",
            "frag_keyframe+empty_moov+default_base_moof",
            "-f",
            "mp4",
            "-",
        ])
        .output()?;
    assert!(video.status.success());
    let (sink, reader) = FragmentSink::spawn(&c, 100000, std::io::Cursor::new(video.stdout))?;
    reader.join().unwrap()?;
    let (q, rx) = Queue::spawn(c);
    let mut s = Session::new(sink, 100000, q)?;
    s.feed(0, &SceneFrame::new("in_match_hud"), None)?;
    assert!(s.finish(2000)?.unwrap().path.is_file());
    assert_eq!(rx.recv()?, Status::Queued);
    complete(&rx, "apex-100000")
}

#[test]
fn scene_sampling_and_hud_resume() -> Result<()> {
    let (_d, mut s, rx) = fixture()?;
    let mut samples = vec![
        (
            0,
            apex_events::cv::Image::new(640, 360, 1, vec![0; 640 * 360])?,
        ),
        (100, apex_events::cv::Image::new(1, 1, 1, vec![0])?),
    ]
    .into_iter();
    s.poll(&mut samples)?;
    s.poll(&mut samples)?;
    s.feed(1000, &SceneFrame::new("lobby"), None)?;
    for t in 2..=5 {
        s.feed(t * 1000, &SceneFrame::new("in_match_hud"), None)?;
    }
    s.bookmark(5234)?;
    let job = s.finish(6000)?.unwrap();
    assert_eq!(job.started_at, 102000);
    assert_eq!(job.bookmarks, [3234]);
    assert_eq!(rx.recv()?, Status::Queued);
    complete(&rx, "apex-102000")
}

#[test]
fn empty_decode_keeps_recording_and_reports_failure() -> Result<()> {
    let (dir, mut session, rx) = fixture()?;
    std::fs::remove_file(dir.path().join("one/000.png"))?;
    session.feed(0, &SceneFrame::new("in_match_hud"), None)?;
    let job = session.finish(2000)?.unwrap();
    assert_eq!(rx.recv()?, Status::Queued);
    assert!(matches!(rx.recv()?, Status::Analyzing(_)));
    assert!(
        matches!(rx.recv_timeout(Duration::from_secs(5))?,Status::Failed{error} if error.contains("no frames"))
    );
    let saved = apex_store::Store::open(dir.path().join("games.db"))?
        .review("apex-100000")?
        .unwrap();
    assert_eq!(saved.game.status, "failed");
    assert_eq!(saved.game.video_path.as_deref(), job.path.to_str());
    Ok(())
}
