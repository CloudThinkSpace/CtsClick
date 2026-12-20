//! Configuration loading / persistence.
//!
//! The config is JSON at `~/Library/Application Support/CtsClick/config.json`.
//! The Finder extension watches its mtime and hot-reloads when it changes,
//! so the user can edit the file while the extension is live.

use crate::menu::{Action, MenuItem, MenuSpec, NewFileTemplate, Visibility};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Version of the schema; bumped when the shape changes incompatibly.
pub const SCHEMA_VERSION: u32 = 1;

/// Default JSON config shipped with the app.
pub const DEFAULT_CONFIG_JSON: &str = include_str!("../default-config.json");

/// The application support directory for CtsClick.
///
/// This is the *shared, real* location. The host app (unsandboxed) writes
/// here. The sandboxed extension is granted an absolute-path exception to
/// this same directory, so both processes agree on the config location.
pub fn config_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default())
        .join("Library")
        .join("Application Support")
        .join("CtsClick")
}

/// Candidate config locations, tried in order.
///
/// 1. The real shared location (where the host app writes).
/// 2. The sandbox container's `Library/Application Support` (where a
///    sandboxed extension's `$HOME` is redirected).
pub fn config_candidates() -> Vec<PathBuf> {
    let mut v = vec![config_dir().join("config.json")];
    if let Some(home) = std::env::var_os("HOME") {
        // If we're inside a container, `$HOME` already points there, so this
        // duplicates the first candidate; that's fine.
        v.push(
            PathBuf::from(home)
                .join("Library/Application Support/CtsClick/config.json"),
        );
    }
    v
}

/// Canonical path to the config file.
pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub schema: u32,
    /// Menus and file templates.
    pub menu: MenuSpec,
    /// Directories to monitor for the "new file" quick actions.
    #[serde(default)]
    pub monitored: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        // The embedded default is a complete `Config` document.
        serde_json::from_str(DEFAULT_CONFIG_JSON)
            .expect("embedded default config must be valid")
    }
}

impl Config {
    /// Load config from disk, falling back to the built-in default if the
    /// file is missing or unreadable.
    ///
    /// Tries each [`config_candidates`] path in order, so the shared
    /// (app-written) and container (extension-scoped) locations both work.
    pub fn load() -> Self {
        for path in config_candidates() {
            if path.exists() {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    if let Ok(cfg) = Self::parse(&text) {
                        return cfg;
                    }
                }
            }
        }
        log::info!("no usable config found; using built-in default");
        Config::default()
    }

    pub fn load_from(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).unwrap_or_else(|e| {
                log::warn!("config parse failed ({e}); using default");
                Config::default()
            }),
            Err(e) => {
                log::info!("no config at {path:?} ({e}); using default");
                Config::default()
            }
        }
    }

    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let cfg: Config = serde_json::from_str(text)
            .map_err(|e| ConfigError::Parse(e.to_string()))?;
        if cfg.schema > SCHEMA_VERSION {
            return Err(ConfigError::Schema(cfg.schema));
        }
        Ok(cfg)
    }

    /// Persist the config, creating the directory if needed.
    pub fn save(&self) -> Result<(), ConfigError> {
        let dir = config_dir();
        std::fs::create_dir_all(&dir)
            .map_err(|e| ConfigError::Io(e.to_string()))?;
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| ConfigError::Parse(e.to_string()))?;
        std::fs::write(config_path(), text).map_err(|e| ConfigError::Io(e.to_string()))
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("config parse error: {0}")]
    Parse(String),
    #[error("unsupported schema version: {0}")]
    Schema(u32),
    #[error("io error: {0}")]
    Io(String),
}

/// Build a starter config with the full default menu set, mirroring the
/// most commonly used iRightMouse features.
pub fn default_menu() -> MenuSpec {
    MenuSpec {
        items: vec![
            MenuItem {
                action: Action::NewFile,
                title: "New file".into(),
                icon: Some("doc.badge.plus".into()),
                shortcut: None,
                visibility: Some(Visibility::BackgroundOnly),
                terminal: None,
                editor: None,
            },
            MenuItem {
                action: Action::NewFolder,
                title: "New folder".into(),
                icon: Some("folder.badge.plus".into()),
                shortcut: Some("n".into()),
                visibility: Some(Visibility::BackgroundOnly),
                terminal: None,
                editor: None,
            },
            MenuItem {
                action: Action::CopyPosixPath,
                title: "Copy path".into(),
                icon: Some("doc.on.doc".into()),
                shortcut: None,
                visibility: Some(Visibility::RequiresSelection),
                terminal: None,
                editor: None,
            },
            MenuItem {
                action: Action::CopyFileUrl,
                title: "Copy file URL".into(),
                icon: Some("link".into()),
                shortcut: None,
                visibility: Some(Visibility::RequiresSelection),
                terminal: None,
                editor: None,
            },
            MenuItem {
                action: Action::CopyFileNames,
                title: "Copy names".into(),
                icon: Some("textformat.abc".into()),
                shortcut: None,
                visibility: Some(Visibility::RequiresSelection),
                terminal: None,
                editor: None,
            },
            MenuItem {
                action: Action::OpenInTerminal,
                title: "Open in Terminal".into(),
                icon: Some("terminal".into()),
                shortcut: None,
                visibility: Some(Visibility::Always),
                terminal: None,
                editor: None,
            },
            MenuItem {
                action: Action::OpenInEditor,
                title: "Open in Editor".into(),
                icon: Some("pencil.and.outline".into()),
                shortcut: None,
                visibility: Some(Visibility::FilesOnly),
                terminal: None,
                editor: None,
            },
            MenuItem {
                action: Action::CompressToZip,
                title: "Compress to ZIP".into(),
                icon: Some("archivebox".into()),
                shortcut: None,
                visibility: Some(Visibility::RequiresSelection),
                terminal: None,
                editor: None,
            },
            MenuItem {
                action: Action::MoveToTrash,
                title: "Move to Trash".into(),
                icon: Some("trash".into()),
                shortcut: None,
                visibility: Some(Visibility::RequiresSelection),
                terminal: None,
                editor: None,
            },
            MenuItem {
                action: Action::ShowInfo,
                title: "Get Info".into(),
                icon: Some("info.circle".into()),
                shortcut: None,
                visibility: Some(Visibility::RequiresSelection),
                terminal: None,
                editor: None,
            },
        ],
        new_file_templates: vec![
            NewFileTemplate {
                name: "新建文本.txt".into(),
                content: None,
                icon: Some("doc".into()),
            },
            NewFileTemplate {
                name: "笔记.md".into(),
                content: Some("# Notes\n".into()),
                icon: Some("doc.richtext".into()),
            },
            NewFileTemplate {
                name: "新建数据.json".into(),
                content: Some("{\n  \n}\n".into()),
                icon: Some("curlybraces".into()),
            },
            NewFileTemplate {
                name: "新建页面.html".into(),
                content: Some("<!doctype html>\n<html>\n<head>\n<meta charset=\"utf-8\">\n<title>New page</title>\n</head>\n<body>\n\n</body>\n</html>\n".into()),
                icon: Some("globe".into()),
            },
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_valid() {
        let c = Config::default();
        assert_eq!(c.schema, SCHEMA_VERSION);
        assert!(!c.menu.items.is_empty());
        assert!(!c.menu.new_file_templates.is_empty());
    }

    #[test]
    fn parses_default_json() {
        let c = Config::parse(DEFAULT_CONFIG_JSON).unwrap();
        assert_eq!(c.schema, SCHEMA_VERSION);
    }

    #[test]
    fn rejects_future_schema() {
        let mut c = Config::default();
        c.schema = 999;
        let json = serde_json::to_string(&c).unwrap();
        assert!(matches!(
            Config::parse(&json),
            Err(ConfigError::Schema(999))
        ));
    }
}
