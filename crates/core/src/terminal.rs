//! Which terminal application "Open in Terminal" uses.
//!
//! macOS has no single registry of terminal apps, so we ship presets for the
//! common ones. Each preset knows how to open a window in a given directory:
//! AppleScript-driven apps (Terminal.app, iTerm2) need one kind of command,
//! everything else takes a `cd`-into-directory invocation.
//!
//! The setting is stored as a [`TerminalSetting`] in the config, so users can
//! pick any other app (`"open -a Warp"`) or even a plain shell command
//! (`"open -a kitty --args --directory {dir}"`) with `{dir}` as the directory
//! placeholder.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// The terminal used by [`crate::menu::Action::OpenInTerminal`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TerminalSetting {
    /// A built-in preset, by key (see [`preset`]).
    Preset(String),
    /// A custom launcher: a shell command run via `sh -c`, with `{dir}`
    /// replaced by the shell-quoted target directory.
    Custom(String),
}

impl TerminalSetting {
    pub const DEFAULT: &'static str = "terminal";

    /// Parse the value of a config item's `terminal` field: `"iterm2"` is a
    /// preset, `"cmd:…"` is a custom launcher.
    pub fn from_config(value: &str) -> Self {
        match value.strip_prefix("cmd:") {
            Some(cmd) => TerminalSetting::Custom(cmd.trim().to_string()),
            None => TerminalSetting::Preset(value.trim().to_string()),
        }
    }
}

/// How a preset opens a window in a directory.
#[derive(Debug, Clone, Copy)]
enum Launch {
    /// AppleScript that opens a new window in `dir`.
    AppleScript(&'static str),
    /// Command + arguments; every `{dir}` argument becomes the quoted path.
    Args(&'static str, &'static [&'static str]),
}

/// A terminal application CtsClick knows how to drive.
#[derive(Debug, Clone, Copy)]
pub struct TerminalPreset {
    /// Stable key stored in the config.
    pub key: &'static str,
    /// Display name, also the bundle name under `/Applications`.
    pub label: &'static str,
    /// Bundle identifier, used to detect the app.
    pub bundle_id: &'static str,
    launch: Launch,
}

/// Built-in presets, in the order the settings UI lists them.
pub const PRESETS: &[TerminalPreset] = &[
    TerminalPreset {
        key: "terminal",
        label: "Terminal",
        bundle_id: "com.apple.Terminal",
        launch: Launch::AppleScript(
            "tell application \"Terminal\"\n  activate\n  do script \"cd {q}; clear\"\nend tell",
        ),
    },
    TerminalPreset {
        key: "iterm2",
        label: "iTerm2",
        bundle_id: "com.googlecode.iterm2",
        launch: Launch::AppleScript(
            "tell application \"iTerm\"\n  activate\n  create window with default profile\n  tell current session of current window to write text \"cd {q}; clear\"\nend tell",
        ),
    },
    TerminalPreset {
        key: "ghostty",
        label: "Ghostty",
        bundle_id: "com.mitchellh.ghostty",
        launch: Launch::Args(
            "/usr/bin/open",
            &["-na", "Ghostty", "--args", "--working-directory={dir}"],
        ),
    },
    TerminalPreset {
        key: "wezterm",
        label: "WezTerm",
        bundle_id: "com.github.wez.wezterm",
        launch: Launch::Args(
            "/usr/bin/open",
            &["-na", "WezTerm", "--args", "start", "--cwd", "{dir}"],
        ),
    },
    TerminalPreset {
        key: "kitty",
        label: "kitty",
        bundle_id: "net.kovidgoyal.kitty",
        launch: Launch::Args(
            "/usr/bin/open",
            &["-na", "kitty", "--args", "--directory", "{dir}"],
        ),
    },
    TerminalPreset {
        key: "alacritty",
        label: "Alacritty",
        bundle_id: "org.alacritty",
        launch: Launch::Args(
            "/usr/bin/open",
            &["-na", "Alacritty", "--args", "--working-directory", "{dir}"],
        ),
    },
    TerminalPreset {
        key: "warp",
        label: "Warp",
        bundle_id: "dev.warp.Warp-Stable",
        launch: Launch::Args(
            "/usr/bin/open",
            &["-na", "Warp", "--args", "--cwd", "{dir}"],
        ),
    },
    TerminalPreset {
        key: "hyper",
        label: "Hyper",
        bundle_id: "co.zeit.hyper",
        launch: Launch::Args(
            "/usr/bin/open",
            &["-na", "Hyper", "--args", "{dir}"],
        ),
    },
];

/// Look up a preset by config key.
pub fn preset(key: &str) -> Option<&'static TerminalPreset> {
    PRESETS.iter().find(|p| p.key == key)
}

/// Whether the preset's app exists on this machine.
pub fn is_installed(p: &TerminalPreset) -> bool {
    app_path(p.label).is_some()
}

/// The `/Applications` (or `~/Applications`) bundle path for `label`.
pub fn app_path(label: &str) -> Option<std::path::PathBuf> {
    let file = format!("{label}.app");
    for base in ["/Applications", "/System/Applications"] {
        let p = Path::new(base).join(&file);
        if p.exists() {
            return Some(p);
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let p = Path::new(&home).join("Applications").join(&file);
        if p.exists() {
            return Some(p);
        }
    }
    None
}

/// Resolve a setting into something runnable: `(program, arguments)`.
///
/// An unknown or not-installed preset falls back to Terminal.app, so the menu
/// item always works.
pub fn command_for(setting: &TerminalSetting, dir: &Path) -> (String, Vec<String>) {
    let dir_s = dir.to_string_lossy();
    match setting {
        TerminalSetting::Custom(cmd) => (
            "/bin/sh".into(),
            vec!["-c".into(), cmd.replace("{dir}", &shell_quote(&dir_s))],
        ),
        TerminalSetting::Preset(key) => {
            let chosen = preset(key).filter(|p| is_installed(p)).or_else(|| preset("terminal"));
            let Some(p) = chosen else {
                return (String::new(), Vec::new());
            };
            match p.launch {
                Launch::AppleScript(script) => (
                    "/usr/bin/osascript".into(),
                    vec![
                        "-e".into(),
                        script.replace("{q}", &applescript_string(&dir_s)),
                    ],
                ),
                Launch::Args(program, args) => (
                    program.into(),
                    args.iter().map(|a| a.replace("{dir}", &dir_s)).collect(),
                ),
            }
        }
    }
}

/// Quote `s` for embedding inside a double-quoted AppleScript string.
fn applescript_string(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Quote `s` for a POSIX shell.
pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_config_values() {
        assert_eq!(
            TerminalSetting::from_config("ghostty"),
            TerminalSetting::Preset("ghostty".into())
        );
        assert_eq!(
            TerminalSetting::from_config("cmd: open -a Warp {dir}"),
            TerminalSetting::Custom("open -a Warp {dir}".into())
        );
    }

    #[test]
    fn presets_have_unique_keys() {
        for (i, a) in PRESETS.iter().enumerate() {
            for b in &PRESETS[i + 1..] {
                assert_ne!(a.key, b.key);
            }
        }
        assert!(preset("terminal").is_some());
    }

    #[test]
    fn custom_command_substitutes_and_quotes() {
        let (prog, args) = command_for(
            &TerminalSetting::Custom("open -a Warp --args --cwd {dir}".into()),
            Path::new("/tmp/it's here"),
        );
        assert_eq!(prog, "/bin/sh");
        assert_eq!(args[0], "-c");
        assert_eq!(args[1], "open -a Warp --args --cwd '/tmp/it'\\''s here'");
    }

    #[test]
    fn args_preset_substitutes_dir() {
        let (prog, args) = command_for(
            &TerminalSetting::Preset("ghostty".into()),
            Path::new("/tmp/x"),
        );
        if is_installed(preset("ghostty").unwrap()) {
            assert_eq!(prog, "/usr/bin/open");
            assert_eq!(args[3], "--working-directory=/tmp/x");
        }
    }

    #[test]
    fn unknown_preset_falls_back_to_terminal() {
        let (prog, args) =
            command_for(&TerminalSetting::Preset("nope".into()), Path::new("/tmp"));
        assert_eq!(prog, "/usr/bin/osascript");
        assert!(args[1].contains("Terminal"));
    }

    #[test]
    fn applescript_string_escapes() {
        assert_eq!(applescript_string(r#"/a "b" \c"#), r#"/a \"b\" \\c"#);
    }
}
