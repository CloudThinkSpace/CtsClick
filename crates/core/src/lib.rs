//! CtsClick core — platform-independent business logic.
//!
//! This crate holds the menu model, configuration and file-system
//! operations that power the Finder context menu. It intentionally has
//! *no* AppKit dependency so it can be unit-tested and reused from the
//! Finder extension, the CLI and the app.

pub mod config;
pub mod editor;
pub mod ipc;
pub mod menu;
pub mod ops;
pub mod terminal;

pub use config::Config;
pub use menu::{MenuItem, MenuSpec};
