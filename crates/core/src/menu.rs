//! Menu model.
//!
//! A [`MenuSpec`] is a declarative description of the context menu we want
//! the Finder to show. It is built once from configuration and turned into
//! an AppKit `NSMenu` by the Finder extension.

use std::path::Path;

/// A single intent the user can trigger from the context menu.
///
/// The discriminant is stored in the `NSMenuItem`'s *tag* so the
/// extension can dispatch it back to the right code without any Objective‑C
/// selector per action.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[repr(isize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    /// Create a new empty file.
    NewFile,
    /// Create a new folder.
    NewFolder,
    /// Copy the POSIX path of the selection.
    CopyPosixPath,
    /// Copy the `file://` URL of the selection.
    CopyFileUrl,
    /// Copy the path relative to the selected folder's parent.
    CopyRelativePath,
    /// Copy only the file names.
    CopyFileNames,
    /// Copy a shell snippet: `cd` into the parent directory.
    CopyCdsnippet,
    /// Open the item (or its parent folder) in Terminal.
    OpenInTerminal,
    /// Reveal the parent folder in Terminal.
    RevealInTerminal,
    /// Open the item with the user's default editor.
    OpenInEditor,
    /// Open the item with a specific app.
    OpenWith,
    /// Compress the selection into a `.zip`.
    CompressToZip,
    /// Compress the selection into a `.tar.gz`.
    CompressToTarGz,
    /// Move the selection to the macOS Trash.
    MoveToTrash,
    /// Open the parent folder in a new Finder window.
    ShowInNewWindow,
    /// Get extended info for the selection.
    ShowInfo,
    /// Show the current working directory in the shell's `$PWD`.
    CopyParentPath,
    /// Open the containing folder as a git repository helper (opens in editor).
    OpenGitRepo,
    /// Rename the selection.
    Rename,
    /// Quick preview the item.
    QuickLook,
}

impl Action {
    /// Every action, in menu order.
    pub const ALL: &'static [Action] = &[
        Action::NewFile,
        Action::NewFolder,
        Action::CopyPosixPath,
        Action::CopyFileUrl,
        Action::CopyRelativePath,
        Action::CopyFileNames,
        Action::CopyCdsnippet,
        Action::CopyParentPath,
        Action::OpenInTerminal,
        Action::RevealInTerminal,
        Action::OpenInEditor,
        Action::OpenWith,
        Action::CompressToZip,
        Action::CompressToTarGz,
        Action::MoveToTrash,
        Action::ShowInNewWindow,
        Action::ShowInfo,
        Action::OpenGitRepo,
        Action::Rename,
        Action::QuickLook,
    ];

    /// Human-readable Chinese name, for the settings UI.
    pub const fn label(self) -> &'static str {
        use Action::*;
        match self {
            NewFile => "新建文件",
            NewFolder => "新建文件夹",
            CopyPosixPath => "复制路径",
            CopyFileUrl => "复制文件 URL",
            CopyRelativePath => "复制相对路径",
            CopyFileNames => "复制文件名",
            CopyCdsnippet => "复制 cd 命令",
            CopyParentPath => "复制父目录路径",
            OpenInTerminal => "在终端中打开",
            RevealInTerminal => "在终端中显示",
            OpenInEditor => "用编辑器打开",
            OpenWith => "打开方式",
            CompressToZip => "压缩为 ZIP",
            CompressToTarGz => "压缩为 tar.gz",
            MoveToTrash => "移到废纸篓",
            ShowInNewWindow => "在新窗口中显示",
            ShowInfo => "显示简介",
            OpenGitRepo => "作为 Git 仓库打开",
            Rename => "重命名",
            QuickLook => "快速查看",
        }
    }

    /// Default visibility for a newly added item.
    pub const fn default_visibility(self) -> Visibility {
        use Action::*;
        match self {
            NewFile | NewFolder => Visibility::BackgroundOnly,
            OpenInTerminal | RevealInTerminal | ShowInNewWindow | OpenGitRepo => Visibility::Always,
            OpenInEditor | OpenWith => Visibility::FilesOnly,
            _ => Visibility::RequiresSelection,
        }
    }

    /// Stable id used as an `NSMenuItem` tag.
    pub const fn tag(self) -> isize {
        self as isize
    }

    /// Recover an [`Action`] from its tag.
    ///
    /// # Safety contract
    /// Only tags produced by [`Action::tag`] are valid; anything else maps
    /// to `None` so a bogus tag can never become an intent.
    pub fn from_tag(tag: isize) -> Option<Self> {
        use Action::*;
        Some(match tag {
            t if t == NewFile as isize => NewFile,
            t if t == NewFolder as isize => NewFolder,
            t if t == CopyPosixPath as isize => CopyPosixPath,
            t if t == CopyFileUrl as isize => CopyFileUrl,
            t if t == CopyRelativePath as isize => CopyRelativePath,
            t if t == CopyFileNames as isize => CopyFileNames,
            t if t == CopyCdsnippet as isize => CopyCdsnippet,
            t if t == OpenInTerminal as isize => OpenInTerminal,
            t if t == RevealInTerminal as isize => RevealInTerminal,
            t if t == OpenInEditor as isize => OpenInEditor,
            t if t == OpenWith as isize => OpenWith,
            t if t == CompressToZip as isize => CompressToZip,
            t if t == CompressToTarGz as isize => CompressToTarGz,
            t if t == MoveToTrash as isize => MoveToTrash,
            t if t == ShowInNewWindow as isize => ShowInNewWindow,
            t if t == ShowInfo as isize => ShowInfo,
            t if t == CopyParentPath as isize => CopyParentPath,
            t if t == OpenGitRepo as isize => OpenGitRepo,
            t if t == Rename as isize => Rename,
            t if t == QuickLook as isize => QuickLook,
            _ => return None,
        })
    }
}

/// The template placeholders available in a menu item title.
#[doc(hidden)]
pub const PLACEHOLDERS: &[&str] = &["{name}", "{parent}", "{path}"];

/// Format a title template, substituting placeholders with values
/// derived from a path.
///
/// `{name}`   → file / folder name (no extension included in `{stem}`)
/// `{parent}` → parent directory path
/// `{path}`   → the full POSIX path
///
/// Unknown placeholders are left untouched.
pub fn format_title(template: &str, path: &Path) -> String {
    let posix = path.to_string_lossy();
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = path
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| posix.to_string());

    let out = template
        .replace("{name}", &name)
        .replace("{parent}", &parent)
        .replace("{path}", &posix.to_string());
    out
}

/// A single entry in the context menu.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MenuItem {
    /// Intent to dispatch.
    pub action: Action,
    /// Title template, may contain `{name}` / `{parent}` / `{path}`.
    pub title: String,
    /// System symbol name rendered as the item icon (e.g. `doc`).
    #[serde(default)]
    pub icon: Option<String>,
    /// Keyboard shortcut, e.g. `"n"` for ⌘N.
    #[serde(default)]
    pub shortcut: Option<String>,
    /// Show this item only when the selection satisfies the predicate.
    #[serde(default)]
    pub visibility: Option<Visibility>,
    /// For `OpenInTerminal`: which terminal to use. A preset key (`"iterm2"`,
    /// `"ghostty"`, …) or `"cmd:<shell command with {dir}>"`. Absent ⇒ the
    /// system Terminal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
    /// For `OpenInEditor`: which editor to use. A preset key (`"vscode"`),
    /// `"app:<bundle path or name>"`, or `"cmd:<shell command>"`. See
    /// [`crate::editor::EditorSetting`]. `None` = TextEdit (`open -e`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor: Option<String>,
}

impl MenuItem {
    /// A plain item with no extra options.
    pub fn new(action: Action, title: impl Into<String>) -> Self {
        Self {
            action,
            title: title.into(),
            icon: None,
            shortcut: None,
            visibility: None,
            terminal: None,
            editor: None,
        }
    }
}

/// When an item is applicable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Visibility {
    /// Always show.
    Always,
    /// Only when the user selected at least one item (control-click on an item).
    RequiresSelection,
    /// Only when the control-click happened on the folder background.
    BackgroundOnly,
    /// Only when all selected items are directories.
    FoldersOnly,
    /// Only when all selected items are regular files.
    FilesOnly,
}

impl Default for Visibility {
    fn default() -> Self {
        Visibility::Always
    }
}

impl Visibility {
    /// Decide whether this item should appear for a given selection.
    ///
    /// `background` is true when the user control-clicked the folder
    /// background (Finder's `FIMenuKindContextualMenuForContainer`). Finder
    /// still reports that folder itself in `selectedItemURLs` on a background
    /// click, so selection-based items stay visible there — they operate on
    /// the folder.
    pub fn is_visible(
        self,
        background: bool,
        selected: &[&Path],
        all_folders: bool,
        all_files: bool,
    ) -> bool {
        match self {
            Visibility::Always => true,
            Visibility::RequiresSelection => !selected.is_empty(),
            Visibility::BackgroundOnly => background,
            Visibility::FoldersOnly => !selected.is_empty() && all_folders,
            Visibility::FilesOnly => !selected.is_empty() && all_files,
        }
    }
}

/// A declarative description of the whole context menu.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuSpec {
    /// Top-level items.
    pub items: Vec<MenuItem>,
    /// Items shown under the "New file" submenu.
    pub new_file_templates: Vec<NewFileTemplate>,
}

/// A template for creating a new file (extension + optional template content).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct NewFileTemplate {
    /// Suggested file name, extension included, e.g. `notes.md`.
    pub name: String,
    /// Initial content written into the file, if any.
    #[serde(default)]
    pub content: Option<String>,
    /// Icon symbol name.
    #[serde(default)]
    pub icon: Option<String>,
}

impl MenuSpec {
    /// Filter the spec down to items visible for the current selection state.
    pub fn visible_items<'a>(
        &'a self,
        background: bool,
        selected: &'a [&'a Path],
        all_folders: bool,
        all_files: bool,
    ) -> impl Iterator<Item = &'a MenuItem> + 'a {
        self.items.iter().filter(move |item| {
            item.visibility
                .unwrap_or(Visibility::Always)
                .is_visible(background, selected, all_folders, all_files)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn round_trips_all_actions() {
        let actions = [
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
        for a in actions {
            assert_eq!(Action::from_tag(a.tag()), Some(a), "round trip failed for {a:?}");
        }
    }

    #[test]
    fn rejects_unknown_tag() {
        assert_eq!(Action::from_tag(0xDEAD_BEEF), None);
        assert_eq!(Action::from_tag(-1), None);
    }

    #[test]
    fn formats_placeholders() {
        let p = Path::new("/tmp/a/b/c.txt");
        assert_eq!(format_title("{name}", p), "c.txt");
        assert_eq!(format_title("{parent}", p), "/tmp/a/b");
        assert_eq!(format_title("{path}", p), "/tmp/a/b/c.txt");
    }

    #[test]
    fn visibility_filters() {
        let file = PathBuf::from("/tmp/x.txt");
        let sel: [&Path; 1] = [file.as_path()];
        assert!(Visibility::Always.is_visible(true, &[], false, false));
        assert!(!Visibility::RequiresSelection.is_visible(true, &[], false, false));
        assert!(Visibility::RequiresSelection.is_visible(false, &sel, false, true));
        // Finder reports the folder itself on a background click.
        assert!(Visibility::RequiresSelection.is_visible(true, &sel, true, false));
        assert!(Visibility::BackgroundOnly.is_visible(true, &[], false, false));
        assert!(!Visibility::FilesOnly.is_visible(false, &sel, false, false));
        assert!(Visibility::FilesOnly.is_visible(false, &sel, false, true));
    }

    #[test]
    fn spec_serialises() {
        let spec = MenuSpec {
            items: vec![MenuItem {
                action: Action::CopyPosixPath,
                title: "{path}".into(),
                icon: Some("doc.on.doc".into()),
                shortcut: None,
                visibility: Some(Visibility::RequiresSelection),
                terminal: None,
                editor: None,
            }],
            new_file_templates: vec![NewFileTemplate {
                name: "notes.md".into(),
                content: None,
                icon: None,
            }],
        };
        let json = serde_json::to_string(&spec).unwrap();
        let back: MenuSpec = serde_json::from_str(&json).unwrap();
        assert_eq!(spec, back);
    }
}
