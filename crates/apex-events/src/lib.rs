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
    profile::load_profile(crate::template_dir("icons"))
}

pub fn resource_dirs(relative: &str) -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(root) = exe.parent() {
            dirs.push(root.join(relative));
            dirs.push(root.join("resources").join(relative));
            dirs.extend(root.ancestors().skip(1).map(|p| p.join(relative)));
        }
    }
    if let Ok(root) = std::env::current_dir() {
        dirs.extend(root.ancestors().map(|p| p.join(relative)));
    }
    dirs.push(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(relative),
    );
    dirs
}

pub fn template_dir(kind: &str) -> std::path::PathBuf {
    let relative = format!("templates/apex/{kind}");
    let mut dirs = vec![];
    if let Some(root) = std::env::var_os("APEX_TEMPLATES_DIR") {
        let root = std::path::PathBuf::from(root);
        dirs.extend([root.join(kind), root.join("apex").join(kind)]);
        if root.ends_with(kind) {
            dirs.push(root);
        }
    }
    dirs.extend(resource_dirs(&relative));
    dirs.into_iter()
        .find(|p| p.is_dir())
        .unwrap_or_else(|| embedded_templates().join(kind))
}

fn embedded_templates() -> &'static std::path::Path {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = tempfile::tempdir().expect("temporary template directory");
        let files: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/assets.rs"));
        for (name, data) in files {
            let path = dir.path().join(name);
            std::fs::create_dir_all(path.parent().unwrap()).expect("template directory");
            std::fs::write(path, data).expect("embedded template");
        }
        dir
    })
    .path()
}

#[test]
fn embedded_assets_load_without_checkout() -> anyhow::Result<()> {
    let root = embedded_templates();
    SceneMatcher::new(Some(&root.join("scene")))?;
    profile::load_profile(root.join("icons"))?;
    Ok(())
}
