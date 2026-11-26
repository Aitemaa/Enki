//! Zero-dependency core domain crate for Kalab.

pub mod color;
pub mod recipe;
pub mod storage;
pub mod theme;

pub const APP_NAME: &str = "Kalab";
pub const APP_ID: &str = "kalab";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
