//! Zero-dependency core domain crate for Kalab.

pub mod actions;
pub mod color;
pub mod curve;
pub mod history;
pub mod lut;
pub mod preset;
pub mod recipe;
pub mod slider;
pub mod storage;
pub mod theme;
pub mod viewport;

pub const APP_NAME: &str = "Kalab";
pub const APP_ID: &str = "kalab";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
