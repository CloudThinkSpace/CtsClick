//! `ctsclick` — command-line interface to CtsClick.
//!
//! Useful for scripting and for testing the menu actions without the Finder.
//! Examples:
//!
//! ```text
//! ctsclick copy-path ~/Documents/a.txt
//! ctsclick open-terminal ~/Documents
//! ctsclick new-file ~/Desktop notes.md
//! ctsclick list-actions
//! ctsclick show-config
//! ```

use ctsclick_core::menu::Action;
use ctsclick_core::ops;
use ctsclick_core::Config;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("ctsclick: {msg}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let Some(cmd) = args.first() else {
        print_usage();
        return Err("missing command".into());
    };
    let rest = &args[1..];

    match cmd.as_str() {
        "list-actions" => {
            for a in ALL_ACTIONS {
                println!("{:?}", a);
            }
            Ok(())
        }
        "show-config" => {
            let cfg = Config::load();
            println!(
                "{}",
                serde_json_pretty(&cfg).unwrap_or_else(|_| "<unserialisable>".into())
            );
            Ok(())
        }
        "config-path" => {
            println!("{}", ctsclick_core::config::config_path().display());
            Ok(())
        }
        "copy-path" => dispatch(Action::CopyPosixPath, rest),
        "copy-url" => dispatch(Action::CopyFileUrl, rest),
        "copy-names" => dispatch(Action::CopyFileNames, rest),
        "open-terminal" => dispatch(Action::OpenInTerminal, rest),
        "compress-zip" => dispatch(Action::CompressToZip, rest),
        "compress-targz" => dispatch(Action::CompressToTarGz, rest),
        "new-file" => {
            // `new-file <dir> [name]`
            let dir = rest
                .first()
                .ok_or("new-file needs a directory")?;
            let dir = PathBuf::from(dir);
            let result = match rest.get(1) {
                Some(name) => ops::new_file_with(dir, name),
                None => ops::new_file(dir),
            };
            result.map_err(|e| e.to_string())
        }
        "new-folder" => {
            let dir = rest.first().ok_or("new-folder needs a directory")?;
            ops::new_folder(PathBuf::from(dir)).map_err(|e| e.to_string())
        }
        other => Err(format!("unknown command `{other}` (try `list-actions`)")),
    }
}

/// Dispatch a simple action where every positional argument is a selected path.
fn dispatch(action: Action, paths: &[String]) -> Result<(), String> {
    if paths.is_empty() {
        return Err("needs at least one path".into());
    }
    let background = matches!(
        action,
        Action::NewFile | Action::NewFolder | Action::OpenInTerminal | Action::ShowInNewWindow
    ) && paths.len() == 1;    ops::dispatch(action, background, paths.first().map(String::as_str), paths)
        .map_err(|e| e.to_string())
}

fn print_usage() {
    eprintln!(
        "\
ctsclick — CtsClick command line

Usage:
  ctsclick list-actions           List every available menu action
  ctsclick show-config            Print the current config
  ctsclick config-path            Print where the config lives
  ctsclick copy-path <paths...>   Copy POSIX paths to the clipboard
  ctsclick copy-url <paths...>    Copy file URLs to the clipboard
  ctsclick copy-names <paths...>  Copy file names to the clipboard
  ctsclick open-terminal <dir>    Open a directory in Terminal
  ctsclick compress-zip <paths>   Compress the selection into a ZIP
  ctsclick compress-targz <paths> Compress the selection into a .tar.gz
  ctsclick new-file <dir> [name]  Create a new file
  ctsclick new-folder <dir>       Create a new folder
"
    );
}

const ALL_ACTIONS: [Action; 20] = [
    Action::NewFile,
    Action::NewFolder,
    Action::CopyPosixPath,
    Action::CopyFileUrl,
    Action::CopyRelativePath,
    Action::CopyFileNames,
    Action::CopyCdsnippet,
    Action::OpenInTerminal,
    Action::RevealInTerminal,
    Action::OpenInEditor,
    Action::OpenWith,
    Action::CompressToZip,
    Action::CompressToTarGz,
    Action::MoveToTrash,
    Action::ShowInNewWindow,
    Action::ShowInfo,
    Action::CopyParentPath,
    Action::OpenGitRepo,
    Action::Rename,
    Action::QuickLook,
];

/// Pretty-print via serde_json (kept in one place).
fn serde_json_pretty<T: serde::Serialize>(v: &T) -> Result<String, String> {
    serde_json::to_string_pretty(v).map_err(|e| e.to_string())
}
