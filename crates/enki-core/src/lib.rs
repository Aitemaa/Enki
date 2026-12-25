//! Zero-dependency core domain crate for Enki Darkroom.

pub mod actions;
pub mod color;
pub mod curve;
pub mod history;
pub mod local;
pub mod lut;
pub mod preset;
pub mod recipe;
pub mod slider;
pub mod storage;
pub mod theme;
pub mod viewport;

pub const APP_NAME: &str = "Enki Darkroom";
pub const APP_SHORT_NAME: &str = "Enki";
pub const APP_ID: &str = "enki";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
