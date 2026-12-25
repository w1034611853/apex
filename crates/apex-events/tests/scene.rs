use apex_events::{
    cv::{self, Image},
    layout::Layout,
    SceneMatcher,
};
use serde_json::{json, Value};
pub fn screen(file: &str) -> Image<u8> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures/matches");
    let d: Value =
        serde_json::from_slice(&std::fs::read(dir.join("screens.json")).unwrap()).unwrap();
    let a = cv::read_png(&dir.join(file), true).unwrap();
    let mut frame = Image::new(640, 360, 1, vec![0; 640 * 360]).unwrap();
    let mut row = 0;
    for r in d["rois"].as_array().unwrap() {
        let [x, y, w, h] = [1, 2, 3, 4].map(|i| r[i].as_u64().unwrap() as usize);
        for yy in 0..h {
            frame.data[(y + yy) * 640 + x..(y + yy) * 640 + x + w]
                .copy_from_slice(&a.data[(row + yy) * a.width..(row + yy) * a.width + w]);
        }
        row += h;
    }
    frame
}
#[test]
fn loading_border_false_positives_cannot_split_a_visible_match() {
    let det = SceneMatcher::new(None).unwrap();
    let image = screen("ranked_20261107_0815.png");
    for full in [true, false] {
        let scene = det.classify_frame(&image, Layout::default(), full).unwrap();
        assert!(scene.scores["ranked_chevron"] >= 0.75);
        assert!(scene.scores["wildcard_footer"] >= 0.75);
        assert_eq!(scene.kind, "in_match_hud");
        let mut tracker = apex_events::matches::MatchTracker::new(1.).unwrap();
        tracker.feed(0., &scene).unwrap();
        // Even persistent map geometry must not end a match whose HUD remains visible.
        for t in 1..=10 {
            assert!(tracker.feed(f64::from(t), &scene).unwrap().is_empty());
        }
        tracker.finish(11.).unwrap();
        assert_eq!(json!(tracker.matches), json!([{ "start": 0., "end": 11. }]));
        assert!(tracker.events.iter().all(|e| e.reason != "next_match"));
    }
}
