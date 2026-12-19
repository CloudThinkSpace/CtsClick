# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Commands

```bash
cargo test --workspace                         # all tests
cargo test -p ctsclick-core terminal           # single test / module by name
cargo build --workspace                        # debug build of all crates
./scripts/build.sh                             # release build + bundle + sign → build/CtsClick.app
./scripts/install.sh                           # copy to /Applications, pluginkit register, restart Finder
./scripts/verify-extension.sh                  # dlopen the .appex and check the menu builds, without enabling it
SIGN_IDENTITY="Developer ID Application: …" ./scripts/build.sh   # signed build
```

After changing anything under `crates/finder-extension` or `crates/app`, run `build.sh` **and** `install.sh` — Finder runs the copy in `/Applications`, not `build/`. Then restart the app (`pkill -f /Applications/CtsClick.app/Contents/MacOS`; `open /Applications/CtsClick.app`).

Diagnostics: the extension appends to `~/Library/Containers/dev.ctsclick.finder-extension/Data/tmp/ctsclick-extension.log` (that is its `$TMPDIR`; `/tmp` is denied by the sandbox). The host app prints to its own stdout/stderr.

## Architecture

Four crates: `core` (no AppKit, unit-testable), `finder-extension` (the `.appex`), `app` (menu-bar host app), `cli`.

**`core`** owns the menu model and all behaviour: `menu.rs` (`Action` enum — its discriminant is the `NSMenuItem` tag; `Visibility` rules), `config.rs` (JSON at `~/Library/Application Support/CtsClick/config.json`, embedded default in `default-config.json`), `ops.rs` (`dispatch(action, background, targeted, selected)`), `terminal.rs` (terminal presets / custom commands for `OpenInTerminal`), `ipc.rs` (socket protocol).

**`finder-extension`** is an `FIFinderSync` subclass built with `objc2::define_class!` and must be a **Mach-O executable** whose `main()` calls `NSExtensionMain()` (a dylib is rejected). `define_class!` registers classes lazily, so `register_class()` is called in `main()` and from a `__DATA,__mod_init_func` constructor — the extension host looks the class up by name immediately after launch. `menuForMenuKind:` re-reads the config on every right-click (hot reload, no Finder restart). Menu items must have `target` set to the extension instance or AppKit greys them out. Template names for the "new file" submenu travel in `representedObject` (as the item title, matched against config).

**Background vs. item click**: Finder reports the clicked folder in `selectedItemURLs` even for a background click, so `selected.is_empty()` cannot distinguish them. `background` comes from `FIMenuKind::ContextualMenuForContainer` — recorded in a static while building the menu, because `menuItemTapped:` has no kind argument.

**`app`** is an `LSUIElement`/Accessory app (status item only; closing the window must not quit). Its window edits the config in place; changes are saved to disk immediately and the extension picks them up via IPC. Layout is absolute frames, not Auto Layout (NSStackView without constraints overlapped).

### Sandbox constraint and the IPC delegation — the central design constraint

The `.appex` must be sandboxed (`com.apple.security.app-sandbox`; pkd rejects otherwise). With the current **ad-hoc signature** (no TeamIdentifier), the `user-selected` and `temporary-exception` entitlements are **ignored**: the extension cannot write to the user's selection, cannot use `pbcopy`, and cannot even read the real `config.json` ("Operation not permitted"). Security-scoped access also returns `false`.

Therefore every mutating/clipboard action, and config reads, are delegated over a Unix socket to the non-sandboxed host app: `<real_home>/Library/Containers/dev.ctsclick.finder-extension/Data/tmp/ctsclick-ipc.sock` (the container tmp is writable by both). Messages are 4-byte big-endian length + JSON (`IpcRequest::Execute` / `GetConfig`). Real home is resolved via `getpwuid`, not `$HOME`, because the sandbox redirects `$HOME`. If the host is not running, the extension falls back to in-process dispatch, which fails for writes. Anything new that writes files or touches the pasteboard must go through `IpcRequest::Execute` and be handled in `ipc::execute`.

### Bundle layout (`scripts/build.sh`)

`CtsClick.app/Contents/MacOS/CtsClick` (host), `Contents/PlugIns/CtsClickFinder.appex` (signed first, with `bundle/finder-extension.entitlements`), `Contents/Resources/bin/ctsclick-cli` (renamed deliberately: APFS is case-insensitive and would collide with `CtsClick`). Plists live in `bundle/` and are copied verbatim — editing the plist requires a rebuild.

### Extending an action

Add a variant to `Action` (keep it in `Action::ALL`, `label()`, `default_visibility()`, `from_tag()`), implement it in `ops::dispatch`, add it to the `delegated` match in `finder-extension/src/lib.rs`, and if it writes or copies, handle it in `ipc::execute`. `MenuSpec` derives serde; new `MenuItem` fields need `#[serde(default)]` to stay compatible with existing config files.

## Conventions

- Never panic inside Objective-C methods (`menuForMenuKind:` may run off the main thread — use `MainThreadMarker::new_unchecked()` there); a panic aborts the whole extension.
- `NSMenuItem::initWithTitle_action_keyEquivalent` and `NSButton::buttonWithTitle_target_action` are `unsafe` in this objc2 version; most other constructors are not. Let the compiler tell you rather than guessing.
- The README's architecture section is partly outdated (it still says the extension is a cdylib and that actions run in-process); prefer this file.
