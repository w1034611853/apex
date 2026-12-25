//! Frame-based Apex Legends recognition. Use SceneMatcher::new(None) and feed
//! classified frames to matches::MatchTracker in timestamp order. For combat,
//! pass banner and spectator crops to detect::Detector, accumulate observations
//! with events::EventTracker and apply derive::derive to its events and intervals.
pub mod control_feed;
pub mod cv;
pub mod derive;
pub mod detect;
pub mod errors;
pub mod events;
pub mod icon_detect;
pub mod layout;
pub mod matches;
pub mod mixtape;
pub mod models;
pub mod profile;
pub mod scene;
pub use scene::{SceneFrame, SceneMatcher};

/// Load the Apex HUD templates shipped in this workspace.
pub fn load_default_profile() -> anyhow::Result<profile::Profile> {
    profile::load_profile(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates/apex/icons"),
    )
}
