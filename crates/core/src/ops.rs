//! File-system operations behind the menu actions.
//!
//! These are deliberately implemented with `std` + well-known macOS command
//! line tools so the crate stays free of AppKit and unit-testable. The
//! Finder extension calls into these from its menu action dispatch.
//!
//! All functions take POSIX paths as `&str` so the FFI boundary to the
//! Objective‑C world stays trivial.

use crate::menu::Action;
use crate::terminal::TerminalSetting;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Result alias.
pub type OpResult<T = ()> = Result<T, OpError>;

#[derive(Debug, thiserror::Error)]
pub enum OpError {
    #[error("no item targeted")]
    NoTarget,
    #[error("io error: {0}")]
    Io(String),
    #[error("command failed: {0}")]
    Command(String),
}

/// Compute the working directory an action should operate in.
///
/// For background clicks this is the targeted folder; for item clicks it is
/// the *parent* of the first selected item (so "New file" lands next to the
/// selection).
pub fn operation_dir(background: bool, targeted: Option<&str>, selected: &[String]) -> PathBuf {
    if background {
        return targeted.map(PathBuf::from).unwrap_or_default();
    }
    if let Some(first) = selected.first() {
        let p = Path::new(first);
        // Right-clicking a *folder* means "operate inside it"; right-clicking
        // a *file* means "operate next to it".
        return if p.is_dir() {
            PathBuf::from(first)
        } else {
            p.parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from(first))
        };
    }
    targeted.map(PathBuf::from).unwrap_or_default()
}

/// Dispatch a menu [`Action`] to its implementation.
///
/// `targeted` is the folder (background click) or the item the user
/// control-clicked; `selected` are all selected items.
pub fn dispatch(
    action: Action,
    background: bool,
    targeted: Option<&str>,
    selected: &[String],
) -> OpResult {
    match action {
        Action::NewFile => new_file(operation_dir(background, targeted, selected)),
        Action::NewFolder => new_folder(operation_dir(background, targeted, selected)),
        Action::CopyPosixPath => copy_text(&join_lines(selected, |p| p.to_string())),
        Action::CopyFileUrl => copy_text(&join_lines(selected, |p| {
            url_from_path(p)
        })),
        Action::CopyRelativePath => {
            copy_text(&join_lines(selected, |p| relative_to_dir(targeted, p)))
        }
        Action::CopyFileNames => {
            copy_text(&join_lines(selected, |p| {
                Path::new(p)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            }))
        }
        Action::CopyCdsnippet => copy_text(&cd_snippet(targeted)),
        Action::CopyParentPath => copy_text(
            &selected
                .first()
                .and_then(|p| Path::new(p).parent())
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
        ),
        Action::OpenInTerminal => open_in_terminal(operation_dir(background, targeted, selected)),
        Action::RevealInTerminal => reveal_in_terminal(targeted),
        Action::OpenInEditor => open_in_editor(selected),
        Action::OpenWith => open_with(selected),
        Action::CompressToZip => compress(selected, CompressKind::Zip),
        Action::CompressToTarGz => compress(selected, CompressKind::TarGz),
        Action::MoveToTrash => move_to_trash(selected),
        Action::ShowInNewWindow => show_in_new_window_of(targeted, selected),
        Action::ShowInfo => show_info(selected),
        Action::OpenGitRepo => open_git_repo(targeted),
        Action::Rename => rename(selected),
        Action::QuickLook => quick_look(selected),
    }
}

fn join_lines(selected: &[String], f: impl Fn(&str) -> String) -> String {
    selected.iter().map(|p| f(p)).collect::<Vec<_>>().join("\n")
}

fn url_from_path(p: &str) -> String {
    // Minimal but correct percent-encoding of a POSIX path into a file URL.
    let mut out = String::from("file://");
    for b in p.bytes() {
        match b {
            b' ' => out.push_str("%20"),
            b'#' => out.push_str("%23"),
            b'%' => out.push_str("%25"),
            b'?' => out.push_str("%3F"),
            b'\'' => out.push_str("%27"),
            b'<' => out.push_str("%3C"),
            b'>' => out.push_str("%3E"),
            b'"' => out.push_str("%22"),
            b'{' => out.push_str("%7B"),
            b'}' => out.push_str("%7D"),
            0x20..=0x7E => out.push(b as char),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn relative_to_dir(base: Option<&str>, p: &str) -> String {
    if let Some(b) = base {
        if let Ok(rel) = Path::new(p).strip_prefix(b) {
            return rel.to_string_lossy().into_owned();
        }
    }
    p.to_string()
}

fn cd_snippet(targeted: Option<&str>) -> String {
    match targeted {
        Some(t) => format!("cd {}", shell_quote(t)),
        None => String::new(),
    }
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Create a new file inside `dir`. The name is derived from the first
/// selected item when present (e.g. `notes.md` → `notes copy.md`),
/// otherwise from the configured template.
pub fn new_file(dir: PathBuf) -> OpResult {
    let name = suggest_name(&dir, None);
    let path = dir.join(&name);
    std::fs::write(&path, b"")
        .map_err(|e| OpError::Io(format!("create {path:?}: {e}")))?;
    log::info!("created {path:?}");
    Ok(())
}

/// Create a new file using a specific template `suggested` (e.g. `notes.md`).
pub fn new_file_with(dir: PathBuf, suggested: &str) -> OpResult {
    new_file_with_content(dir, suggested, None)
}

/// Create a new file from a template: `suggested` names it and `content`,
/// when present, is written into it.
pub fn new_file_with_content(dir: PathBuf, suggested: &str, content: Option<&str>) -> OpResult {
    let path = dir.join(suggest_name(&dir, Some(suggested)));
    std::fs::write(&path, content.unwrap_or(""))
        .map_err(|e| OpError::Io(format!("create {path:?}: {e}")))?;
    Ok(())
}

fn suggest_name(dir: &Path, base: Option<&str>) -> String {
    let base = base.map(String::from).unwrap_or_else(|| "untitled".into());
    let (stem, ext) = split_ext(&base);
    let mut candidate = base.clone();
    let mut i = 1;
    while dir.join(&candidate).exists() {
        candidate = format!("{stem} copy{i}{ext}");
        i += 1;
    }
    candidate
}

fn split_ext(name: &str) -> (String, String) {
    match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    }
}

/// Create a new folder; picks an unused `untitled folder` name.
pub fn new_folder(dir: PathBuf) -> OpResult {
    let mut name = "untitled folder".to_string();
    let mut i = 1;
    while dir.join(&name).exists() {
        name = format!("untitled folder {i}");
        i += 1;
    }
    std::fs::create_dir(dir.join(&name))
        .map_err(|e| OpError::Io(format!("mkdir {name}: {e}")))?;
    Ok(())
}

/// Copy text to the pasteboard using `pbcopy`.
pub fn copy_text(text: &str) -> OpResult {
    let mut child = Command::new("/usr/bin/pbcopy")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| OpError::Command(e.to_string()))?;
    use std::io::Write;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(text.as_bytes());
    }
    child.wait().map_err(|e| OpError::Command(e.to_string()))?;
    Ok(())
}

/// Open a folder (or the folder containing a file) in Terminal.
pub fn open_in_terminal(dir: PathBuf) -> OpResult {
    open_in_terminal_with(dir, &TerminalSetting::Preset(TerminalSetting::DEFAULT.into()))
}

/// Open `dir` in the terminal chosen by `setting` (see [`crate::terminal`]).
pub fn open_in_terminal_with(dir: PathBuf, setting: &TerminalSetting) -> OpResult {
    let dir = if dir.is_file() {
        dir.parent().unwrap_or(&dir).to_path_buf()
    } else {
        dir
    };
    let (program, args) = crate::terminal::command_for(setting, &dir);
    if program.is_empty() {
        return Err(OpError::Command("no terminal configured".into()));
    }
    let mut cmd = Command::new(&program);
    cmd.args(&args);
    run(&mut cmd)
}

/// Reveal the folder containing the selection in a Terminal window.
pub fn reveal_in_terminal(targeted: Option<&str>) -> OpResult {
    reveal_in_terminal_with(targeted, &TerminalSetting::Preset(TerminalSetting::DEFAULT.into()))
}

/// Open the directory that *contains* the target in the chosen terminal.
pub fn reveal_in_terminal_with(targeted: Option<&str>, setting: &TerminalSetting) -> OpResult {
    let dir = targeted
        .and_then(|t| Path::new(t).parent())
        .unwrap_or_else(|| Path::new("/"));
    open_in_terminal_with(dir.to_path_buf(), setting)
}

/// Open the selected file with the default editor (`open -e`).
pub fn open_in_editor(selected: &[String]) -> OpResult {
    let Some(first) = selected.first() else {
        return Err(OpError::NoTarget);
    };
    run_cmd("open", &["-e", first])
}

/// Open the selection in a chosen editor; `setting = None` means TextEdit.
pub fn open_in_editor_with(
    selected: &[String],
    setting: Option<&crate::editor::EditorSetting>,
) -> OpResult {
    let Some(first) = selected.first() else {
        return Err(OpError::NoTarget);
    };
    let Some(setting) = setting else {
        return open_in_editor(selected);
    };
    let (program, args) = crate::editor::command_for(setting, Path::new(first));
    if program.is_empty() {
        return open_in_editor(selected);
    }
    run_cmd(&program, &args.iter().map(String::as_str).collect::<Vec<_>>())
}

/// Open the selection with its default application.
pub fn open_with(selected: &[String]) -> OpResult {
    if selected.is_empty() {
        return Err(OpError::NoTarget);
    }
    let args: Vec<&str> = selected.iter().map(String::as_str).collect();
    run_cmd("open", &args)
}

/// Open the selection with a specific application (`app` is a bundle path
/// such as `/Applications/Ghostty.app`, or an application name).
pub fn open_with_app(selected: &[String], app: &str) -> OpResult {
    if selected.is_empty() {
        return Err(OpError::NoTarget);
    }
    let mut args = vec!["-a", app];
    args.extend(selected.iter().map(String::as_str));
    run_cmd("open", &args)
}

#[derive(Clone, Copy)]
pub enum CompressKind {
    Zip,
    TarGz,
}

/// Compress the selection into a single archive next to it.
pub fn compress(selected: &[String], kind: CompressKind) -> OpResult {
    if selected.is_empty() {
        return Err(OpError::NoTarget);
    }
    let dir = selected
        .first()
        .and_then(|p| Path::new(p).parent())
        .ok_or(OpError::NoTarget)?;
    let base = if selected.len() == 1 {
        Path::new(&selected[0])
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "archive".into())
    } else {
        dir.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "archive".into())
    };
    let target = dir.join(match kind {
        CompressKind::Zip => format!("{base}.zip"),
        CompressKind::TarGz => format!("{base}.tar.gz"),
    });
    let target = unique_path(&target);

    match kind {
        CompressKind::Zip => {
            let mut cmd = Command::new("/usr/bin/zip");
            cmd.arg("-r").arg(&target);
            for p in selected {
                cmd.arg(p);
            }
            run(&mut cmd)
        }
        CompressKind::TarGz => {
            let mut cmd = Command::new("/usr/bin/tar");
            cmd.arg("-czf").arg(&target);
            for p in selected {
                cmd.arg(p);
            }
            run(&mut cmd)
        }
    }
}

fn unique_path(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".into());
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let parent = p.parent().unwrap_or(Path::new("."));
    let mut i = 1;
    loop {
        let cand = parent.join(format!("{stem} {i}{ext}"));
        if !cand.exists() {
            return cand;
        }
        i += 1;
    }
}

/// Move items to the macOS Trash via Finder (so undo works and no
/// confirmation dialog is shown for files).
pub fn move_to_trash(selected: &[String]) -> OpResult {
    if selected.is_empty() {
        return Err(OpError::NoTarget);
    }
    let quoted = selected
        .iter()
        .map(|p| format!("POSIX file \"{}\"", shell_quote(p)))
        .collect::<Vec<_>>()
        .join(", ");
    let script = format!("tell application \"Finder\"\n  delete {{{quoted}}}\nend tell");
    run_osascript(&script)
}

/// Reveal the targeted folder in a new Finder window.
pub fn show_in_new_window(targeted: Option<&str>) -> OpResult {
    show_in_new_window_of(targeted, &[])
}

/// Always open a *new* Finder window: for a folder, on the folder itself; for
/// a file, on its parent folder with the file selected.
///
/// `open <path>` does not do this — it reuses an existing window for folders
/// and launches the file's application for files.
pub fn show_in_new_window_of(targeted: Option<&str>, selected: &[String]) -> OpResult {
    let t = selected
        .first()
        .map(String::as_str)
        .or(targeted)
        .ok_or(OpError::NoTarget)?;
    let p = Path::new(t);
    let (dir, select) = if p.is_dir() {
        (p.to_path_buf(), None)
    } else {
        (p.parent().map(Path::to_path_buf).unwrap_or_default(), Some(p.to_path_buf()))
    };
    let mut script = format!(
        "set t to (POSIX file \"{}\") as alias\ntell application \"Finder\" to make new Finder window to t",
        applescript_escape(&dir.to_string_lossy())
    );
    if let Some(file) = select {
        script.push_str(&format!(
            "\ntell application \"Finder\" to set selection to (POSIX file \"{}\") as alias",
            applescript_escape(&file.to_string_lossy())
        ));
    }
    run_osascript(&script)
}

/// Show the Finder "Get Info" panel for the selection.
pub fn show_info(selected: &[String]) -> OpResult {
    let Some(first) = selected.first() else {
        return Err(OpError::NoTarget);
    };
    // `open information window of (POSIX file "…" as alias)` inline fails
    // with -1728 ("can't get information window"); resolving the alias into
    // a variable first works.
    run_osascript(&format!(
        "set t to (POSIX file \"{}\") as alias\ntell application \"Finder\" to open information window of t",
        applescript_escape(first)
    ))
}

/// Escape a path for embedding in an AppleScript double-quoted string.
fn applescript_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Open a git repository in the default editor.
pub fn open_git_repo(targeted: Option<&str>) -> OpResult {
    let t = targeted.ok_or(OpError::NoTarget)?;
    run_cmd("open", &[t])
}

/// Reveal the selection in Finder (rename helper placeholder).
pub fn rename(selected: &[String]) -> OpResult {
    let Some(first) = selected.first() else {
        return Err(OpError::NoTarget);
    };
    run_cmd("open", &["-R", first])
}

/// Quick Look the selection.
pub fn quick_look(selected: &[String]) -> OpResult {
    let Some(first) = selected.first() else {
        return Err(OpError::NoTarget);
    };
    run_cmd("qlmanage", &["-p", first])
}

fn run_osascript(script: &str) -> OpResult {
    let mut cmd = Command::new("/usr/bin/osascript");
    cmd.arg("-e").arg(script);
    run(&mut cmd)
}

fn run_cmd(program: &str, args: &[&str]) -> OpResult {
    let mut cmd = Command::new(program);
    cmd.args(args);
    run(&mut cmd)
}

fn run(cmd: &mut Command) -> OpResult {
    match cmd.output() {
        Ok(out) => {
            if out.status.success() {
                Ok(())
            } else {
                Err(OpError::Command(
                    String::from_utf8_lossy(&out.stderr).trim().to_string(),
                ))
            }
        }
        Err(e) => Err(OpError::Command(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_encodes_spaces_and_specials() {
        assert_eq!(url_from_path("/tmp/a b.txt"), "file:///tmp/a%20b.txt");
        assert_eq!(url_from_path("/tmp/#x"), "file:///tmp/%23x");
    }

    #[test]
    fn split_ext_handles_dots() {
        assert_eq!(split_ext("notes.md"), ("notes".into(), ".md".into()));
        assert_eq!(split_ext("archive.tar.gz"), ("archive.tar".into(), ".gz".into()));
        assert_eq!(split_ext("noext"), ("noext".into(), "".into()));
    }

    #[test]
    fn operation_dir_background_uses_target() {
        let d = operation_dir(true, Some("/Users/x"), &[]);
        assert_eq!(d, PathBuf::from("/Users/x"));
    }

    #[test]
    fn operation_dir_selection_uses_parent() {
        let d = operation_dir(false, Some("/Users/x"), &["/Users/x/a.txt".into()]);
        assert_eq!(d, PathBuf::from("/Users/x"));
    }

    #[test]
    fn shell_quote_escapes_quotes() {
        assert_eq!(shell_quote("a'b"), "'a'\\''b'");
    }
}
