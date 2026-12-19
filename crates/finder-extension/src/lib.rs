//! CtsClick FinderSync extension.
//!
//! This is the `.appex` that the Finder loads. It subclasses `FIFinderSync`
//! and overrides `menuForMenuKind:` to inject our context menu. All heavy
//! lifting (menu construction, action dispatch) lives in `ctsclick-core` so
//! the Objective‑C layer stays as thin as possible.

use ctsclick_core::menu::Action;
use ctsclick_core::{Config, MenuSpec};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, ClassType, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSImage, NSMenu, NSMenuItem, NSWorkspace};
use objc2_finder_sync::{FIFinderSync, FIFinderSyncController, FIFinderSyncProtocol, FIMenuKind};
use objc2_foundation::{NSMutableArray, NSSet, NSURL, NSString};
use std::path::Path;

/// Return the current config, read fresh from disk every time.
///
/// The file is tiny (a few hundred bytes) and is only read when the user
/// opens the context menu, so always reading keeps edits from the host app's
/// settings window visible immediately — no restart, no mtime bookkeeping.
///
/// The host app writes to the *real* `~/Library/Application Support/`. In the
/// sandboxed extension `$HOME` is redirected into the container, so we resolve
/// the true home directory via `getpwuid` (which the sandbox does not
/// redirect) and look there first, then fall back to the candidates.
fn config() -> Config {
    // The sandbox denies reading the real Application Support directory, so
    // ask the host app (which is not sandboxed) for the config first.
    if let Some(cfg) = ctsclick_core::ipc::fetch_config() {
        diag(&format!("config: from host, items={}", cfg.menu.items.len()));
        return cfg;
    }

    let mut candidates = vec![real_home().join(
        "Library/Application Support/CtsClick/config.json",
    )];
    candidates.extend(ctsclick_core::config::config_candidates());

    let mut log = String::new();
    for path in candidates {
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let parsed = Config::parse(&text);
                log.push_str(&format!(
                    "\n  try {path:?}: {} bytes, parse={}",
                    text.len(),
                    parsed
                        .as_ref()
                        .map(|c| c.menu.items.len().to_string())
                        .unwrap_or_else(|e| format!("ERR {e}"))
                ));
                if let Ok(cfg) = parsed {
                    diag(&format!("config(){log}"));
                    return cfg;
                }
            }
            Err(e) => log.push_str(&format!("\n  try {path:?}: read ERR {e}")),
        }
    }
    diag(&format!("config(){log}\n  → falling back to default"));
    Config::default()
}

/// The real home directory, even inside a sandbox container.
fn real_home() -> std::path::PathBuf {
    // `getpwuid(getuid())->pw_dir` is not redirected by the app sandbox,
    // unlike `$HOME`. Fall back to `$HOME` if it fails.
    unsafe {
        let pwd = libc::getpwuid(libc::getuid());
        if !pwd.is_null() {
            let dir = (*pwd).pw_dir;
            if !dir.is_null() {
                return std::ffi::CStr::from_ptr(dir).to_string_lossy().into_owned().into();
            }
        }
    }
    std::env::var_os("HOME")
        .map(Into::into)
        .unwrap_or_else(|| std::path::PathBuf::from("/"))
}

/// The `FIMenuKind` of the menu currently on screen.
///
/// Finder reports the clicked folder itself in `selectedItemURLs` even for a
/// background click (`FIMenuKindContextualMenuForContainer`), so the
/// selection cannot tell us whether the click was on empty space. The menu
/// kind can, and `menuItemTapped:` has no such argument — so we remember the
/// kind recorded while building the menu the user is clicking in.
static LAST_MENU_KIND: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(FIMenuKind::ContextualMenuForContainer.0);

fn remember_menu_kind(kind: FIMenuKind) {
    LAST_MENU_KIND.store(kind.0, std::sync::atomic::Ordering::Relaxed);
}

/// True when the current context menu was opened on the folder background.
fn menu_is_background() -> bool {
    LAST_MENU_KIND.load(std::sync::atomic::Ordering::Relaxed)
        == FIMenuKind::ContextualMenuForContainer.0
}

/// Terminal choice per menu-item title, recorded while the menu is built.
///
/// `representedObject` is not always preserved across the Finder→extension
/// round trip, so this is the fallback used in `menuItemTapped:`.
static TERMINALS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

fn remember_terminal(title: &str, terminal: &str) {
    let mut map = TERMINALS.lock().unwrap_or_else(|e| e.into_inner());
    map.push((title.to_string(), terminal.to_string()));
}

fn terminal_for_title(title: &str) -> Option<String> {
    let map = TERMINALS.lock().unwrap_or_else(|e| e.into_inner());
    map.iter().rev().find(|(t, _)| t == title).map(|(_, v)| v.clone())
}

/// Application per "Open With" submenu title, recorded while the menu is
/// built (the clicked item's title is all we get back in `menuItemTapped:`).
static OPEN_WITH: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

fn remember_open_with(title: &str, app: &str) {
    OPEN_WITH
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((title.to_string(), app.to_string()));
}

fn open_with_for_title(title: &str) -> Option<String> {
    let map = OPEN_WITH.lock().unwrap_or_else(|e| e.into_inner());
    map.iter().rev().find(|(t, _)| t == title).map(|(_, v)| v.clone())
}

/// Applications that can open `path`, as `(display name, bundle path)`.
///
/// Uses LaunchServices through `NSWorkspace`; read-only, so it works in the
/// sandbox. The default application comes first.
fn apps_for_path(path: &str) -> Vec<(String, String)> {
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    let ws = NSWorkspace::sharedWorkspace();
    let default_app = ws.URLForApplicationToOpenURL(&url);
    let all = ws.URLsForApplicationsToOpenURL(&url);
    let mut out: Vec<(String, String)> = Vec::new();
    for app_url in all.iter() {
        let Some(p) = app_url.path() else { continue };
        let bundle = p.to_string();
        let name = app_url
            .URLByDeletingPathExtension()
            .and_then(|u| u.lastPathComponent())
            .map(|s| s.to_string())
            .unwrap_or_else(|| bundle.clone());
        let is_default = default_app
            .as_ref()
            .and_then(|d| d.path())
            .is_some_and(|d| d.to_string() == bundle);
        let name = if is_default { format!("{name}（默认）") } else { name };
        out.push((name, bundle));
    }
    out
}

/// The selector installed on every menu item.
static ACTION_SEL: once_cell::sync::Lazy<objc2::runtime::Sel> =
    once_cell::sync::Lazy::new(|| sel!(menuItemTapped:));

/// The directories this extension monitors, as a FinderSync `NSSet<NSURL>`.
///
/// `FIFinderSyncController` exposes these via `directoryURLs`; the Finder only
/// asks our extension for a context menu when the right-clicked item lies
/// inside one of the monitored directories. The config's `monitored` list is
/// used when present; otherwise we monitor the home directory so the menu
/// works out of the box.
fn monitored_urls() -> Retained<NSSet<NSURL>> {
    let cfg = config();
    let mut dirs: Vec<String> = cfg.monitored.clone();
    if dirs.is_empty() {
        dirs.push(real_home().to_string_lossy().into_owned());
    }

    let strings: Vec<Retained<NSString>> =
        dirs.iter().map(|d| NSString::from_str(d)).collect();
    let arr = NSMutableArray::<NSString>::from_retained_slice(&strings);
    let urls: Vec<Retained<NSURL>> = arr
        .iter()
        .map(|s| NSURL::fileURLWithPath(&s))
        .collect();
    let url_arr = NSMutableArray::<NSURL>::from_retained_slice(&urls);
    NSSet::setWithArray(&url_arr)
}

/// The single FinderSync controller.
///
/// Returns `None` when called outside a Finder-provided extension host —
/// `+[FIFinderSyncController defaultController]` returns NULL there. We
/// degrade gracefully rather than panicking: the menu is simply empty.
fn controller() -> Option<Retained<FIFinderSyncController>> {
    let c: Option<Retained<FIFinderSyncController>> =
        unsafe { msg_send![FIFinderSyncController::class(), defaultController] };
    c
}

define_class!(
    #[unsafe(super(FIFinderSync))]
    #[thread_kind = MainThreadOnly]
    #[name = "CtsClickFinderSync"]
    #[ivars = CtsClickFinderSyncIvars]
    struct CtsClickFinderSync;

    impl CtsClickFinderSync {
        #[unsafe(method_id(init))]
        fn __init(this: Allocated<Self>) -> Retained<Self> {
            let this = this.set_ivars(CtsClickFinderSyncIvars::default());
            let this: Retained<Self> = unsafe { msg_send![super(this), init] };

            // Required by FIFinderSync: declare the directories we monitor.
            // `setDirectoryURLs:` lives on FIFinderSyncController, NOT on
            // FIFinderSync. Without declaring monitored directories, the
            // Finder never asks us for a context menu — the documented
            // contract is to set `directoryURLs` when the extension starts,
            // even if the set is empty.
            if let Some(ctrl) = controller() {
                let urls = monitored_urls();
                unsafe { ctrl.setDirectoryURLs(Some(&urls)) };
                let set: objc2::rc::Retained<objc2_foundation::NSSet<NSURL>> =
                    unsafe { ctrl.directoryURLs() };
                let n: usize = unsafe { msg_send![&set, count] };
                diag(&format!("init: setDirectoryURLs: monitored={n} urls"));
            } else {
                diag("init: FIFinderSyncController defaultController returned NULL");
            }

            this
        }

        /// Menu item action dispatch.
        #[unsafe(method(menuItemTapped:))]
        fn __menu_item_tapped(&self, sender: &AnyObject) {
            let tag: isize = unsafe { msg_send![sender, tag] };
            diag(&format!("menuItemTapped: tag={tag}"));
            let Some(action) = Action::from_tag(tag) else {
                diag(&format!("menuItemTapped: unknown tag {tag}"));
                return;
            };

            let target = targeted_path();
            let selected = selected_paths();
            let cfg = config();
            // `selectedItemURLs` contains the clicked folder even for a
            // background click, so it cannot distinguish the two. The menu
            // kind recorded in `build_menu_for_kind` can.
            let background = menu_is_background();

            // The sandbox denies writes to the user's selection unless we
            // open security-scoped access on the URLs Finder gave us. This
            // guard must live until the operation completes.
            let _scope = scope_selection();

            // The template name is the menu item's title (we set it from
            // `tpl.name`, e.g. "笔记.md"). Only treat it as a template if it
            // matches a configured template name — the parent "新建文件" item
            // is not a template.
            let template: Option<String> = match action {
                Action::NewFile => {
                    let title: Option<Retained<NSString>> =
                        unsafe { msg_send![sender, title] };
                    title.and_then(|t| {
                        let s = t.to_string();
                        let is_tpl = cfg
                            .menu
                            .new_file_templates
                            .iter()
                            .any(|tpl| tpl.name == s);
                        if is_tpl { Some(s) } else { None }
                    })
                }
                _ => None,
            };

            // The terminal actions can be configured per menu item: the builder
            // stores the item's `terminal` value in `representedObject`.
            let terminal: Option<String> = match action {
                Action::OpenInTerminal | Action::RevealInTerminal => {
                    let from_obj: Option<String> = unsafe {
                        let obj: Option<Retained<AnyObject>> = msg_send![sender, representedObject];
                        obj.and_then(|o| o.downcast::<NSString>().ok())
                            .map(|s| s.to_string())
                    };
                    let title: Option<Retained<NSString>> = unsafe { msg_send![sender, title] };
                    let title = title.map(|t| t.to_string()).unwrap_or_default();
                    let from_title = terminal_for_title(&title);
                    diag(&format!(
                        "terminal: obj={from_obj:?} title={title:?} by_title={from_title:?}"
                    ));
                    from_obj.or(from_title)
                }
                _ => None,
            };

            // "Open With" is a submenu of applications: the title of the
            // clicked entry identifies the app bundle.
            let open_with: Option<String> = match action {
                Action::OpenWith => {
                    let title: Option<Retained<NSString>> = unsafe { msg_send![sender, title] };
                    title.map(|t| t.to_string()).and_then(|t| open_with_for_title(&t))
                }
                _ => None,
            };

            // Sandboxed extensions cannot touch the pasteboard (pbcopy) or
            // write the user's selection. Delegate these to the non-sandboxed
            // host app over the IPC socket. This covers both write ops and
            // clipboard ops.
            let delegated = matches!(
                action,
                Action::NewFile
                    | Action::NewFolder
                    | Action::CopyPosixPath
                    | Action::CopyFileUrl
                    | Action::CopyRelativePath
                    | Action::CopyFileNames
                    | Action::CopyCdsnippet
                    | Action::CopyParentPath
                    | Action::OpenInTerminal
                    | Action::RevealInTerminal
                    | Action::OpenInEditor
                    | Action::OpenWith
                    | Action::CompressToZip
                    | Action::CompressToTarGz
                    | Action::MoveToTrash
                    | Action::ShowInNewWindow
                    | Action::ShowInfo
                    | Action::OpenGitRepo
                    | Action::Rename
                    | Action::QuickLook
            );

            let request = ctsclick_core::ipc::IpcRequest::Execute(
                ctsclick_core::ipc::ExecuteRequest {
                    action,
                    background,
                    targeted: target.clone(),
                    selected: selected.clone(),
                    template_name: template.clone(),
                    template_content: cfg
                        .menu
                        .new_file_templates
                        .iter()
                        .find(|t| Some(t.name.as_str()) == template.as_deref())
                        .and_then(|t| t.content.clone()),
                    terminal,
                    open_with,
                },
            );
            let sent_terminal = match &request {
                ctsclick_core::ipc::IpcRequest::Execute(r) => r.terminal.clone(),
                _ => None,
            };
            diag(&format!(
                "dispatch: action={action:?} template={template:?} terminal={sent_terminal:?}"
            ));

            let outcome = if delegated {
                match ctsclick_core::ipc::send_request(&request) {
                    Some(reply) if reply.ok => Ok(()),
                    Some(reply) => Err(ctsclick_core::ops::OpError::Command(
                        reply.error.unwrap_or_else(|| "host rejected request".into()),
                    )),
                    // Host not running: fall back to direct (may fail under
                    // the sandbox, but read-only ops still work).
                    None => ctsclick_core::ops::dispatch(
                        action,
                        background,
                        target.as_deref(),
                        &selected,
                    ),
                }
            } else {
                ctsclick_core::ops::dispatch(action, background, target.as_deref(), &selected)
            };

            match outcome {
                Ok(()) => {
                    diag(&format!("dispatch {action:?} OK (via ipc={delegated}) target={:?}", target))
                }
                Err(e) => {
                    diag(&format!("dispatch {action:?} FAILED: {e}"));
                    log::error!("dispatch {action:?} failed: {e}");
                }
            }
        }
    }

    unsafe impl FIFinderSyncProtocol for CtsClickFinderSync {
        /// Build and return the context menu.
        #[unsafe(method_id(menuForMenuKind:))]
        fn __menu_for_menu_kind(&self, kind: FIMenuKind) -> Option<Retained<NSMenu>> {
            // Hand `self` to the builder: FinderSync menu items must have
            // their `target` set to the extension instance, otherwise
            // AppKit's responder-chain validation disables every item.
            build_menu_for_kind(kind, self)
        }

        /// Toolbar button name.
        #[unsafe(method_id(toolbarItemName))]
        fn __toolbar_item_name(&self) -> Retained<NSString> {
            NSString::from_str("CtsClick")
        }

        /// Toolbar button tooltip.
        #[unsafe(method_id(toolbarItemToolTip))]
        fn __toolbar_item_tooltip(&self) -> Retained<NSString> {
            NSString::from_str("CtsClick — right-click tools")
        }

        /// Toolbar button icon.
        #[unsafe(method_id(toolbarItemImage))]
        fn __toolbar_item_image(&self) -> Retained<NSImage> {
            let sym = NSString::from_str("cursorarrow.click.2");
            NSImage::imageWithSystemSymbolName_accessibilityDescription(&sym, None)
                .unwrap_or_else(|| {
                    // Never panic in an ObjC method: fall back to a blank image.
                    NSImage::new()
                })
        }
    }
);

/// Instance variables.
#[derive(Default)]
struct CtsClickFinderSyncIvars;

/// Append a diagnostic line to a log file we can read from the outside.
///
/// Uses `$TMPDIR`, which the sandbox maps into the container (whereas `/tmp`
/// is denied), so the file is reachable from the host.
fn diag(msg: &str) {
    let line = format!("[ctsclick] {msg}\n");
    eprintln!("{line}");
    let dir = std::env::var_os("TMPDIR").unwrap_or_else(|| "/tmp".into());
    let path = std::path::Path::new(&dir).join("ctsclick-extension.log");
    let existing = std::fs::read_to_string(&path).unwrap_or_default();
    let _ = std::fs::write(&path, existing + &line);
}

/// Build the menu for a given `FIMenuKind`, or `None` for menu kinds we
/// don't serve (sidebar, toolbar).
fn build_menu_for_kind(
    kind: FIMenuKind,
    sync: &CtsClickFinderSync,
) -> Option<Retained<NSMenu>> {
    // Only contextual menus (on items or on the folder background) get a
    // custom menu.
    if !matches!(
        kind,
        FIMenuKind::ContextualMenuForItems | FIMenuKind::ContextualMenuForContainer
    ) {
        return Option::None;
    }

    remember_menu_kind(kind);
    let cfg = config();
    let target = targeted_path();
    let selected = selected_paths();
    // Finder includes the clicked folder in `selectedItemURLs` on a
    // background click too; the menu kind is the reliable signal.
    let background = kind == FIMenuKind::ContextualMenuForContainer;

    let menu = build_menu(&cfg.menu, &target, &selected, background, sync);
    diag(&format!(
        "menuForMenuKind: kind={kind:?} target={:?} selected={selected:?} items={}",
        target,
        menu.numberOfItems(),
    ));
    Option::Some(menu)
}

/// Holds the security-scoped handles that authorize the extension to write
/// into the user's selection.
///
/// A sandboxed process may only write to a user-selected resource after
/// calling `-startAccessingSecurityScopedResource` on its `NSURL`. Read
/// access needs no scoping, which is why "copy path" worked while
/// "new folder" failed with `Operation not permitted`. The guard must outlive
/// the file operation, so it is created in `__menu_item_tapped` and dropped
/// at the end of that method.
struct ScopedAccess(Vec<Retained<NSURL>>);

impl Drop for ScopedAccess {
    fn drop(&mut self) {
        for url in &self.0 {
            unsafe { url.stopAccessingSecurityScopedResource() };
        }
    }
}

/// Open security-scoped access on every URL the Finder gave us.
fn scope_selection() -> ScopedAccess {
    let Some(c) = controller() else {
        return ScopedAccess(Vec::new());
    };
    let mut urls = Vec::new();
    let mut ok = Vec::new();
    if let Some(u) = unsafe { c.targetedURL() } {
        let granted = unsafe { u.startAccessingSecurityScopedResource() };
        ok.push(granted);
        urls.push(u);
    }
    if let Some(arr) = unsafe { c.selectedItemURLs() } {
        for u in arr.iter() {
            let granted = unsafe { u.startAccessingSecurityScopedResource() };
            ok.push(granted);
            urls.push(u);
        }
    }
    diag(&format!(
        "scope_selection: {} urls, startAccessingSecurityScopedResource => {:?}",
        ok.len(),
        ok
    ));
    // Also probe whether an absolute-path exception actually permits writes.
    let probe = "/Library/Application Support/CtsClick/.probe";
    let _ = std::fs::write(probe, b"probe");
    diag(&format!(
        "absolute-path probe: {}",
        if std::path::Path::new(probe).exists() {
            "WRITE OK"
        } else {
            "DENIED"
        }
    ));
    ScopedAccess(urls)
}

/// The targeted item / folder.
fn targeted_path() -> Option<String> {
    let c = controller()?;
    let url = unsafe { c.targetedURL() }?;
    let path = url.path()?;
    Some(path.to_string())
}

/// Selected items as POSIX paths.
fn selected_paths() -> Vec<String> {
    let Some(c) = controller() else {
        return Vec::new();
    };
    let sel = unsafe { c.selectedItemURLs() };
    let Some(arr) = sel else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr.iter() {
        if let Some(p) = item.path() {
            out.push(p.to_string());
        }
    }
    out
}

/// Build the AppKit menu for the current selection state.
fn build_menu(
    spec: &MenuSpec,
    target: &Option<String>,
    selected: &[String],
    background: bool,
    sync: &CtsClickFinderSync,
) -> Retained<NSMenu> {
    // Finder may call `menuForMenuKind:` on a background queue. NSMenu is
    // not thread-safe, but AppKit routes the actual drawing/serving to the
    // main thread; constructing it here is the common FinderSync pattern.
    // Use `new_unchecked` so we never panic on a non-main thread — a panic
    // inside an ObjC method aborts the whole extension process.
    let mtm = unsafe { MainThreadMarker::new_unchecked() };
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("CtsClick"));

    TERMINALS.lock().unwrap_or_else(|e| e.into_inner()).clear();
    OPEN_WITH.lock().unwrap_or_else(|e| e.into_inner()).clear();
    let selected_paths: Vec<&Path> = selected.iter().map(Path::new).collect();
    let all_folders = !selected_paths.is_empty() && selected_paths.iter().all(|p| p.is_dir());
    let all_files = !selected_paths.is_empty() && selected_paths.iter().all(|p| p.is_file());

    // On a background click the selection is the folder itself; titles that
    // use `{name}` should describe the folder, which is what `target` is.
    let anchor = if background {
        target.as_deref().map(Path::new).or_else(|| selected.first().map(Path::new))
    } else {
        selected.first().map(Path::new).or_else(|| target.as_deref().map(Path::new))
    };

    for item in spec.visible_items(background, &selected_paths, all_folders, all_files) {
        diag(&format!(
            "  item visible: action={:?} vis={:?} bg={background} folders={all_folders} files={all_files}",
            item.action, item.visibility
        ));
        let title = ctsclick_core::menu::format_title(&item.title, anchor.unwrap_or(Path::new("")));
        let item_ns = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(&title),
                Some(ACTION_SEL.clone()),
                &NSString::from_str(""),
            )
        };
        item_ns.setTag(item.action.tag());
        // Carry the item's terminal choice to dispatch, if it has one.
        if let Some(t) = &item.terminal {
            let s = NSString::from_str(t);
            unsafe { item_ns.setRepresentedObject(Some(&*s as &AnyObject)) };
            remember_terminal(&title, t);
        }
        // The extension instance must be the target, or AppKit disables the
        // item (it can't find anyone to perform the action on).
        unsafe { item_ns.setTarget(Some(sync)) };
        if let Some(icon) = &item.icon {
            if let Some(img) =
                NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(icon), None)
            {
                item_ns.setImage(Some(&img));
            }
        }
        // "Open With" gets a submenu of the applications that can open the
        // first selected file (like Finder's own Open With).
        if item.action == Action::OpenWith {
            if let Some(file) = selected.iter().find(|p| Path::new(p).is_file()) {
                let apps = apps_for_path(file);
                if !apps.is_empty() {
                    let sub =
                        NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(&title));
                    for (name, bundle) in apps {
                        let ai = unsafe {
                            NSMenuItem::initWithTitle_action_keyEquivalent(
                                NSMenuItem::alloc(mtm),
                                &NSString::from_str(&name),
                                Some(ACTION_SEL.clone()),
                                &NSString::from_str(""),
                            )
                        };
                        ai.setTag(Action::OpenWith.tag());
                        unsafe { ai.setTarget(Some(sync)) };
                        remember_open_with(&name, &bundle);
                        let img = NSWorkspace::sharedWorkspace()
                            .iconForFile(&NSString::from_str(&bundle));
                        img.setSize(objc2_foundation::NSSize::new(16.0, 16.0));
                        ai.setImage(Some(&img));
                        sub.addItem(&ai);
                    }
                    item_ns.setSubmenu(Some(&sub));
                }
            }
        }
        menu.addItem(&item_ns);
    }

    // "New file" submenu with templates.
    if !spec.new_file_templates.is_empty() {
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        // The parent is submenu-only: no action, so tapping it does nothing.
        let new_item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str("新建文件"),
                None,
                &NSString::from_str(""),
            )
        };
        let sub = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("新建文件"));
        for tpl in &spec.new_file_templates {
            let ti = unsafe {
                NSMenuItem::initWithTitle_action_keyEquivalent(
                    NSMenuItem::alloc(mtm),
                    &NSString::from_str(&tpl.name),
                    Some(ACTION_SEL.clone()),
                    &NSString::from_str(""),
                )
            };
            ti.setTag(Action::NewFile.tag());
            // The template name travels in `representedObject`; the matching
            // template's content is looked up from the config on dispatch.
            let name_ns = NSString::from_str(&tpl.name);
            unsafe { ti.setRepresentedObject(Some(&*name_ns as &AnyObject)) };
            unsafe { ti.setTarget(Some(sync)) };
            if let Some(icon) = &tpl.icon {
                if let Some(img) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                    &NSString::from_str(icon),
                    None,
                ) {
                    ti.setImage(Some(&img));
                }
            }
            sub.addItem(&ti);
        }
        new_item.setSubmenu(Some(&sub));
        menu.addItem(&new_item);
    }

    menu
}

/// Register the Objective‑C class at dylib load time.
///
/// `define_class!` registers the class lazily, the first time
/// `ClassType::class()` is called. The Finder, however, looks up the
/// principal class by name right after loading the extension, so we must
/// force registration as a load-time constructor. On macOS the dynamic
/// loader runs every function pointer in the `__DATA,__mod_init_func`
/// section, so putting it there is enough.
/// Register the Objective‑C class so the Finder can instantiate it as the
/// extension's principal class.
///
/// `define_class!` registers the class lazily, the first time
/// `ClassType::class()` is called. The Finder looks up the principal class
/// by name right after launching the extension process, so we must register
/// it before handing control to `NSExtensionMain()`. This is called
/// explicitly from `main()` (and, for safety, again at load time via the
/// `__DATA,__mod_init_func` constructor below).
pub fn register_class() {
    let _ = <CtsClickFinderSync as ClassType>::class();
}

#[used]
#[cfg_attr(target_os = "macos", link_section = "__DATA,__mod_init_func")]
static REGISTER_CLASS_ON_LOAD: fn() = register_class;

/// Ensure the class is referenced so the linker keeps it.
#[doc(hidden)]
pub fn ensure_class_loaded() {
    register_class();
}
