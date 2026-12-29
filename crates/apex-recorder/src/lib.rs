//! Run Session on the scene consumer, never on the WGC callback.
//! All input times are milliseconds from a shared monotonic capture clock.
pub mod clipper;
pub mod config;
pub mod highlight;
pub mod session;
pub mod state;
#[cfg(windows)]
pub mod windows;
pub mod worker;
pub use config::*;
pub use session::*;
pub use state::*;
pub use worker::*;
mod fragments;
pub use fragments::FragmentSink;
mod controller;
pub use controller::*;

#[cfg(windows)]
mod mf_writer;

pub mod batch_import;
#[cfg_attr(not(windows), allow(dead_code))]
mod live_analyzer;
pub mod simulator;
mod trajectory;
