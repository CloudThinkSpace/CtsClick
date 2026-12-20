//! Which application "Open in Editor" uses.
//!
//! `open -e` always opens TextEdit. The setting here chooses a different
//! editor: a built-in preset, any application bundle path, or a custom
//! command. It is stored in the `editor` field of the menu item's config,
//! mirroring [`crate::terminal::TerminalSetting`].

use serde::{Deserialize, Serialize};
use std::path::Path;

/// The editor used by [`crate::menu::Action::OpenInEditor`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EditorSetting {
    /// A built-in preset, by key (see [`preset`]).
    Preset(String),
    /// Any application: a bundle path (`/Applications/Zed.app`), or a bundle
    /// name used with `open -a` (`Zed`).
    App(String),
    /// A shell command run via `sh -c`; `{file}` is replaced by the
    /// shell-quoted target, `{dir}` by its directory.
    Custom(String),
}

impl EditorSetting {
    /// Parse the `editor` config value: `"vscode"` is a preset, `"app:…"`
    /// names an application, `"cmd:…"` is a custom command.
    pub fn from_config(value: &str) -> Self {
        let value = value.trim();
        if let Some(cmd) = value.strip_prefix("cmd:") {
            EditorSetting::Custom(cmd.trim().to_string())
        } else if let Some(app) = value.strip_prefix("app:") {
            EditorSetting::App(app.trim().to_string())
        } else {
            EditorSetting::Preset(value.to_string())
        }
    }

    /// The config value for an application bundle path (`/Applications/X.app`
    /// → `app:/Applications/X.app`).
    pub fn app_value(app: &str) -> String {
        format!("app:{app}")
    }
}

/// An editor application CtsClick knows how to launch.
#[derive(Debug, Clone, Copy)]
pub struct EditorPreset {
    /// Stable key stored in the config.
    pub key: &'static str,
    /// Display name.
    pub label: &'static str,
    /// Bundle names to look for under `/Applications` (first match wins).
    pub app_names: &'static [&'static str],
    /// `open` arguments before the file path.
    open_args: &'static [&'static str],
}

/// Built-in presets, in the order the settings UI lists them.
pub const PRESETS: &[EditorPreset] = &[
    EditorPreset {
        key: "textedit",
        label: "文本编辑（TextEdit）",
        app_names: &["TextEdit"],
        open_args: &[],
    },
    EditorPreset {
        key: "xcode",
        label: "Xcode",
        app_names: &["Xcode"],
        open_args: &[],
    },
    EditorPreset {
        key: "vscode",
        label: "Visual Studio Code",
        app_names: &["Visual Studio Code", "Visual Studio Code - Insiders"],
        open_args: &[],
    },
    EditorPreset {
        key: "cursor",
        label: "Cursor",
        app_names: &["Cursor"],
        open_args: &[],
    },
    EditorPreset {
        key: "zed",
        label: "Zed",
        app_names: &["Zed", "Zed Preview"],
        open_args: &[],
    },
    EditorPreset {
        key: "sublime",
        label: "Sublime Text",
        app_names: &["Sublime Text"],
        open_args: &[],
    },
    EditorPreset {
        key: "bbedit",
        label: "BBEdit",
        app_names: &["BBEdit"],
        open_args: &[],
    },
    EditorPreset {
        key: "nova",
        label: "Nova",
        app_names: &["Nova"],
        open_args: &[],
    },
    EditorPreset {
        key: "androidstudio",
        label: "Android Studio",
        app_names: &["Android Studio"],
        open_args: &[],
    },
    EditorPreset {
        key: "goland",
        label: "GoLand",
        app_names: &["GoLand"],
        open_args: &[],
    },
    EditorPreset {
        key: "webstorm",
        label: "WebStorm",
        app_names: &["WebStorm"],
        open_args: &[],
    },
    EditorPreset {
        key: "rider",
        label: "Rider",
        app_names: &["Rider"],
        open_args: &[],
    },
    EditorPreset {
        key: "clion",
        label: "CLion",
        app_names: &["CLion"],
        open_args: &[],
    },
    EditorPreset {
        key: "phpstorm",
        label: "PhpStorm",
        app_names: &["PhpStorm"],
        open_args: &[],
    },
    EditorPreset {
        key: "rubymine",
        label: "RubyMine",
        app_names: &["RubyMine"],
        open_args: &[],
    },
    EditorPreset {
        key: "datagrip",
        label: "DataGrip",
        app_names: &["DataGrip"],
        open_args: &[],
    },
    EditorPreset {
        key: "eclipse",
        label: "Eclipse",
        app_names: &["Eclipse"],
        open_args: &[],
    },
    EditorPreset {
        key: "texstudio",
        label: "TeXstudio",
        app_names: &["TeXstudio"],
        open_args: &[],
    },
    EditorPreset {
        key: "typora",
        label: "Typora",
        app_names: &["Typora"],
        open_args: &[],
    },
    EditorPreset {
        key: "obsidian",
        label: "Obsidian",
        app_names: &["Obsidian"],
        open_args: &[],
    },
    EditorPreset {
        key: "intellij",
        label: "IntelliJ IDEA",
        app_names: &["IntelliJ IDEA", "IntelliJ IDEA CE"],
        open_args: &[],
    },
    EditorPreset {
        key: "pycharm",
        label: "PyCharm",
        app_names: &["PyCharm", "PyCharm CE"],
        open_args: &[],
    },
];

/// The presets whose application is installed, in list order.
pub fn installed_presets() -> impl Iterator<Item = &'static EditorPreset> {
    PRESETS.iter().filter(|p| is_installed(p))
}

/// Look up a preset by config key.
pub fn preset(key: &str) -> Option<&'static EditorPreset> {
    PRESETS.iter().find(|p| p.key == key)
}

/// The installed application bundle for a preset, if any.
pub fn preset_app(p: &EditorPreset) -> Option<std::path::PathBuf> {
    p.app_names.iter().find_map(|n| app_path(n))
}

/// Whether the preset's app exists on this machine.
pub fn is_installed(p: &EditorPreset) -> bool {
    preset_app(p).is_some()
}

/// The `/Applications` (or `~/Applications`) bundle path for a bundle name.
pub fn app_path(name: &str) -> Option<std::path::PathBuf> {
    let file = if name.ends_with(".app") {
        name.to_string()
    } else {
        format!("{name}.app")
    };
    let mut bases = vec![
        std::path::PathBuf::from("/Applications"),
        std::path::PathBuf::from("/System/Applications"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        bases.push(Path::new(&home).join("Applications"));
    }
    bases.into_iter().map(|b| b.join(&file)).find(|p| p.exists())
}

/// Resolve a setting into something runnable: `(program, arguments)`.
///
/// A preset that is not installed, or an unknown key, falls back to TextEdit
/// (`open -e`) so the menu item always opens something. An `App` setting is
/// passed to `open -a` unchanged — if the app is missing, `open` reports it.
pub fn command_for(setting: &EditorSetting, target: &Path) -> (String, Vec<String>) {
    let target_s = target.to_string_lossy();
    let dir = target.parent().unwrap_or(Path::new("/")).to_string_lossy();
    match setting {
        EditorSetting::Custom(cmd) => (
            "/bin/sh".into(),
            vec![
                "-c".into(),
                cmd.replace("{file}", &crate::terminal::shell_quote(&target_s))
                    .replace("{dir}", &crate::terminal::shell_quote(&dir)),
            ],
        ),
        EditorSetting::App(app) => (
            "/usr/bin/open".into(),
            vec!["-a".into(), app.clone(), target_s.into_owned()],
        ),
        EditorSetting::Preset(key) => {
            match preset(key).and_then(|p| preset_app(p).map(|path| (p, path))) {
                Some((p, path)) => {
                    let mut args = vec!["-a".to_string(), path.to_string_lossy().into_owned()];
                    args.extend(p.open_args.iter().map(|a| a.to_string()));
                    args.push(target_s.into_owned());
                    ("/usr/bin/open".into(), args)
                }
                None => (
                    "/usr/bin/open".into(),
                    vec!["-e".into(), target_s.into_owned()],
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_config_values() {
        assert_eq!(
            EditorSetting::from_config("vscode"),
            EditorSetting::Preset("vscode".into())
        );
        assert_eq!(
            EditorSetting::from_config("app:/Applications/Zed.app"),
            EditorSetting::App("/Applications/Zed.app".into())
        );
        assert_eq!(
            EditorSetting::from_config("cmd: code {file}"),
            EditorSetting::Custom("code {file}".into())
        );
        assert_eq!(
            EditorSetting::app_value("/Applications/Zed.app"),
            "app:/Applications/Zed.app"
        );
    }

    #[test]
    fn presets_have_unique_keys() {
        for (i, a) in PRESETS.iter().enumerate() {
            for b in &PRESETS[i + 1..] {
                assert_ne!(a.key, b.key);
            }
        }
        assert!(preset("vscode").is_some());
    }

    #[test]
    fn installed_presets_only_include_existing_apps() {
        for p in installed_presets() {
            assert!(is_installed(p), "{} listed but not installed", p.key);
        }
        // Every installed preset must have a unique key.
        let keys: Vec<_> = installed_presets().map(|p| p.key).collect();
        for (i, a) in keys.iter().enumerate() {
            for b in &keys[i + 1..] {
                assert_ne!(a, b);
            }
        }
    }

    #[test]
    fn app_setting_uses_open_a() {
        let (prog, args) = command_for(
            &EditorSetting::App("Zed".into()),
            Path::new("/tmp/a b.txt"),
        );
        assert_eq!(prog, "/usr/bin/open");
        assert_eq!(args, vec!["-a", "Zed", "/tmp/a b.txt"]);
    }

    #[test]
    fn custom_command_substitutes_and_quotes() {
        let (prog, args) = command_for(
            &EditorSetting::Custom("code {file} --new-window".into()),
            Path::new("/tmp/it's here.txt"),
        );
        assert_eq!(prog, "/bin/sh");
        assert_eq!(args[1], "code '/tmp/it'\\''s here.txt' --new-window");
    }

    #[test]
    fn textedit_preset_is_installed() {
        // TextEdit ships with macOS, so this preset is always resolvable.
        assert!(is_installed(preset("textedit").unwrap()));
        let (prog, args) =
            command_for(&EditorSetting::Preset("textedit".into()), Path::new("/tmp/x.md"));
        assert_eq!(prog, "/usr/bin/open");
        assert_eq!(args.last().unwrap(), "/tmp/x.md");
    }

    #[test]
    fn unknown_preset_falls_back_to_textedit() {
        let (_prog, args) =
            command_for(&EditorSetting::Preset("nope".into()), Path::new("/tmp/x"));
        assert_eq!(args, vec!["-e", "/tmp/x"]);
    }
}
