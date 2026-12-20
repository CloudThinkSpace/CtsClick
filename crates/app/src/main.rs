//! CtsClick host app.
//!
//! A tiny AppKit application whose jobs are:
//!
//! 1. Ship the FinderSync extension inside `Contents/PlugIns/`.
//! 2. Write a default config on first launch.
//! 3. Let the user enable the extension (deep-links into System Settings).
//!
//! The UI is intentionally minimal — most interaction happens through the
//! Finder context menu itself.

use ctsclick_core::editor::{self, EditorSetting};
use ctsclick_core::menu::{Action, MenuItem, NewFileTemplate};
use ctsclick_core::terminal::{self, TerminalSetting};
use ctsclick_core::Config;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSBackingStoreType,
    NSBorderType, NSBox, NSBoxType, NSButton, NSColor, NSFont, NSImage, NSImageView, NSMenu,
    NSLineBreakMode, NSMenuItem, NSModalResponseOK, NSOpenPanel, NSPopUpButton, NSScrollView,
    NSStatusBar, NSTextField, NSView, NSWindow, NSWindowCollectionBehavior, NSWindowDelegate,
    NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2_foundation::{NSArray, NSNotification, NSPoint, NSRect, NSSize, NSString, NSURL};
use std::process::Command;

/// The config being edited, shared with the UI. Saving writes it to disk;
/// the extension hot-reloads from there.
static EDIT_CONFIG: std::sync::Mutex<Option<Config>> = std::sync::Mutex::new(None);

thread_local! {
    /// The main window (kept so we can rebuild its editor).
    static MAIN_WINDOW: std::cell::RefCell<Option<Retained<NSWindow>>> =
        const { std::cell::RefCell::new(None) };
    /// The scroll view whose document view holds the menu rows.
    static MENU_SCROLL: std::cell::RefCell<Option<Retained<NSScrollView>>> =
        const { std::cell::RefCell::new(None) };
    /// The "add action" popup.
    static ACTION_POPUP: std::cell::RefCell<Option<Retained<NSPopUpButton>>> =
        const { std::cell::RefCell::new(None) };
    /// Index of the menu item whose options are shown in the editor below
    /// the list.
    static SELECTED_ITEM: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Index of the new-file template being edited (None = adding a new one).
    static SELECTED_TEMPLATE: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
    /// The container for the per-item options editor.
    static EDITOR_HOST: std::cell::RefCell<Option<Retained<NSView>>> =
        const { std::cell::RefCell::new(None) };
    /// The "terminal preset" popup (rebuilt per selected item).
    static TERMINAL_POPUP: std::cell::RefCell<Option<Retained<NSPopUpButton>>> =
        const { std::cell::RefCell::new(None) };
    /// The "custom terminal command" field.
    static TERMINAL_FIELD: std::cell::RefCell<Option<Retained<NSTextField>>> =
        const { std::cell::RefCell::new(None) };
    /// The "editor preset" popup of an OpenInEditor item.
    static EDITOR_POPUP: std::cell::RefCell<Option<Retained<NSPopUpButton>>> =
        const { std::cell::RefCell::new(None) };
    /// The "custom editor command" field.
    static EDITOR_FIELD: std::cell::RefCell<Option<Retained<NSTextField>>> =
        const { std::cell::RefCell::new(None) };
    /// "Display name" input of the selected menu item's editor.
    static TITLE_FIELD: std::cell::RefCell<Option<Retained<NSTextField>>> =
        const { std::cell::RefCell::new(None) };
    /// y of the top edge of the options editor (fixed by the list above).
    static EDITOR_TOP: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    /// Content x origin of the window (left padding).
    static PAD: std::cell::Cell<f64> = const { std::cell::Cell::new(28.0) };
    /// Content width of the window.
    static CONTENT_W: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
    /// Container for the new-file template section (moves as the editor
    /// resizes).
    static TPL_SECTION: std::cell::RefCell<Option<Retained<NSView>>> =
        const { std::cell::RefCell::new(None) };
    static TPL_TITLE: std::cell::RefCell<Option<Retained<NSTextField>>> =
        const { std::cell::RefCell::new(None) };
    static TPL_HINT: std::cell::RefCell<Option<Retained<NSTextField>>> =
        const { std::cell::RefCell::new(None) };
    /// "＋ 新建" — clears the template editor (visible only while editing).
    static TPL_NEW: std::cell::RefCell<Option<Retained<NSButton>>> =
        const { std::cell::RefCell::new(None) };
    static TPL_ADD: std::cell::RefCell<Option<Retained<NSButton>>> =
        const { std::cell::RefCell::new(None) };
    /// Scroll view holding the new-file template rows.
    static TEMPLATE_SCROLL: std::cell::RefCell<Option<Retained<NSScrollView>>> =
        const { std::cell::RefCell::new(None) };
    /// "Type name" input of the template editor (e.g. `笔记.md`).
    static TPL_NAME_FIELD: std::cell::RefCell<Option<Retained<NSTextField>>> =
        const { std::cell::RefCell::new(None) };
    /// "Initial content" input of the template editor.
    static TPL_CONTENT_FIELD: std::cell::RefCell<Option<Retained<NSTextField>>> =
        const { std::cell::RefCell::new(None) };
}

thread_local! {
    static CONTENT: std::cell::RefCell<Option<Retained<NSView>>> =
        const { std::cell::RefCell::new(None) };
    static WINDOW_SIZE: std::cell::Cell<(f64, f64)> = const { std::cell::Cell::new((0.0, 0.0)) };
    static ICON_VIEW: std::cell::RefCell<Option<Retained<NSImageView>>> =
        const { std::cell::RefCell::new(None) };
    static TITLE_LABEL: std::cell::RefCell<Option<Retained<NSTextField>>> =
        const { std::cell::RefCell::new(None) };
    static SUBTITLE_LABEL: std::cell::RefCell<Option<Retained<NSTextField>>> =
        const { std::cell::RefCell::new(None) };
    static MENU_TITLE: std::cell::RefCell<Option<Retained<NSTextField>>> =
        const { std::cell::RefCell::new(None) };
    static ADD_BTN: std::cell::RefCell<Option<Retained<NSButton>>> =
        const { std::cell::RefCell::new(None) };
    static BOTTOM_BUTTONS: std::cell::RefCell<Option<Vec<Retained<NSButton>>>> =
        const { std::cell::RefCell::new(None) };
    static FOOTER: std::cell::RefCell<Option<Retained<NSTextField>>> =
        const { std::cell::RefCell::new(None) };
}

/// Row height in the new-file template list.
const TPL_ROW_H: f64 = 32.0;

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "CtsClickAppDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSWindowDelegate for Delegate {
        /// The settings window was closed: drop back to menu-bar-only, i.e.
        /// no Dock icon. Showing the window again restores Regular.
        #[unsafe(method(windowWillClose:))]
        fn __window_will_close(&self, _notification: &NSNotification) {
            let mtm = MainThreadMarker::new().expect("main thread");
            NSApplication::sharedApplication(mtm)
                .setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        }

        /// The user resized the window (or entered full screen): re-place
        /// everything for the new size.
        #[unsafe(method(windowDidResize:))]
        fn __window_did_resize(&self, _notification: &NSNotification) {
            let mtm = MainThreadMarker::new().expect("main thread");
            layout(mtm);
        }
    }

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn __did_finish_launching(&self, _notification: &NSNotification) {
            let mtm = MainThreadMarker::new().expect("main thread");
            ensure_default_config();
            start_ipc_server();
            self.setup_status_item(mtm);
            self.show_window(mtm);
        }

        /// Closing the window must NOT quit the app — it lives in the menu
        /// bar. Return false so the process stays running.
        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn __should_terminate(&self, _sender: &AnyObject) -> bool {
            false
        }
    }

    impl Delegate {
        /// Deep-link to the system extension settings pane.
        #[unsafe(method(openSettings:))]
        fn __open_settings(&self, _sender: &AnyObject) {
            let _ = Command::new("/usr/bin/open")
                .arg("x-apple.systempreferences:com.apple.LoginItems-Settings.extension")
                .status();
        }

        /// Reveal the config file in Finder.
        #[unsafe(method(revealConfig:))]
        fn __reveal_config(&self, _sender: &AnyObject) {
            let path = ctsclick_core::config::config_path();
            let _ = Command::new("/usr/bin/open").arg("-R").arg(path).status();
        }

        /// Restart the Finder so the extension reloads.
        #[unsafe(method(restartFinder:))]
        fn __restart_finder(&self, _sender: &AnyObject) {
            let _ = Command::new("/usr/bin/killall").arg("Finder").status();
        }

        /// Bring the main window back to the front.
        #[unsafe(method(showWindow:))]
        fn __show_window(&self, _sender: &AnyObject) {
            self.show_window(MainThreadMarker::new().expect("main thread"));
        }

        /// Append the action currently selected in the popup to the menu.
        #[unsafe(method(addMenuItem:))]
        fn __add_menu_item(&self, _sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let Some(idx) = selected_popup_index() else {
                return;
            };
            let Some(&action) = Action::ALL.get(idx as usize) else {
                return;
            };
            // Re-read from disk first: the user may have edited
            // config.json (e.g. templates) since the app started.
            let mut cfg = edit_config();
            cfg = merge_from_disk(cfg);
            let mut item = MenuItem::new(action, action.label());
            item.visibility = Some(action.default_visibility());
            cfg.menu.items.push(item);
            save_config(&cfg);
            // Select the new item so its options (e.g. terminal) are editable.
            SELECTED_ITEM.with(|c| c.set(Some(cfg.menu.items.len() - 1)));
            rebuild_editor_list(mtm);
        }

        /// Show the options of the item at the index carried by the tag.
        #[unsafe(method(showItemEditor:))]
        fn __show_item_editor(&self, sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let idx: isize = unsafe { msg_send![sender, tag] };
            if idx >= 0 {
                SELECTED_ITEM.with(|c| c.set(Some(idx as usize)));
                rebuild_editor_list(mtm);
            }
        }

        /// Save the display name typed for the selected menu item.
        #[unsafe(method(applyItemTitle:))]
        fn __apply_item_title(&self, _sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let Some(idx) = SELECTED_ITEM.with(|c| c.get()) else {
                return;
            };
            let title = field_text(&TITLE_FIELD).trim().to_string();
            if title.is_empty() {
                return;
            }
            let mut cfg = merge_from_disk(edit_config());
            let Some(item) = cfg.menu.items.get_mut(idx) else {
                return;
            };
            item.title = title;
            save_config(&cfg);
            rebuild_editor_list(mtm);
        }

        /// Apply the selected preset to the item being edited.
        #[unsafe(method(setTerminalPreset:))]
        fn __set_terminal_preset(&self, _sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let Some(idx) = SELECTED_ITEM.with(|c| c.get()) else {
                return;
            };
            // Row 0 is the system default; row i ≥ 1 is `PRESETS[i - 1]`.
            // The last row is "custom", which keeps the command as typed.
            let Some(row) =
                TERMINAL_POPUP.with(|p| p.borrow().as_ref().map(|p| p.indexOfSelectedItem()))
            else {
                return;
            };
            let value = if row == 0 {
                None
            } else if (row as usize) <= terminal::PRESETS.len() {
                Some(terminal::PRESETS[row as usize - 1].key.to_string())
            } else {
                let cmd = custom_command_text();
                Some(format!("cmd:{}", cmd.trim()))
            };
            self.save_item_terminal(mtm, idx, value);
        }

        /// Apply the selected editor preset to the item being edited.
        #[unsafe(method(setEditorPreset:))]
        fn __set_editor_preset(&self, _sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let Some(idx) = SELECTED_ITEM.with(|c| c.get()) else {
                return;
            };
            let Some(row) =
                EDITOR_POPUP.with(|p| p.borrow().as_ref().map(|p| p.indexOfSelectedItem()))
            else {
                return;
            };
            // Rows: 0 = default (TextEdit), 1..=n = *installed* presets (the
            // same list the popup was built from), then possibly the current
            // "other app" row.
            let installed: Vec<&'static editor::EditorPreset> =
                editor::installed_presets().collect();
            let value = if row == 0 {
                None
            } else if (row as usize) <= installed.len() {
                Some(installed[row as usize - 1].key.to_string())
            } else {
                // The "other app" row keeps the current app; anything else
                // (should not happen) falls back to the default.
                let current = edit_config()
                    .menu
                    .items
                    .get(idx)
                    .and_then(|i| i.editor.clone());
                current.filter(|v| v.starts_with("app:"))
            };
            self.save_item_editor(mtm, idx, value);
        }

        /// Apply the text of the custom editor command field to the item.
        #[unsafe(method(applyEditorCustom:))]
        fn __apply_editor_custom(&self, _sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let Some(idx) = SELECTED_ITEM.with(|c| c.get()) else {
                return;
            };
            let cmd = EDITOR_FIELD
                .with(|f| f.borrow().as_ref().map(|f| f.stringValue().to_string()))
                .unwrap_or_default();
            let value = if cmd.trim().is_empty() {
                None
            } else {
                Some(format!("cmd:{}", cmd.trim()))
            };
            self.save_item_editor(mtm, idx, value);
        }

        /// Pick any application as the editor via an open panel.
        #[unsafe(method(chooseEditorApp:))]
        fn __choose_editor_app(&self, _sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let Some(idx) = SELECTED_ITEM.with(|c| c.get()) else {
                return;
            };
            let panel = NSOpenPanel::openPanel(mtm);
            panel.setCanChooseFiles(true);
            panel.setCanChooseDirectories(false);
            panel.setAllowsMultipleSelection(false);
            panel.setMessage(Some(&NSString::from_str("选择用来打开文件的编辑器应用")));
            panel.setPrompt(Some(&NSString::from_str("选择")));
            let dir = NSURL::fileURLWithPath_isDirectory(&NSString::from_str("/Applications"), true);
            panel.setDirectoryURL(Some(&dir));
            if panel.runModal() != NSModalResponseOK {
                return;
            }
            let Some(url) = panel.URLs().iter().next() else {
                return;
            };
            let Some(path) = url.path() else {
                return;
            };
            let path = path.to_string();
            // The panel also allows plain files; only apps make sense here.
            if !path.ends_with(".app") {
                return;
            }
            self.save_item_editor(mtm, idx, Some(EditorSetting::app_value(&path)));
        }

        /// Apply the text of the custom command field to the item.
        #[unsafe(method(applyTerminalCustom:))]
        fn __apply_terminal_custom(&self, _sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let Some(idx) = SELECTED_ITEM.with(|c| c.get()) else {
                return;
            };
            let cmd = custom_command_text();
            let value = if cmd.trim().is_empty() {
                None
            } else {
                Some(format!("cmd:{}", cmd.trim()))
            };
            self.save_item_terminal(mtm, idx, value);
        }

        /// Add a new-file template from the fields, or save the edit of the
        /// selected template (the button reads "保存修改" then).
        #[unsafe(method(addTemplate:))]
        fn __add_template(&self, _sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let name = field_text(&TPL_NAME_FIELD).trim().to_string();
            if name.is_empty() {
                return;
            }
            let content = field_text(&TPL_CONTENT_FIELD);
            let content = if content.is_empty() { None } else { Some(content) };
            let mut cfg = merge_from_disk(edit_config());
            match SELECTED_TEMPLATE.with(|c| c.get()) {
                Some(idx) if idx < cfg.menu.new_file_templates.len() => {
                    let tpl = &mut cfg.menu.new_file_templates[idx];
                    tpl.name = name;
                    tpl.content = content;
                    // Keep editing the same row after saving.
                }
                _ => {
                    cfg.menu.new_file_templates.push(NewFileTemplate {
                        name,
                        content,
                        icon: None,
                    });
                    let idx = cfg.menu.new_file_templates.len() - 1;
                    SELECTED_TEMPLATE.with(|c| c.set(Some(idx)));
                }
            }
            save_config(&cfg);
            rebuild_editor_list(mtm);
        }

        /// Clear the template editor so the button adds a new type again.
        #[unsafe(method(newTemplate:))]
        fn __new_template(&self, _sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            SELECTED_TEMPLATE.with(|c| c.set(None));
            clear_template_fields();
            rebuild_editor_list(mtm);
        }

        /// Select the template at the tag index (fill the fields), or clear
        /// the selection when clicking it again.
        #[unsafe(method(selectTemplate:))]
        fn __select_template(&self, sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let idx: isize = unsafe { msg_send![sender, tag] };
            if idx < 0 {
                return;
            }
            let idx = idx as usize;
            let cfg = edit_config();
            let Some(tpl) = cfg.menu.new_file_templates.get(idx) else {
                return;
            };
            let again = SELECTED_TEMPLATE.with(|c| c.get()) == Some(idx);
            if again {
                SELECTED_TEMPLATE.with(|c| c.set(None));
                clear_template_fields();
            } else {
                SELECTED_TEMPLATE.with(|c| c.set(Some(idx)));
                if let Some(f) = TPL_NAME_FIELD.with(|f| f.borrow().clone()) {
                    f.setStringValue(&NSString::from_str(&tpl.name));
                }
                if let Some(f) = TPL_CONTENT_FIELD.with(|f| f.borrow().clone()) {
                    f.setStringValue(&NSString::from_str(tpl.content.as_deref().unwrap_or("")));
                }
            }
            rebuild_editor_list(mtm);
        }

        /// Remove the new-file template at the index carried by the tag.
        #[unsafe(method(deleteTemplate:))]
        fn __delete_template(&self, sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let idx: isize = unsafe { msg_send![sender, tag] };
            if idx < 0 {
                return;
            }
            let mut cfg = edit_config();
            if (idx as usize) < cfg.menu.new_file_templates.len() {
                cfg.menu.new_file_templates.remove(idx as usize);
                save_config(&cfg);
                // Clear the editor if it was editing the deleted row.
                let sel = SELECTED_TEMPLATE.with(|c| c.get());
                let new_sel = sel.and_then(|s| match s {
                    s if s == idx as usize => None,
                    s if s > idx as usize => Some(s - 1),
                    s => Some(s),
                });
                SELECTED_TEMPLATE.with(|c| c.set(new_sel));
                if new_sel.is_none() {
                    clear_template_fields();
                }
                rebuild_editor_list(mtm);
            }
        }

        /// Remove the item at the index carried by the sender's tag.
        #[unsafe(method(deleteMenuItem:))]
        fn __delete_menu_item(&self, sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let idx: isize = unsafe { msg_send![sender, tag] };
            if idx < 0 {
                return;
            }
            let idx = idx as usize;
            let mut cfg = edit_config();
            if idx >= cfg.menu.items.len() {
                return;
            }
            cfg.menu.items.remove(idx);
            save_config(&cfg);
            // Keep the editor pointing at the same row, or clear it.
            let sel = SELECTED_ITEM.with(|c| c.get());
            let new_sel = sel.and_then(|s| match s {
                s if s == idx => None,
                s if s > idx => Some(s - 1),
                s => Some(s),
            });
            SELECTED_ITEM.with(|c| c.set(new_sel));
            rebuild_editor_list(mtm);
        }
    }
);

impl Delegate {
    /// Show the status bar item with a drop-down menu.
    fn setup_status_item(&self, mtm: MainThreadMarker) {
        let bar = NSStatusBar::systemStatusBar();
        let item = bar.statusItemWithLength(-1.0); // NSVariableStatusItemLength
        item.setVisible(true);

        if let Some(button) = item.button(mtm) {
            let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                &NSString::from_str("cursorarrow.click.2"),
                None,
            );
            if let Some(img) = img {
                button.setImage(Some(&img));
            }
            button.setToolTip(Some(&NSString::from_str("CtsClick")));
        }

        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(""));
        let open_item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("打开 CtsClick 窗口"),
                Some(sel!(showWindow:)),
                &NSString::from_str(""),
            )
        };
        unsafe { open_item.setTarget(Some(&*self)) };
        menu.addItem(&open_item);

        menu.addItem(&NSMenuItem::separatorItem(mtm));

        let quit_item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("退出 CtsClick"),
                Some(sel!(terminate:)),
                &NSString::from_str("q"),
            )
        };
        menu.addItem(&quit_item);

        item.setMenu(Some(&menu));

        // Keep the item alive for the process lifetime by leaking it.
        // (NSStatusItem is not Send/Sync, so we can't use a global OnceCell.)
        Box::leak(Box::new(item));
    }

    /// Store `value` as the terminal choice of item `idx` and refresh.
    fn save_item_terminal(&self, mtm: MainThreadMarker, idx: usize, value: Option<String>) {
        let mut cfg = edit_config();
        let Some(item) = cfg.menu.items.get_mut(idx) else {
            return;
        };
        // An empty custom command means "back to the system default".
        item.terminal = match value {
            Some(v) if v == "cmd:" => None,
            v => v,
        };
        save_config(&cfg);
        rebuild_editor_list(mtm);
    }

    /// Store `value` as the editor choice of item `idx` and refresh.
    fn save_item_editor(&self, mtm: MainThreadMarker, idx: usize, value: Option<String>) {
        let mut cfg = edit_config();
        let Some(item) = cfg.menu.items.get_mut(idx) else {
            return;
        };
        // An empty custom command means "back to TextEdit".
        item.editor = match value {
            Some(v) if v == "cmd:" => None,
            v => v,
        };
        save_config(&cfg);
        rebuild_editor_list(mtm);
    }

    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm);
        unsafe { msg_send![this, init] }
    }
}

fn main() {
    let mtm = MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    // LSUIElement app: no Dock icon, only the menu-bar status item.
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let delegate = Delegate::new(mtm);
    let delegate_obj = ProtocolObject::from_ref(&*delegate);
    app.setDelegate(Some(delegate_obj));
    // The app does not retain its delegate; keep ours alive for the whole run.
    std::mem::forget(delegate);

    let menu = build_app_menu(mtm);
    app.setMainMenu(Some(&menu));

    app.run();
}

/// Write the default config on first launch so users can find and edit it.
fn ensure_default_config() {
    let path = ctsclick_core::config::config_path();
    if !path.exists() {
        match Config::default().save() {
            Ok(()) => log::info!("wrote default config to {}", path.display()),
            Err(e) => eprintln!("CtsClick: could not write config: {e}"),
        }
    }
}

/// Start the IPC server that lets the sandboxed Finder extension delegate
/// write operations to this non-sandboxed app.
///
/// The extension cannot write to the user's selection (ad-hoc signature ⇒
/// sandbox entitlements are ignored), so it sends requests over a Unix
/// socket and we execute them here where writes are allowed.
fn start_ipc_server() {
    std::thread::Builder::new()
        .name("ctsclick-ipc".into())
        .spawn(ctsclick_core::ipc::serve_forever)
        .expect("spawn IPC server thread");
}

/// Build the (minimal) application menu bar.
fn build_app_menu(mtm: MainThreadMarker) -> Retained<NSMenu> {
    let main = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(""));
    let app_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str("CtsClick"),
            None,
            &NSString::from_str(""),
        )
    };
    let app_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("CtsClick"));
    let quit = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str("Quit CtsClick"),
            Some(sel!(terminate:)),
            &NSString::from_str("q"),
        )
    };
    app_menu.addItem(&quit);
    app_item.setSubmenu(Some(&app_menu));
    main.addItem(&app_item);
    main
}

impl Delegate {
    /// Create (once) and show the settings window.
    fn show_window(&self, mtm: MainThreadMarker) {
        let app = NSApplication::sharedApplication(mtm);
        // Show the app in the Dock while the settings window is open
        // (windowWillClose: switches back to Accessory).
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);

        if let Some(window) = MAIN_WINDOW.with(|w| w.borrow().clone()) {
            window.makeKeyAndOrderFront(None);
            app.activate();
            return;
        }

        let w = 640.0;
        let h = 880.0;
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, h));
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::FullSizeContentView;
        let window = unsafe {
            NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                frame,
                style,
                NSBackingStoreType::Buffered,
                false,
            )
        };
        window.setTitle(&NSString::from_str("CtsClick"));
        window.setDelegate(Some(ProtocolObject::from_ref(self)));
        window.setTitlebarAppearsTransparent(true);
        window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        // Green button = full screen.
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::FullScreenPrimary
                | NSWindowCollectionBehavior::FullScreenAllowsTiling,
        );
        // At 700 the editor's tallest state (terminal options) still fits
        // with a usable list and template section.
        window.setContentMinSize(NSSize::new(520.0, 700.0));
        window.setFrameAutosaveName(&NSString::from_str("CtsClickMainWindow"));
        unsafe { window.setReleasedWhenClosed(false) };

        let content = NSView::new(mtm);
        content.setFrameSize(NSSize::new(w, h));
        window.setContentView(Some(&content));
        CONTENT.with(|c| *c.borrow_mut() = Some(content.clone()));
        WINDOW_SIZE.with(|c| c.set((w, h)));

        build_ui(mtm, &content);
        layout(mtm);
        rebuild_editor_list(mtm);

        window.center();
        window.makeKeyAndOrderFront(None);
        MAIN_WINDOW.with(|win| *win.borrow_mut() = Some(window));
        app.activate();
    }
}

/// Build every control once, at placeholder positions; `layout` places them.
fn build_ui(mtm: MainThreadMarker, content: &NSView) {
    let delegate = app_delegate();

    // ── Header ──────────────────────────────────────────────────────────
    let icon_view = NSImageView::new(mtm);
    if let Some(img) = app_icon(mtm) {
        icon_view.setImage(Some(&img));
    }
    content.addSubview(&icon_view);
    ICON_VIEW.with(|v| *v.borrow_mut() = Some(icon_view));

    let title = NSTextField::labelWithString(&NSString::from_str("CtsClick"), mtm);
    title.setFont(Some(&NSFont::boldSystemFontOfSize(26.0)));
    content.addSubview(&title);
    TITLE_LABEL.with(|v| *v.borrow_mut() = Some(title));

    let subtitle =
        NSTextField::labelWithString(&NSString::from_str("右键增强 · 在下方管理菜单项"), mtm);
    subtitle.setFont(Some(&NSFont::systemFontOfSize(12.5)));
    subtitle.setTextColor(Some(&NSColor::secondaryLabelColor()));
    content.addSubview(&subtitle);
    SUBTITLE_LABEL.with(|v| *v.borrow_mut() = Some(subtitle));

    // ── Menu item section ───────────────────────────────────────────────
    let sec = NSTextField::labelWithString(&NSString::from_str("右键菜单项"), mtm);
    sec.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
    sec.setTextColor(Some(&NSColor::secondaryLabelColor()));
    content.addSubview(&sec);
    MENU_TITLE.with(|v| *v.borrow_mut() = Some(sec));

    let popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 30.0)),
        false,
    );
    let titles: Vec<Retained<NSString>> = Action::ALL
        .iter()
        .map(|a| NSString::from_str(a.label()))
        .collect();
    popup.addItemsWithTitles(&NSArray::from_retained_slice(&titles));
    popup.setTag(ACTION_POPUP_TAG);
    content.addSubview(&popup);
    ACTION_POPUP.with(|p| *p.borrow_mut() = Some(popup));

    let add_btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("＋ 添加"),
            Some(delegate.as_ref()),
            Some(sel!(addMenuItem:)),
            mtm,
        )
    };
    content.addSubview(&add_btn);
    ADD_BTN.with(|v| *v.borrow_mut() = Some(add_btn));

    let scroll = NSScrollView::initWithFrame(
        NSScrollView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 100.0)),
    );
    scroll.setBorderType(NSBorderType::BezelBorder);
    scroll.setHasVerticalScroller(true);
    scroll.setDrawsBackground(true);
    content.addSubview(&scroll);
    MENU_SCROLL.with(|s| *s.borrow_mut() = Some(scroll));

    // ── Per-item options editor ─────────────────────────────────────────
    let editor = NSView::new(mtm);
    content.addSubview(&editor);
    EDITOR_HOST.with(|e| *e.borrow_mut() = Some(editor));

    // ── New-file template section ───────────────────────────────────────
    let section = NSView::new(mtm);
    content.addSubview(&section);
    TPL_SECTION.with(|s| *s.borrow_mut() = Some(section.clone()));

    let t_sec = NSTextField::labelWithString(&NSString::from_str("新建文件类型"), mtm);
    t_sec.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
    t_sec.setTextColor(Some(&NSColor::secondaryLabelColor()));
    section.addSubview(&t_sec);
    TPL_TITLE.with(|t| *t.borrow_mut() = Some(t_sec));

    let t_hint = caption(
        mtm,
        "右键「新建文件 ▸」里的类型；点击一行可修改，名称需含后缀，如 笔记.md",
        0.0,
        0.0,
        100.0,
    );
    section.addSubview(&t_hint);
    TPL_HINT.with(|t| *t.borrow_mut() = Some(t_hint));

    let tpl_scroll = NSScrollView::initWithFrame(
        NSScrollView::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 100.0)),
    );
    tpl_scroll.setBorderType(NSBorderType::BezelBorder);
    tpl_scroll.setHasVerticalScroller(true);
    tpl_scroll.setDrawsBackground(true);
    section.addSubview(&tpl_scroll);
    TEMPLATE_SCROLL.with(|s| *s.borrow_mut() = Some(tpl_scroll));

    let name_field = NSTextField::initWithFrame(
        NSTextField::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 28.0)),
    );
    name_field.setEditable(true);
    name_field.setBezeled(true);
    name_field.setDrawsBackground(true);
    name_field.setPlaceholderString(Some(&NSString::from_str("名称，如 笔记.md")));
    // Return saves: add the type, or update the selected one.
    unsafe { name_field.setTarget(Some(delegate.as_ref())) };
    unsafe { name_field.setAction(Some(sel!(addTemplate:))) };
    section.addSubview(&name_field);
    TPL_NAME_FIELD.with(|f| *f.borrow_mut() = Some(name_field));

    let content_field = NSTextField::initWithFrame(
        NSTextField::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(100.0, 28.0)),
    );
    content_field.setEditable(true);
    content_field.setBezeled(true);
    content_field.setDrawsBackground(true);
    content_field.setPlaceholderString(Some(&NSString::from_str("初始内容（可留空）")));
    // Return saves: add the type, or update the selected one.
    unsafe { content_field.setTarget(Some(delegate.as_ref())) };
    unsafe { content_field.setAction(Some(sel!(addTemplate:))) };
    section.addSubview(&content_field);
    TPL_CONTENT_FIELD.with(|f| *f.borrow_mut() = Some(content_field));

    let tpl_add = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("＋ 添加类型"),
            Some(delegate.as_ref()),
            Some(sel!(addTemplate:)),
            mtm,
        )
    };
    // Never let the title wrap: a wrapped button looks broken in this row.
    tpl_add.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    section.addSubview(&tpl_add);
    TPL_ADD.with(|b| *b.borrow_mut() = Some(tpl_add));

    let tpl_new = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("＋ 新建"),
            Some(delegate.as_ref()),
            Some(sel!(newTemplate:)),
            mtm,
        )
    };
    tpl_new.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    tpl_new.setToolTip(Some(&NSString::from_str("清空编辑区，添加一个新的类型")));
    section.addSubview(&tpl_new);
    TPL_NEW.with(|b| *b.borrow_mut() = Some(tpl_new));

    // ── Bottom bar ──────────────────────────────────────────────────────
    let mut buttons = Vec::new();
    for (label, action) in [
        ("打开扩展设置", sel!(openSettings:)),
        ("重启 Finder", sel!(restartFinder:)),
    ] {
        let b = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(label),
                Some(delegate.as_ref()),
                Some(action),
                mtm,
            )
        };
        content.addSubview(&b);
        buttons.push(b);
    }
    BOTTOM_BUTTONS.with(|b| *b.borrow_mut() = Some(buttons));

    let footer = NSTextField::labelWithString(
        &NSString::from_str("改动即时保存，Finder 菜单自动更新"),
        mtm,
    );
    footer.setFont(Some(&NSFont::systemFontOfSize(11.0)));
    footer.setTextColor(Some(&NSColor::tertiaryLabelColor()));
    content.addSubview(&footer);
    FOOTER.with(|f| *f.borrow_mut() = Some(footer));
}

/// Lay every control out for the content view's current size.
///
/// Everything is placed from the current size, so the window can be resized
/// freely: the list grows with it and the template list takes whatever the
/// editor leaves.
fn layout(mtm: MainThreadMarker) {
    let Some(content) = CONTENT.with(|c| c.borrow().clone()) else {
        return;
    };
    let size = content.frame().size;
    let (w, h) = (size.width, size.height);
    WINDOW_SIZE.with(|c| c.set((w, h)));
    let pad = 28.0;
    let cw = (w - pad * 2.0).max(200.0);
    PAD.with(|p| p.set(pad));
    CONTENT_W.with(|c| c.set(cw));

    // ── Fixed header ───────────────────────────────────────────────────
    if let Some(v) = ICON_VIEW.with(|v| v.borrow().clone()) {
        set_frame(&v, pad, h - 86.0, 56.0, 56.0);
    }
    if let Some(l) = TITLE_LABEL.with(|v| v.borrow().clone()) {
        set_frame(&l, pad + 70.0, h - 78.0, cw - 70.0, 36.0);
    }
    if let Some(l) = SUBTITLE_LABEL.with(|v| v.borrow().clone()) {
        set_frame(&l, pad + 70.0, h - 52.0, cw - 70.0, 22.0);
    }

    // ── Menu item section header ───────────────────────────────────────
    let sec_y = h - 108.0;
    if let Some(l) = MENU_TITLE.with(|v| v.borrow().clone()) {
        set_frame(&l, pad, sec_y, cw, 20.0);
    }
    let add_y = sec_y - 38.0;
    if let Some(p) = ACTION_POPUP.with(|p| p.borrow().clone()) {
        set_frame(&p, pad, add_y, cw - 110.0, 30.0);
    }
    if let Some(b) = ADD_BTN.with(|v| v.borrow().clone()) {
        set_frame(&b, pad + cw - 100.0, add_y, 100.0, 30.0);
    }

    // ── Fixed footer ───────────────────────────────────────────────────
    if let Some(btns) = BOTTOM_BUTTONS.with(|b| b.borrow().clone()) {
        for (i, b) in btns.iter().enumerate() {
            set_frame(b, pad + i as f64 * 150.0, 58.0, 140.0, 28.0);
        }
    }
    if let Some(f) = FOOTER.with(|f| f.borrow().clone()) {
        set_frame(&f, pad, 36.0, cw, 18.0);
    }

    // ── Flexible middle: list + editor + template section ──────────────
    let list_top = add_y - 10.0;
    let bottom_top = 96.0;
    let avail = (list_top - bottom_top).max(200.0);
    let editor_h = editor_height();
    // The template section needs its title, hint, one row and the input row.
    let tpl_min = 150.0;
    let gap = 18.0;
    let list_h = ((avail - editor_h - tpl_min - gap * 2.0) * 0.5)
        .clamp(90.0, (avail - editor_h - tpl_min - gap * 2.0).max(90.0));
    let list_bottom = list_top - list_h;
    let doc_w = (cw - 2.0).max(100.0);
    if let Some(scroll) = MENU_SCROLL.with(|s| s.borrow().clone()) {
        set_frame(&scroll, pad, list_bottom, cw, list_h);
        rebuild_menu_doc(mtm, doc_w, list_h - 2.0);
    }

    // Editor under the list; the template section takes the rest.
    let editor_top = list_bottom - gap;
    EDITOR_TOP.with(|t| t.set(editor_top));
    layout_item_editor(mtm, editor_top, editor_h);
    let tpl_top = editor_top - editor_h - gap;
    layout_template_section(mtm, tpl_top, bottom_top);
}

/// Height the options editor needs for the current selection.
fn editor_height() -> f64 {
    let cfg = edit_config();
    let sel = SELECTED_ITEM
        .with(|c| c.get())
        .filter(|&i| i < cfg.menu.items.len());
    match sel.map(|i| &cfg.menu.items[i].action) {
        Some(Action::OpenInTerminal) | Some(Action::RevealInTerminal) => {
            ITEM_EDITOR_HEADER + ITEM_EDITOR_TERMINAL
        }
        Some(Action::OpenInEditor) => ITEM_EDITOR_HEADER + ITEM_EDITOR_EDITOR,
        _ => ITEM_EDITOR_HEADER,
    }
}

/// Rebuild the menu list document view, keeping the scroll position and the
/// selected row visible.
fn rebuild_menu_doc(mtm: MainThreadMarker, width: f64, height: f64) {
    let old_offset = MENU_SCROLL.with(|s| {
        s.borrow().as_ref().map(|scroll| scroll.contentView().bounds().origin)
    });
    let doc = menu_list_view(mtm, width, height);
    let Some(scroll) = MENU_SCROLL.with(|s| s.borrow().clone()) else {
        return;
    };
    scroll.setDocumentView(Some(&doc));
    let clip = scroll.contentView();
    if let Some(origin) = old_offset {
        clip.scrollToPoint(origin);
    }
    if let Some(idx) = SELECTED_ITEM.with(|c| c.get()) {
        let row_y = doc.frame().size.height - (idx as f64 + 1.0) * ROW_H;
        let row = NSRect::new(NSPoint::new(0.0, row_y), NSSize::new(width, ROW_H));
        doc.scrollRectToVisible(row);
    }
    scroll.reflectScrolledClipView(&clip);
}

/// Place the template section between `top` and `bottom` (in content
/// coordinates) and rebuild its rows.
fn layout_template_section(mtm: MainThreadMarker, top: f64, bottom: f64) {
    let Some(section) = TPL_SECTION.with(|s| s.borrow().clone()) else {
        return;
    };
    let pad = PAD.with(|p| p.get());
    let cw = CONTENT_W.with(|c| c.get());
    let sec_h = (top - bottom).max(120.0);
    set_frame(&section, pad, bottom, cw, sec_h);
    if let Some(t) = TPL_TITLE.with(|t| t.borrow().clone()) {
        set_frame(&t, 0.0, sec_h - 22.0, cw, 20.0);
    }
    if let Some(t) = TPL_HINT.with(|t| t.borrow().clone()) {
        set_frame(&t, 0.0, sec_h - 44.0, cw, 18.0);
    }
    // Bottom row: name field, content field, add button. The button needs
    // room for its title on one line; narrow windows get a smaller name field
    // rather than a wrapped button label.
    let row_y = 8.0;
    sync_template_buttons();
    // Let AppKit measure the titles so the buttons never wrap their text.
    // The add button's title switches between two strings, so reserve the
    // width of the wider one.
    let add_w = TPL_ADD
        .with(|b| {
            let b = b.borrow().as_ref()?.clone();
            let mut w: f64 = 0.0;
            for title in ["＋ 添加类型", "保存修改"] {
                b.setTitle(&NSString::from_str(title));
                b.sizeToFit();
                w = w.max(b.frame().size.width.ceil());
            }
            sync_template_buttons();
            Some(w + 8.0)
        })
        .unwrap_or(104.0)
        .min(cw);
    let new_w = TPL_NEW
        .with(|b| {
            let b = b.borrow().as_ref()?.clone();
            if b.isHidden() {
                return Some(0.0);
            }
            b.sizeToFit();
            Some(b.frame().size.width.ceil() + 16.0)
        })
        .unwrap_or(0.0);
    let name_w = (cw * 0.32)
        .clamp(140.0, 200.0)
        .min((cw - add_w - new_w - 100.0).max(80.0));
    if let Some(f) = TPL_NAME_FIELD.with(|f| f.borrow().clone()) {
        set_frame(&f, 0.0, row_y, name_w, 28.0);
    }
    let content_x = name_w + 10.0;
    if let Some(f) = TPL_CONTENT_FIELD.with(|f| f.borrow().clone()) {
        let w = (cw - content_x - add_w - new_w - 10.0).max(80.0);
        set_frame(&f, content_x, row_y, w, 28.0);
    }
    if let Some(b) = TPL_ADD.with(|b| b.borrow().clone()) {
        set_frame(&b, cw - add_w, row_y, add_w, 28.0);
    }
    if new_w > 0.0 {
        if let Some(b) = TPL_NEW.with(|b| b.borrow().clone()) {
            set_frame(&b, cw - add_w - new_w, row_y, new_w - 8.0, 28.0);
        }
    }
    let list_h = (sec_h - 54.0 - 44.0).max(30.0);
    if let Some(scroll) = TEMPLATE_SCROLL.with(|s| s.borrow().clone()) {
        set_frame(&scroll, 0.0, 44.0, cw, list_h);
    }
    rebuild_templates(mtm);
}

/// Small helpers for frame changes.
fn set_frame(v: &NSView, x: f64, y: f64, w: f64, h: f64) {
    v.setFrame(NSRect::new(NSPoint::new(x, y), NSSize::new(w.max(1.0), h.max(1.0))));
}

/// Load the app's icon. NSImage needs extra objc2 feature flags to load a
/// file directly, so we use a system symbol — visually consistent and cheap.
fn app_icon(_mtm: MainThreadMarker) -> Option<Retained<NSImage>> {
    NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str("cursorarrow.click.2"),
        None,
    )
}

/// Tag identifying the action popup button.
const ACTION_POPUP_TAG: isize = 9001;

/// The popup's current selection, if any.
fn selected_popup_index() -> Option<isize> {
    ACTION_POPUP.with(|p| p.borrow().as_ref().map(|popup| popup.indexOfSelectedItem()))
}

/// Re-layout after a change to the items (selection, add, delete, rename).
fn rebuild_editor_list(mtm: MainThreadMarker) {
    layout(mtm);
}

/// The row height in the menu list.
const ROW_H: f64 = 40.0;

/// Text of a text field, or empty.
fn field_text(field: &'static std::thread::LocalKey<std::cell::RefCell<Option<Retained<NSTextField>>>>) -> String {
    field
        .with(|f| f.borrow().as_ref().map(|f| f.stringValue().to_string()))
        .unwrap_or_default()
}

/// Empty the template name / content fields.
fn clear_template_fields() {
    if let Some(f) = TPL_NAME_FIELD.with(|f| f.borrow().clone()) {
        f.setStringValue(&NSString::from_str(""));
    }
    if let Some(f) = TPL_CONTENT_FIELD.with(|f| f.borrow().clone()) {
        f.setStringValue(&NSString::from_str(""));
    }
}

/// Update the add/save button's title and the visibility of "＋ 新建" to
/// match whether a template is being edited.
fn sync_template_buttons() {
    let editing = SELECTED_TEMPLATE.with(|c| c.get()).is_some();
    if let Some(b) = TPL_ADD.with(|b| b.borrow().clone()) {
        let title = if editing { "保存修改" } else { "＋ 添加类型" };
        b.setTitle(&NSString::from_str(title));
        b.sizeToFit();
    }
    if let Some(b) = TPL_NEW.with(|b| b.borrow().clone()) {
        b.setHidden(!editing);
    }
}

/// Rebuild the new-file template list.
fn rebuild_templates(mtm: MainThreadMarker) {
    let Some(scroll) = TEMPLATE_SCROLL.with(|s| s.borrow().clone()) else {
        return;
    };
    let cfg = edit_config();
    let width = (CONTENT_W.with(|w| w.get()) - 20.0).max(200.0);
    let doc = NSView::new(mtm);
    let count = cfg.menu.new_file_templates.len();
    // At least as tall as the visible area, so the view never scrolls to a
    // blank region above the first row.
    let visible_h = scroll.contentView().bounds().size.height;
    let content_h = (count as f64 * TPL_ROW_H).max(visible_h).max(78.0);
    doc.setFrameSize(NSSize::new(width, content_h));
    let delegate = NSApplication::sharedApplication(mtm).delegate();
    let selected = SELECTED_TEMPLATE.with(|c| c.get());

    for (i, tpl) in cfg.menu.new_file_templates.iter().enumerate() {
        let y = content_h - (i as f64 + 1.0) * TPL_ROW_H;
        let row = NSView::new(mtm);
        row.setFrame(NSRect::new(NSPoint::new(0.0, y), NSSize::new(width, TPL_ROW_H)));

        if selected == Some(i) {
            let hl = NSBox::initWithFrame(
                NSBox::alloc(mtm),
                NSRect::new(
                    NSPoint::new(4.0, 2.0),
                    NSSize::new(width - 8.0, TPL_ROW_H - 4.0),
                ),
            );
            hl.setBoxType(NSBoxType::Custom);
            hl.setBorderWidth(0.0);
            hl.setCornerRadius(6.0);
            hl.setFillColor(&selection_color());
            row.addSubview(&hl);
        }

        let has_content = tpl.content.as_deref().is_some_and(|c| !c.is_empty());
        let label = NSTextField::labelWithString(
            &NSString::from_str(&format!(
                "{}{}",
                tpl.name,
                if has_content { "  ·  含初始内容" } else { "" }
            )),
            mtm,
        );
        label.setFont(Some(&NSFont::systemFontOfSize(12.5)));
        label.setFrameSize(NSSize::new(width - 60.0, 20.0));
        label.setFrameOrigin(NSPoint::new(10.0, 6.0));
        row.addSubview(&label);

        // Transparent button covering the row: click to edit that template.
        let pick = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(""),
                delegate.as_ref().map(|d| d.as_ref()),
                Some(sel!(selectTemplate:)),
                mtm,
            )
        };
        pick.setFrameSize(NSSize::new(width - 44.0, TPL_ROW_H));
        pick.setFrameOrigin(NSPoint::new(0.0, 0.0));
        pick.setTag(i as isize);
        pick.setBordered(false);
        // Taking focus makes AppKit scroll the row into view on click.
        pick.setRefusesFirstResponder(true);
        row.addSubview(&pick);

        let del = trash_button(
            mtm,
            delegate.as_ref().map(|d| d.as_ref()),
            sel!(deleteTemplate:),
            i as isize,
        );
        del.setFrameSize(NSSize::new(20.0, 20.0));
        del.setFrameOrigin(NSPoint::new(width - 30.0, 6.0));
        row.addSubview(&del);

        doc.addSubview(&row);
    }
    scroll.setDocumentView(Some(&doc));
    // Keep the scroll position when it is still valid; otherwise start at the
    // top. (Only scrollable when the rows overflow the visible area.)
    let clip = scroll.contentView();
    let max_y = (content_h - clip.bounds().size.height).max(0.0);
    let y = clip.bounds().origin.y.clamp(0.0, max_y);
    clip.scrollToPoint(NSPoint::new(0.0, y));
    scroll.reflectScrolledClipView(&clip);
}

/// Row background colour for the selected item.
fn selection_color() -> Retained<NSColor> {
    NSColor::selectedContentBackgroundColor()
}

/// A small borderless trash-icon button for a list row.
fn trash_button(
    mtm: MainThreadMarker,
    target: Option<&AnyObject>,
    action: objc2::runtime::Sel,
    tag: isize,
) -> Retained<NSButton> {
    let btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(""),
            target,
            Some(action),
            mtm,
        )
    };
    if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
        &NSString::from_str("trash"),
        None,
    ) {
        img.setSize(NSSize::new(14.0, 14.0));
        btn.setImage(Some(&img));
    }
    btn.setBordered(false);
    btn.setToolTip(Some(&NSString::from_str("删除")));
    btn.setTag(tag);
    // Taking focus makes AppKit scroll the row into view on click.
    btn.setRefusesFirstResponder(true);
    btn
}

/// Small grey label.
fn caption(mtm: MainThreadMarker, text: &str, x: f64, y: f64, w: f64) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    l.setFont(Some(&NSFont::systemFontOfSize(12.0)));
    l.setTextColor(Some(&NSColor::secondaryLabelColor()));
    l.setFrameSize(NSSize::new(w, 18.0));
    l.setFrameOrigin(NSPoint::new(x, y));
    l
}

/// The current text of the custom terminal command field.
fn custom_command_text() -> String {
    TERMINAL_FIELD
        .with(|f| f.borrow().as_ref().map(|f| f.stringValue().to_string()))
        .unwrap_or_default()
}

/// Editor height for a plain item (title + display-name row + hint).
const ITEM_EDITOR_HEADER: f64 = 86.0;
/// Extra height for the terminal choice rows.
const ITEM_EDITOR_TERMINAL: f64 = 126.0;
/// Extra height for the editor choice rows (same layout as the terminal ones).
const ITEM_EDITOR_EDITOR: f64 = ITEM_EDITOR_TERMINAL;

/// (Re)build the options editor at `top` with the given `height`.
///
/// Every item can rename itself; the terminal actions also choose the
/// terminal app. Positions are measured down from `top`, so the editor works
/// at any window size.
fn layout_item_editor(mtm: MainThreadMarker, top: f64, height: f64) {
    let host = EDITOR_HOST.with(|e| e.borrow().clone());
    let Some(host) = host else {
        return;
    };
    for v in host.subviews().iter() {
        v.removeFromSuperview();
    }
    let pad = PAD.with(|p| p.get());
    let cw = CONTENT_W.with(|c| c.get());
    set_frame(&host, pad, top - height, cw, height);
    let w = cw;

    let cfg = edit_config();
    let sel = SELECTED_ITEM
        .with(|c| c.get())
        .filter(|&i| i < cfg.menu.items.len());

    TERMINAL_POPUP.with(|p| *p.borrow_mut() = None);
    TERMINAL_FIELD.with(|f| *f.borrow_mut() = None);
    EDITOR_POPUP.with(|p| *p.borrow_mut() = None);
    EDITOR_FIELD.with(|f| *f.borrow_mut() = None);
    TITLE_FIELD.with(|f| *f.borrow_mut() = None);

    let head = NSTextField::labelWithString(&NSString::from_str("菜单项设置"), mtm);
    head.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
    head.setTextColor(Some(&NSColor::secondaryLabelColor()));
    set_frame(&head, 0.0, height - 22.0, w, 20.0);
    host.addSubview(&head);

    let Some(idx) = sel else {
        let hint = caption(mtm, "在列表中点选一个菜单项，即可修改它的名称和选项。", 0.0, height - 48.0, w);
        host.addSubview(&hint);
        return;
    };
    let item = &cfg.menu.items[idx];

    // ── Display name (top - 52 …) ──────────────────────────────────────
    let name_y = height - 22.0 - 40.0;
    // Wide enough for four CJK glyphs plus margin; a label narrower than its
    // text wraps and overlaps the field next to it.
    let label_w = 64.0;
    let label = caption(mtm, "显示名称", 0.0, name_y + 5.0, label_w);
    host.addSubview(&label);
    let field_w = (w - label_w - 110.0).max(80.0);
    let name_field = NSTextField::initWithFrame(
        NSTextField::alloc(mtm),
        NSRect::new(NSPoint::new(label_w, name_y), NSSize::new(field_w, 28.0)),
    );
    name_field.setEditable(true);
    name_field.setBezeled(true);
    name_field.setDrawsBackground(true);
    name_field.setPlaceholderString(Some(&NSString::from_str("右键菜单中显示的文字")));
    name_field.setFont(Some(&NSFont::systemFontOfSize(12.5)));
    name_field.setStringValue(&NSString::from_str(&item.title));
    unsafe { name_field.setTarget(Some(app_delegate().as_ref())) };
    unsafe { name_field.setAction(Some(sel!(applyItemTitle:))) };
    host.addSubview(&name_field);
    TITLE_FIELD.with(|f| *f.borrow_mut() = Some(name_field));

    let name_btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("应用名称"),
            Some(app_delegate().as_ref()),
            Some(sel!(applyItemTitle:)),
            mtm,
        )
    };
    set_frame(&name_btn, w - 100.0, name_y, 100.0, 28.0);
    host.addSubview(&name_btn);

    let hint = caption(
        mtm,
        &format!(
            "按回车或点「应用名称」保存；支持 {{name}} {{parent}} {{path}}。动作：{}",
            item.action.label()
        ),
        0.0,
        name_y - 20.0,
        w,
    );
    host.addSubview(&hint);

    if height < ITEM_EDITOR_HEADER + 10.0 {
        return;
    }

    if item.action == Action::OpenInEditor {
        layout_editor_choice(mtm, &host, item.editor.as_deref(), w);
        return;
    }

    // ── Terminal choice (bottom part of the editor) ────────────────────
    let base = 6.0; // bottom margin
    let term_label_y = base + 100.0;
    host.addSubview(&caption(mtm, "使用的终端", 0.0, term_label_y, 120.0));
    const TERM_LABEL_W: f64 = 120.0;

    let setting = item.terminal.as_deref().map(TerminalSetting::from_config);
    let (preset_key, custom) = match &setting {
        Some(TerminalSetting::Preset(k)) => (Some(k.as_str()), ""),
        Some(TerminalSetting::Custom(c)) => (None, c.as_str()),
        None => (None, ""),
    };

    let popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(NSPoint::new(TERM_LABEL_W, term_label_y - 6.0), NSSize::new((w - TERM_LABEL_W).max(80.0), 30.0)),
        false,
    );
    let mut names: Vec<Retained<NSString>> = vec![NSString::from_str("系统默认（Terminal）")];
    for p in terminal::PRESETS {
        let label = if terminal::is_installed(p) {
            p.label.to_string()
        } else {
            format!("{}（未安装）", p.label)
        };
        names.push(NSString::from_str(&label));
    }
    names.push(NSString::from_str("自定义命令…"));
    popup.addItemsWithTitles(&NSArray::from_retained_slice(&names));
    let selected_row = match (preset_key, setting.is_some()) {
        (None, true) => (terminal::PRESETS.len() + 1) as isize,
        (None, false) => 0,
        (Some(k), _) => terminal::PRESETS
            .iter()
            .position(|p| p.key == k)
            .map(|i| i as isize + 1)
            .unwrap_or(0),
    };
    popup.selectItemAtIndex(selected_row);
    unsafe { popup.setTarget(Some(app_delegate().as_ref())) };
    unsafe { popup.setAction(Some(sel!(setTerminalPreset:))) };
    host.addSubview(&popup);
    TERMINAL_POPUP.with(|p| *p.borrow_mut() = Some(popup));

    let field = NSTextField::initWithFrame(
        NSTextField::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, base + 44.0), NSSize::new(w, 28.0)),
    );
    field.setEditable(true);
    field.setBezeled(true);
    field.setDrawsBackground(true);
    field.setPlaceholderString(Some(&NSString::from_str(
        "自定义命令，用 {dir} 表示目录，例如：open -a Warp --args --cwd {dir}",
    )));
    field.setFont(Some(&NSFont::systemFontOfSize(12.5)));
    field.setStringValue(&NSString::from_str(custom));
    host.addSubview(&field);
    TERMINAL_FIELD.with(|f| *f.borrow_mut() = Some(field));

    let apply = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("应用自定义命令"),
            Some(app_delegate().as_ref()),
            Some(sel!(applyTerminalCustom:)),
            mtm,
        )
    };
    set_frame(&apply, 0.0, base, 140.0, 28.0);
    host.addSubview(&apply);

    let note = caption(
        mtm,
        "命令经 sh -c 执行；{dir} 会替换为带引号的当前目录。",
        152.0,
        base + 5.0,
        (w - 152.0).max(80.0),
    );
    host.addSubview(&note);
}

/// The editor rows of an `OpenInEditor` item: a preset popup, an "other app"
/// button, and a custom command field — same vertical layout as the terminal
/// rows.
fn layout_editor_choice(mtm: MainThreadMarker, host: &NSView, value: Option<&str>, w: f64) {
    let base = 6.0; // bottom margin
    let row_y = base + 100.0;
    const LABEL_W: f64 = 120.0;
    host.addSubview(&caption(mtm, "使用的编辑器", 0.0, row_y, LABEL_W));

    let setting = value.map(EditorSetting::from_config);
    let (preset_key, other_app, custom) = match &setting {
        Some(EditorSetting::Preset(k)) => (Some(k.as_str()), None, ""),
        Some(EditorSetting::App(a)) => (None, Some(a.as_str()), ""),
        Some(EditorSetting::Custom(c)) => (None, None, c.as_str()),
        None => (None, None, ""),
    };

    let popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(
            NSPoint::new(LABEL_W, row_y - 6.0),
            NSSize::new((w - LABEL_W).max(80.0), 30.0),
        ),
        false,
    );
    // Only editors that are actually installed are offered.
    let installed: Vec<&'static editor::EditorPreset> = editor::installed_presets().collect();
    let mut names: Vec<Retained<NSString>> = vec![NSString::from_str("文本编辑（系统默认）")];
    for p in &installed {
        names.push(NSString::from_str(p.label));
    }
    // The "other app" row appears only when one is configured; choosing it
    // keeps that app (the button next to the popup changes it).
    if let Some(app) = other_app {
        names.push(NSString::from_str(&format!(
            "其他应用：{}",
            app_bundle_name(app)
        )));
    }
    popup.addItemsWithTitles(&NSArray::from_retained_slice(&names));
    let selected_row = if preset_key.is_some() {
        preset_key
            .and_then(|k| installed.iter().position(|p| p.key == k))
            .map(|i| i as isize + 1)
            .unwrap_or(0)
    } else if other_app.is_some() {
        (installed.len() + 1) as isize
    } else {
        0
    };
    popup.selectItemAtIndex(selected_row);
    unsafe { popup.setTarget(Some(app_delegate().as_ref())) };
    unsafe { popup.setAction(Some(sel!(setEditorPreset:))) };
    host.addSubview(&popup);
    EDITOR_POPUP.with(|p| *p.borrow_mut() = Some(popup));

    let choose = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("选择其他应用…"),
            Some(app_delegate().as_ref()),
            Some(sel!(chooseEditorApp:)),
            mtm,
        )
    };
    set_frame(&choose, 0.0, base + 66.0, 140.0, 28.0);
    host.addSubview(&choose);
    // The app in use, shown inside the button row, right of the button.
    let note = caption(
        mtm,
        "",
        150.0,
        base + 71.0,
        (w - 150.0).max(80.0),
    );
    note.setStringValue(&NSString::from_str(&format!(
        "当前：{}",
        match &setting {
        None => "文本编辑（TextEdit）".to_string(),
        Some(EditorSetting::Preset(k)) => editor::preset(k)
            .map(|p| p.label.to_string())
            .unwrap_or_else(|| k.clone()),
        Some(EditorSetting::App(a)) => app_bundle_name(a),
        Some(EditorSetting::Custom(_)) => "自定义命令".to_string(),
        }
    )));
    host.addSubview(&note);

    let field = NSTextField::initWithFrame(
        NSTextField::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, base + 34.0), NSSize::new(w, 28.0)),
    );
    field.setEditable(true);
    field.setBezeled(true);
    field.setDrawsBackground(true);
    field.setPlaceholderString(Some(&NSString::from_str(
        "自定义命令，{file} 为文件路径，例如：code {file}",
    )));
    field.setFont(Some(&NSFont::systemFontOfSize(12.5)));
    field.setStringValue(&NSString::from_str(custom));
    host.addSubview(&field);
    EDITOR_FIELD.with(|f| *f.borrow_mut() = Some(field));

    let apply = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("应用自定义命令"),
            Some(app_delegate().as_ref()),
            Some(sel!(applyEditorCustom:)),
            mtm,
        )
    };
    set_frame(&apply, 0.0, base, 140.0, 28.0);
    host.addSubview(&apply);

    let note = caption(
        mtm,
        "命令经 sh -c 执行；{file} 会替换为带引号的文件路径。",
        152.0,
        base + 5.0,
        (w - 152.0).max(80.0),
    );
    host.addSubview(&note);
}

/// "Visual Studio Code.app" for a bundle name or path.
fn app_bundle_name(app: &str) -> String {
    let last = app.rsplit('/').next().unwrap_or(app);
    last.strip_suffix(".app").unwrap_or(last).to_string()
}

/// The app delegate, as an object to use as a control target.
fn app_delegate() -> Retained<ProtocolObject<dyn NSApplicationDelegate>> {
    let mtm = MainThreadMarker::new().expect("main thread");
    NSApplication::sharedApplication(mtm)
        .delegate()
        .expect("app delegate is set in main()")
}

/// Load the config being edited (from disk on first use).
fn edit_config() -> Config {
    let mut guard = EDIT_CONFIG.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(Config::load());
    }
    guard.clone().unwrap()
}

/// Reload templates and terminal choices from disk before a write, so edits
/// made directly in `config.json` while the app is open are not lost.
fn merge_from_disk(mut cfg: Config) -> Config {
    let disk = Config::load();
    if disk.menu.items.len() == cfg.menu.items.len() {
        for (mine, theirs) in cfg.menu.items.iter_mut().zip(disk.menu.items.iter()) {
            if mine.action == theirs.action {
                mine.terminal = theirs.terminal.clone();
                mine.editor = theirs.editor.clone();
            }
        }
    }
    cfg.menu.new_file_templates = disk.menu.new_file_templates;
    cfg
}

/// Persist the edited config and refresh the list.
fn save_config(cfg: &Config) {
    if let Err(e) = cfg.save() {
        eprintln!("CtsClick: could not save config: {e}");
    }
    *EDIT_CONFIG.lock().unwrap_or_else(|e| e.into_inner()) = Some(cfg.clone());
}

/// Build the document view for the menu list: one clickable row per item
/// (select it to edit its options) with a delete button on the right.
fn menu_list_view(mtm: MainThreadMarker, width: f64, height: f64) -> Retained<NSView> {
    let cfg = edit_config();
    let doc = NSView::new(mtm);
    let items = &cfg.menu.items;
    let content_h = (items.len() as f64 * ROW_H).max(height);
    doc.setFrameSize(NSSize::new(width, content_h));
    let selected = SELECTED_ITEM.with(|c| c.get());

    // NSView is bottom-left origin; lay rows out from the top.
    for (i, item) in items.iter().enumerate() {
        let y = content_h - (i as f64 + 1.0) * ROW_H;
        let row = NSView::new(mtm);
        row.setFrame(NSRect::new(NSPoint::new(0.0, y), NSSize::new(width, ROW_H)));

        if selected == Some(i) {
            let hl = NSBox::initWithFrame(
                NSBox::alloc(mtm),
                NSRect::new(
                    NSPoint::new(4.0, 2.0),
                    NSSize::new(width - 8.0, ROW_H - 4.0),
                ),
            );
            hl.setBoxType(NSBoxType::Custom);
            hl.setBorderWidth(0.0);
            hl.setCornerRadius(6.0);
            hl.setFillColor(&selection_color());
            row.addSubview(&hl);
        }

        let label = NSTextField::labelWithString(
            &NSString::from_str(&format!("{}  ·  {}", item.title, item.action.label())),
            mtm,
        );
        label.setFont(Some(&NSFont::systemFontOfSize(13.0)));
        label.setFrameSize(NSSize::new(width - 110.0, 24.0));
        label.setFrameOrigin(NSPoint::new(14.0, 8.0));
        row.addSubview(&label);

        // Transparent button covering the row: click to select it.
        let pick = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str(""),
                Some(app_delegate().as_ref()),
                Some(sel!(showItemEditor:)),
                mtm,
            )
        };
        pick.setFrameSize(NSSize::new(width - 44.0, ROW_H));
        pick.setFrameOrigin(NSPoint::new(0.0, 0.0));
        pick.setTag(i as isize);
        pick.setBordered(false);
        // Taking focus makes AppKit scroll the row into view on click.
        pick.setRefusesFirstResponder(true);
        row.addSubview(&pick);

        // Delete button on the right.
        let del = trash_button(
            mtm,
            Some(app_delegate().as_ref()),
            sel!(deleteMenuItem:),
            i as isize,
        );
        del.setFrameSize(NSSize::new(20.0, 20.0));
        del.setFrameOrigin(NSPoint::new(width - 30.0, 10.0));
        row.addSubview(&del);

        doc.addSubview(&row);
    }
    doc
}
