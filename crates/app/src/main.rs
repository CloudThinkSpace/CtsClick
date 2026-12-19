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

use ctsclick_core::menu::{Action, MenuItem, NewFileTemplate};
use ctsclick_core::terminal::{self, TerminalSetting};
use ctsclick_core::Config;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSBackingStoreType,
    NSBorderType, NSBox, NSBoxType, NSButton, NSColor, NSFont, NSImage, NSImageView, NSMenu,
    NSMenuItem, NSPopUpButton, NSScrollView, NSStatusBar, NSTextField, NSView, NSWindow,
    NSWindowDelegate, NSWindowStyleMask, NSWindowTitleVisibility,
};
use objc2_foundation::{NSArray, NSNotification, NSPoint, NSRect, NSSize, NSString};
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
    /// The container for the per-item options editor.
    static EDITOR_HOST: std::cell::RefCell<Option<Retained<NSView>>> =
        const { std::cell::RefCell::new(None) };
    /// The "terminal preset" popup (rebuilt per selected item).
    static TERMINAL_POPUP: std::cell::RefCell<Option<Retained<NSPopUpButton>>> =
        const { std::cell::RefCell::new(None) };
    /// The "custom terminal command" field.
    static TERMINAL_FIELD: std::cell::RefCell<Option<Retained<NSTextField>>> =
        const { std::cell::RefCell::new(None) };
    /// "Display name" input of the selected menu item's editor.
    static TITLE_FIELD: std::cell::RefCell<Option<Retained<NSTextField>>> =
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

        /// Append a new-file template from the name / content fields.
        #[unsafe(method(addTemplate:))]
        fn __add_template(&self, _sender: &AnyObject) {
            let mtm = MainThreadMarker::new().expect("main thread");
            let name = field_text(&TPL_NAME_FIELD).trim().to_string();
            if name.is_empty() {
                return;
            }
            let content = field_text(&TPL_CONTENT_FIELD);
            let mut cfg = merge_from_disk(edit_config());
            cfg.menu.new_file_templates.push(NewFileTemplate {
                name,
                content: if content.is_empty() { None } else { Some(content) },
                icon: None,
            });
            save_config(&cfg);
            if let Some(f) = TPL_NAME_FIELD.with(|f| f.borrow().clone()) {
                f.setStringValue(&NSString::from_str(""));
            }
            if let Some(f) = TPL_CONTENT_FIELD.with(|f| f.borrow().clone()) {
                f.setStringValue(&NSString::from_str(""));
            }
            rebuild_templates(mtm);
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
                rebuild_templates(mtm);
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
    fn show_window(&self, mtm: MainThreadMarker) {
        let w = 640.0;
        let h = 880.0;
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, h));
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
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

        let content = NSView::new(mtm);
        content.setFrameSize(NSSize::new(w, h));
        let pad = 28.0;
        let cw = w - pad * 2.0;

        // ── Header: icon + title + subtitle ─────────────────────────────
        if let Some(img) = app_icon(mtm) {
            let icon_view = NSImageView::new(mtm);
            icon_view.setImage(Some(&img));
            icon_view.setFrameSize(NSSize::new(56.0, 56.0));
            icon_view.setFrameOrigin(NSPoint::new(pad, h - 86.0));
            content.addSubview(&icon_view);
        }

        let title = NSTextField::labelWithString(&NSString::from_str("CtsClick"), mtm);
        title.setFont(Some(&NSFont::boldSystemFontOfSize(26.0)));
        title.setFrameSize(NSSize::new(300.0, 36.0));
        title.setFrameOrigin(NSPoint::new(pad + 70.0, h - 78.0));
        content.addSubview(&title);

        let subtitle =
            NSTextField::labelWithString(&NSString::from_str("右键增强 · 在下方管理菜单项"), mtm);
        subtitle.setFont(Some(&NSFont::systemFontOfSize(12.5)));
        subtitle.setTextColor(Some(&NSColor::secondaryLabelColor()));
        subtitle.setFrameSize(NSSize::new(400.0, 22.0));
        subtitle.setFrameOrigin(NSPoint::new(pad + 70.0, h - 52.0));
        content.addSubview(&subtitle);

        // ── Layout constants ────────────────────────────────────────────
        let sec_top = h - 110.0; // section title baseline
        let add_h = 44.0; // add bar row
        let list_top = sec_top - add_h;
        let list_h = 150.0;
        let list_bottom = list_top - list_h;
        // Tall enough for the whole editor (title, name row, terminal rows);
        // a shorter host lets its top spill into the list above.
        let opt_h = 230.0;
        let opt_top = list_bottom - 12.0;

        // ── Section title ───────────────────────────────────────────────
        let sec = NSTextField::labelWithString(&NSString::from_str("右键菜单项"), mtm);
        sec.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
        sec.setTextColor(Some(&NSColor::secondaryLabelColor()));
        sec.setFrameSize(NSSize::new(cw, 20.0));
        sec.setFrameOrigin(NSPoint::new(pad, sec_top + 4.0));
        content.addSubview(&sec);

        // ── Add bar (above the list) ────────────────────────────────────
        let add_y = list_top + 7.0;
        let popup = NSPopUpButton::initWithFrame_pullsDown(
            NSPopUpButton::alloc(mtm),
            NSRect::new(NSPoint::new(pad, add_y), NSSize::new(cw - 110.0, 30.0)),
            false,
        );
        let titles: Vec<Retained<NSString>> = Action::ALL
            .iter()
            .map(|a| NSString::from_str(a.label()))
            .collect();
        popup.addItemsWithTitles(&NSArray::from_retained_slice(&titles));
        popup.setTag(ACTION_POPUP_TAG);
        content.addSubview(&popup);
        ACTION_POPUP.with(|p| *p.borrow_mut() = Some(popup.clone()));

        let add_btn = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("＋ 添加"),
                Some(&*self),
                Some(sel!(addMenuItem:)),
                mtm,
            )
        };
        add_btn.setFrameSize(NSSize::new(100.0, 30.0));
        add_btn.setFrameOrigin(NSPoint::new(pad + cw - 100.0, add_y));
        content.addSubview(&add_btn);

        // ── Scrolling list of items ─────────────────────────────────────
        let scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm),
            NSRect::new(NSPoint::new(pad, list_bottom), NSSize::new(cw, list_h)),
        );
        scroll.setBorderType(NSBorderType::BezelBorder);
        scroll.setHasVerticalScroller(true);
        scroll.setDrawsBackground(true);
        let (lw, lh) = list_size();
        let doc = menu_list_view(mtm, lw, lh);
        scroll.setDocumentView(Some(&doc));
        content.addSubview(&scroll);
        MENU_SCROLL.with(|s| *s.borrow_mut() = Some(scroll.clone()));

        // ── Per-item options editor ─────────────────────────────────────
        let editor = NSView::new(mtm);
        editor.setFrame(NSRect::new(
            NSPoint::new(pad, opt_top - opt_h),
            NSSize::new(cw, opt_h),
        ));
        content.addSubview(&editor);
        EDITOR_HOST.with(|e| *e.borrow_mut() = Some(editor));
        rebuild_item_editor(mtm);

        // ── New-file templates ──────────────────────────────────────────
        let tpl_title_y = opt_top - opt_h - 26.0;
        let t_sec = NSTextField::labelWithString(&NSString::from_str("新建文件类型"), mtm);
        t_sec.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
        t_sec.setTextColor(Some(&NSColor::secondaryLabelColor()));
        t_sec.setFrameSize(NSSize::new(cw, 20.0));
        t_sec.setFrameOrigin(NSPoint::new(pad, tpl_title_y));
        content.addSubview(&t_sec);

        let t_hint = caption(
            mtm,
            "右键「新建文件 ▸」里的类型；名称需含后缀，如 笔记.md",
            pad,
            tpl_title_y - 22.0,
            cw,
        );
        content.addSubview(&t_hint);

        let tpl_list_top = tpl_title_y - 30.0;
        let tpl_list_h = 80.0;
        let tpl_scroll = NSScrollView::initWithFrame(
            NSScrollView::alloc(mtm),
            NSRect::new(
                NSPoint::new(pad, tpl_list_top - tpl_list_h),
                NSSize::new(cw, tpl_list_h),
            ),
        );
        tpl_scroll.setBorderType(NSBorderType::BezelBorder);
        tpl_scroll.setHasVerticalScroller(true);
        tpl_scroll.setDrawsBackground(true);
        content.addSubview(&tpl_scroll);
        TEMPLATE_SCROLL.with(|s| *s.borrow_mut() = Some(tpl_scroll.clone()));

        // Name + add button.
        let tpl_input_y = tpl_list_top - tpl_list_h - 38.0;
        let name_field = NSTextField::initWithFrame(
            NSTextField::alloc(mtm),
            NSRect::new(NSPoint::new(pad, tpl_input_y), NSSize::new(240.0, 28.0)),
        );
        name_field.setEditable(true);
        name_field.setBezeled(true);
        name_field.setDrawsBackground(true);
        name_field.setPlaceholderString(Some(&NSString::from_str("名称，如 笔记.md")));
        content.addSubview(&name_field);
        TPL_NAME_FIELD.with(|f| *f.borrow_mut() = Some(name_field.clone()));

        let content_field = NSTextField::initWithFrame(
            NSTextField::alloc(mtm),
            NSRect::new(
                NSPoint::new(pad + 250.0, tpl_input_y),
                NSSize::new(cw - 250.0 - 110.0, 28.0),
            ),
        );
        content_field.setEditable(true);
        content_field.setBezeled(true);
        content_field.setDrawsBackground(true);
        content_field.setPlaceholderString(Some(&NSString::from_str("初始内容（可留空）")));
        content.addSubview(&content_field);
        TPL_CONTENT_FIELD.with(|f| *f.borrow_mut() = Some(content_field.clone()));

        let tpl_add = unsafe {
            NSButton::buttonWithTitle_target_action(
                &NSString::from_str("＋ 添加类型"),
                Some(&*self),
                Some(sel!(addTemplate:)),
                mtm,
            )
        };
        tpl_add.setFrameSize(NSSize::new(100.0, 28.0));
        tpl_add.setFrameOrigin(NSPoint::new(pad + cw - 100.0, tpl_input_y));
        content.addSubview(&tpl_add);

        rebuild_templates(mtm);

        // ── Bottom action buttons ───────────────────────────────────────
        let by = 58.0;
        let mut bx = pad;
        for (label, action) in [
            ("打开扩展设置", sel!(openSettings:)),
            ("重启 Finder", sel!(restartFinder:)),
        ] {
            let b = unsafe {
                NSButton::buttonWithTitle_target_action(
                    &NSString::from_str(label),
                    Some(&*self),
                    Some(action),
                    mtm,
                )
            };
            b.setFrameSize(NSSize::new(140.0, 28.0));
            b.setFrameOrigin(NSPoint::new(bx, by));
            content.addSubview(&b);
            bx += 150.0;
        }

        let footer = NSTextField::labelWithString(
            &NSString::from_str("改动即时保存，Finder 菜单自动更新"),
            mtm,
        );
        footer.setFont(Some(&NSFont::systemFontOfSize(11.0)));
        footer.setTextColor(Some(&NSColor::tertiaryLabelColor()));
        footer.setFrameSize(NSSize::new(cw, 18.0));
        footer.setFrameOrigin(NSPoint::new(pad, by - 22.0));
        content.addSubview(&footer);

        window.setContentView(Some(&content));
        window.center();
        unsafe { window.setReleasedWhenClosed(false) };
        let app = NSApplication::sharedApplication(mtm);
        // Show the app in the Dock while the settings window is open
        // (windowWillClose: switches back to Accessory).
        app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        window.makeKeyAndOrderFront(None);
        MAIN_WINDOW.with(|w| *w.borrow_mut() = Some(window));
        app.activate();
    }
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

/// Width/height of the menu list, shared with the rebuild helper.
fn list_size() -> (f64, f64) {
    (568.0, 250.0)
}

/// The popup's current selection, if any.
fn selected_popup_index() -> Option<isize> {
    ACTION_POPUP.with(|p| p.borrow().as_ref().map(|popup| popup.indexOfSelectedItem()))
}

/// Rebuild the list document view and the options editor after a change.
///
/// Replacing the document view makes AppKit pick its own scroll position,
/// which can move the selected row out of sight. So we record the current
/// scroll offset, restore it, and make sure the selected row is visible.
fn rebuild_editor_list(mtm: MainThreadMarker) {
    let (w, h) = list_size();
    let old_offset = MENU_SCROLL.with(|s| {
        s.borrow().as_ref().map(|scroll| scroll.contentView().bounds().origin)
    });
    let doc = menu_list_view(mtm, w, h);
    let scroll = MENU_SCROLL.with(|s| s.borrow().clone());
    if let Some(scroll) = scroll {
        scroll.setDocumentView(Some(&doc));
        let clip = scroll.contentView();
        if let Some(origin) = old_offset {
            clip.scrollToPoint(origin);
        }
        // The selected row wins over the remembered offset: keep it on
        // screen, scrolling as little as possible.
        if let Some(idx) = SELECTED_ITEM.with(|c| c.get()) {
            let row_y = doc.frame().size.height - (idx as f64 + 1.0) * ROW_H;
            let row = NSRect::new(NSPoint::new(0.0, row_y), NSSize::new(w, ROW_H));
            doc.scrollRectToVisible(row);
        }
        scroll.reflectScrolledClipView(&clip);
    }
    rebuild_item_editor(mtm);
}

/// The row height in the menu list.
const ROW_H: f64 = 40.0;

/// Text of a text field, or empty.
fn field_text(field: &'static std::thread::LocalKey<std::cell::RefCell<Option<Retained<NSTextField>>>>) -> String {
    field
        .with(|f| f.borrow().as_ref().map(|f| f.stringValue().to_string()))
        .unwrap_or_default()
}

/// Rebuild the new-file template list.
fn rebuild_templates(mtm: MainThreadMarker) {
    let Some(scroll) = TEMPLATE_SCROLL.with(|s| s.borrow().clone()) else {
        return;
    };
    let cfg = edit_config();
    let width = 548.0;
    let doc = NSView::new(mtm);
    let count = cfg.menu.new_file_templates.len();
    let content_h = (count as f64 * TPL_ROW_H).max(78.0);
    doc.setFrameSize(NSSize::new(width, content_h));
    let delegate = NSApplication::sharedApplication(mtm).delegate();

    for (i, tpl) in cfg.menu.new_file_templates.iter().enumerate() {
        let y = content_h - (i as f64 + 1.0) * TPL_ROW_H;
        let row = NSView::new(mtm);
        row.setFrame(NSRect::new(NSPoint::new(0.0, y), NSSize::new(width, TPL_ROW_H)));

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

/// (Re)build the options editor for the selected menu item.
///
/// Currently exposes the terminal app choice for "Open in Terminal" and
/// "Reveal in Terminal": a preset list plus a free-form command. The choice
/// is stored on the item (`terminal`), so two such items can use different
/// terminals.
fn rebuild_item_editor(mtm: MainThreadMarker) {
    let host = EDITOR_HOST.with(|e| e.borrow().clone());
    let Some(host) = host else {
        return;
    };
    for v in host.subviews().iter() {
        v.removeFromSuperview();
    }
    let w = host.frame().size.width;

    let head = NSTextField::labelWithString(&NSString::from_str("菜单项设置"), mtm);
    head.setFont(Some(&NSFont::boldSystemFontOfSize(13.0)));
    head.setTextColor(Some(&NSColor::secondaryLabelColor()));
    head.setFrameSize(NSSize::new(w, 20.0));
    head.setFrameOrigin(NSPoint::new(0.0, 204.0));
    host.addSubview(&head);

    let cfg = edit_config();
    let sel = SELECTED_ITEM
        .with(|c| c.get())
        .filter(|&i| i < cfg.menu.items.len());

    // Reset the option controls; they are re-created below when relevant.
    TERMINAL_POPUP.with(|p| *p.borrow_mut() = None);
    TERMINAL_FIELD.with(|f| *f.borrow_mut() = None);
    TITLE_FIELD.with(|f| *f.borrow_mut() = None);

    let Some(idx) = sel else {
        host.addSubview(&caption(
            mtm,
            "在列表中点选一个菜单项，即可修改它的名称和选项。",
            0.0,
            172.0,
            w,
        ));
        return;
    };
    let item = &cfg.menu.items[idx];

    // ── Display name ───────────────────────────────────────────────────
    host.addSubview(&caption(mtm, "显示名称", 0.0, 172.0, 48.0));
    let name_field = NSTextField::initWithFrame(
        NSTextField::alloc(mtm),
        NSRect::new(NSPoint::new(48.0, 166.0), NSSize::new(w - 48.0 - 110.0, 28.0)),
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
    TITLE_FIELD.with(|f| *f.borrow_mut() = Some(name_field.clone()));

    let name_btn = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("应用名称"),
            Some(app_delegate().as_ref()),
            Some(sel!(applyItemTitle:)),
            mtm,
        )
    };
    name_btn.setFrameSize(NSSize::new(100.0, 28.0));
    name_btn.setFrameOrigin(NSPoint::new(w - 100.0, 166.0));
    host.addSubview(&name_btn);

    host.addSubview(&caption(
        mtm,
        &format!(
            "按回车或点「应用名称」保存；支持占位符 {{name}} {{parent}} {{path}}。动作：{}",
            item.action.label()
        ),
        0.0,
        144.0,
        w,
    ));

    // ── Terminal choice (meaningful for the two terminal actions) ──────
    if !matches!(item.action, Action::OpenInTerminal | Action::RevealInTerminal) {
        return;
    }
    host.addSubview(&caption(mtm, "使用的终端", 0.0, 106.0, 120.0));

    let setting = item.terminal.as_deref().map(TerminalSetting::from_config);
    let (preset_key, custom) = match &setting {
        Some(TerminalSetting::Preset(k)) => (Some(k.as_str()), ""),
        Some(TerminalSetting::Custom(c)) => (None, c.as_str()),
        None => (None, ""),
    };

    let popup = NSPopUpButton::initWithFrame_pullsDown(
        NSPopUpButton::alloc(mtm),
        NSRect::new(NSPoint::new(120.0, 100.0), NSSize::new(w - 120.0, 30.0)),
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
    TERMINAL_POPUP.with(|p| *p.borrow_mut() = Some(popup.clone()));

    // ── Custom command ─────────────────────────────────────────────────
    let field = NSTextField::initWithFrame(
        NSTextField::alloc(mtm),
        NSRect::new(NSPoint::new(0.0, 52.0), NSSize::new(w, 28.0)),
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
    TERMINAL_FIELD.with(|f| *f.borrow_mut() = Some(field.clone()));

    let apply = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str("应用自定义命令"),
            Some(app_delegate().as_ref()),
            Some(sel!(applyTerminalCustom:)),
            mtm,
        )
    };
    apply.setFrameSize(NSSize::new(140.0, 28.0));
    apply.setFrameOrigin(NSPoint::new(0.0, 14.0));
    host.addSubview(&apply);

    host.addSubview(&caption(
        mtm,
        "命令经 sh -c 执行；{dir} 会替换为带引号的当前目录。",
        152.0,
        20.0,
        w - 152.0,
    ));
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
