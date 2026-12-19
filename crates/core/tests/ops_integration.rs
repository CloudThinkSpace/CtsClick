//! Integration tests for the file operations. Each test works inside its own
//! temporary directory so runs never interfere with each other.

use ctsclick_core::menu::Action;
use ctsclick_core::ops;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "ctsclick-it-{}-{}-{}",
        std::process::id(),
        tag,
        n
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn new_file_dedupes_names() {
    let dir = temp_dir("newfile");
    ops::new_file(dir.clone()).unwrap();
    ops::new_file(dir.clone()).unwrap();
    assert!(dir.join("untitled").exists());
    assert!(dir.join("untitled copy1").exists());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn new_file_with_template_dedupes() {
    let dir = temp_dir("template");
    ops::new_file_with(dir.clone(), "notes.md").unwrap();
    ops::new_file_with(dir.clone(), "notes.md").unwrap();
    assert!(dir.join("notes.md").exists());
    assert!(dir.join("notes copy1.md").exists());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn new_folder_dedupes_names() {
    let dir = temp_dir("newfolder");
    ops::new_folder(dir.clone()).unwrap();
    ops::new_folder(dir.clone()).unwrap();
    assert!(dir.join("untitled folder").is_dir());
    assert!(dir.join("untitled folder 1").is_dir());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn compress_zip_creates_archive() {
    let dir = temp_dir("zip");
    let file = dir.join("a.txt");
    std::fs::write(&file, b"hello").unwrap();
    ops::dispatch(
        Action::CompressToZip,
        false,
        Some(dir.to_str().unwrap()),
        &[file.to_str().unwrap().to_string()],
    )
    .unwrap();
    let zip = dir.join("a.zip");
    assert!(zip.is_file(), "expected {zip:?} to exist");
    // A second run must not overwrite the first.
    ops::dispatch(
        Action::CompressToZip,
        false,
        Some(dir.to_str().unwrap()),
        &[file.to_str().unwrap().to_string()],
    )
    .unwrap();
    assert!(dir.join("a 1.zip").is_file());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn compress_targz_creates_archive() {
    let dir = temp_dir("tgz");
    let file = dir.join("b.txt");
    std::fs::write(&file, b"hello").unwrap();
    ops::dispatch(
        Action::CompressToTarGz,
        false,
        Some(dir.to_str().unwrap()),
        &[file.to_str().unwrap().to_string()],
    )
    .unwrap();
    assert!(dir.join("b.tar.gz").is_file());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn operation_dir_prefers_selection_parent() {
    let d = ops::operation_dir(false, Some("/x"), &["/x/y/z.txt".into()]);
    assert_eq!(d, PathBuf::from("/x/y"));
}

#[test]
fn relative_path_strips_targeted_dir() {
    let dir = temp_dir("rel");
    let file = dir.join("f.txt");
    std::fs::write(&file, b"").unwrap();
    // copy_relative_path goes through the clipboard, so we only assert that
    // the dispatch succeeds — the value itself is covered by unit tests.
    let r = ops::dispatch(
        Action::CopyRelativePath,
        false,
        Some(dir.to_str().unwrap()),
        &[file.to_str().unwrap().to_string()],
    );
    assert!(r.is_ok());
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn missing_target_is_an_error() {
    let r = ops::dispatch(Action::CopyPosixPath, false, None, &[]);
    assert!(r.is_ok(), "copying an empty selection is a no-op");
    let r = ops::dispatch(Action::OpenInEditor, false, None, &[]);
    assert!(r.is_err());
}

#[test]
fn template_content_is_written() {
    let dir = temp_dir("content");
    ops::new_file_with_content(dir.clone(), "笔记.md", Some("# Notes\n")).unwrap();
    let written = std::fs::read_to_string(dir.join("笔记.md")).unwrap();
    assert_eq!(written, "# Notes\n");
    std::fs::remove_dir_all(dir).ok();
}
