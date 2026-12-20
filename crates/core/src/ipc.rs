//! IPC between the sandboxed Finder extension and the non-sandboxed host app.
//!
//! The Finder extension runs inside the app sandbox, which denies writes to
//! the user's selection (`Operation not permitted`) — the `user-selected` and
//! `temporary-exception` entitlements are ignored under an ad-hoc signature
//! (no `TeamIdentifier`). The host app is NOT sandboxed and can write
//! anywhere the user can.
//!
//! So write operations (new file/folder, compress, move to trash, …) are
//! delegated over a Unix domain socket to the host app, which executes them
//! and replies with the result. Read-only operations (copy path, …) stay in
//! the extension.
//!
//! This is the same architecture iRightMouse/BetterZip use: the FinderSync
//! extension only *presents* the menu, the host app does the work.

use crate::menu::Action;
use crate::ops;
use crate::editor::EditorSetting;
use crate::terminal::TerminalSetting;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

/// The socket the host app listens on.
pub fn socket_path() -> PathBuf {
    // The extension (sandboxed) and the host (not sandboxed) have DIFFERENT
    // `$TMPDIR` values, so a tmp-relative socket would not connect. Use the
    // extension's container tmp instead, reachable from both: the sandbox
    // redirects the extension's writes there, and the host, running as the
    // same user, can write there too.
    real_home()
        .join("Library/Containers/dev.ctsclick.finder-extension/Data/tmp")
        .join("ctsclick-ipc.sock")
}

/// The real home directory, even inside a sandbox container.
///
/// `getpwuid(getuid())->pw_dir` is not redirected by the app sandbox,
/// unlike `$HOME`. The host app does not need this (its `$HOME` is real),
/// but calling it from both sides keeps the socket path identical.
fn real_home() -> PathBuf {
    #[cfg(unix)]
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
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// A message the extension sends to the host app.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum IpcRequest {
    /// Run a menu action on the user's selection.
    Execute(ExecuteRequest),
    /// Ask the host for the current config.
    ///
    /// The sandboxed extension cannot read the real
    /// `~/Library/Application Support/CtsClick/config.json`
    /// (`Operation not permitted`), so the host reads it and sends it back.
    GetConfig,
}

/// The payload of [`IpcRequest::Execute`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExecuteRequest {
    pub action: Action,
    pub background: bool,
    pub targeted: Option<String>,
    pub selected: Vec<String>,
    /// Template name + content for `NewFile`.
    pub template_name: Option<String>,
    pub template_content: Option<String>,
    /// For `OpenInTerminal`: the clicked item's `terminal` setting, raw as in
    /// the config (preset key or `cmd:…`). Absent ⇒ system Terminal.
    #[serde(default)]
    pub terminal: Option<String>,
    /// For `OpenWith`: the application (bundle path) picked from the
    /// submenu. Absent ⇒ the default application.
    #[serde(default)]
    pub open_with: Option<String>,
    /// For `OpenInEditor`: the clicked item's `editor` setting, raw as in the
    /// config (see [`crate::editor::EditorSetting`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor: Option<String>,
}

/// The host app's reply.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcReply {
    pub ok: bool,
    pub error: Option<String>,
    /// Config, when the request was [`IpcRequest::GetConfig`].
    #[serde(default)]
    pub config: Option<crate::config::Config>,
}

impl IpcReply {
    pub fn ok() -> Self {
        Self { ok: true, error: None, config: None }
    }
    pub fn err(msg: String) -> Self {
        Self { ok: false, error: Some(msg), config: None }
    }
    pub fn with_config(cfg: crate::config::Config) -> Self {
        Self { ok: true, error: None, config: Some(cfg) }
    }
}

/// Execute a request on the host side (called by the host app).
pub fn execute(req: &ExecuteRequest) -> IpcReply {
    let dir = ops::operation_dir(req.background, req.targeted.as_deref(), &req.selected);
    let result = match (req.action, req.template_name.as_deref()) {
        (Action::NewFile, Some(name)) => ops::new_file_with_content(
            dir,
            name,
            req.template_content.as_deref(),
        ),
        (Action::NewFile, None) => ops::new_file(dir),
        (Action::NewFolder, _) => ops::new_folder(dir),
        (Action::OpenInTerminal, _) => {
            ops::open_in_terminal_with(dir, &terminal_setting(req))
        }
        (Action::RevealInTerminal, _) => {
            ops::reveal_in_terminal_with(req.targeted.as_deref(), &terminal_setting(req))
        }
        (Action::OpenInEditor, _) => ops::open_in_editor_with(
            &req.selected,
            req.editor.as_deref().map(EditorSetting::from_config).as_ref(),
        ),
        (Action::OpenWith, Some(app)) => ops::open_with_app(&req.selected, app),
        (Action::OpenWith, None) => ops::open_with(&req.selected),
        _ => ops::dispatch(
            req.action,
            req.background,
            req.targeted.as_deref(),
            &req.selected,
        ),
    };
    match result {
        Ok(()) => IpcReply::ok(),
        Err(e) => IpcReply::err(e.to_string()),
    }
}

/// The terminal chosen for this request, or the system default.
fn terminal_setting(req: &ExecuteRequest) -> TerminalSetting {
    req.terminal
        .as_deref()
        .map(TerminalSetting::from_config)
        .unwrap_or_else(|| TerminalSetting::Preset(TerminalSetting::DEFAULT.into()))
}

/// Client side: send a request and wait for the reply. Called by the
/// extension. Returns `None` if the host app is not listening.
pub fn send_request(req: &IpcRequest) -> Option<IpcReply> {
    let path = socket_path();
    let mut stream = UnixStream::connect(&path).ok()?;
    let body = serde_json::to_vec(req).ok()?;
    // Length-prefixed frame: 4-byte big-endian length + JSON.
    let mut frame = Vec::with_capacity(4 + body.len());
    frame.extend_from_slice(&(body.len() as u32).to_be_bytes());
    frame.extend_from_slice(&body);
    stream.write_all(&frame).ok()?;
    stream.flush().ok()?;

    // Read the length-prefixed reply.
    let mut len_buf = [0u8; 4];
    stream.read_exact(&mut len_buf).ok()?;
    let len = u32::from_be_bytes(len_buf) as usize;
    let mut buf = vec![0u8; len];
    stream.read_exact(&mut buf).ok()?;
    serde_json::from_slice(&buf).ok()
}

/// Ask the host app for the current config.
pub fn fetch_config() -> Option<crate::config::Config> {
    let reply = send_request(&IpcRequest::GetConfig)?;
    if reply.ok { reply.config } else { None }
}

/// Server side: accept and handle one connection. Called by the host app in
/// a loop. Returns the reply that was sent.
pub fn handle_connection(stream: &mut UnixStream) -> IpcReply {
    let mut len_buf = [0u8; 4];
    if stream.read_exact(&mut len_buf).is_err() {
        return IpcReply::err("failed to read request length".into());
    }
    let len = u32::from_be_bytes(len_buf) as usize;
    let mut buf = vec![0u8; len];
    if stream.read_exact(&mut buf).is_err() {
        return IpcReply::err("failed to read request body".into());
    }
    let reply = match serde_json::from_slice::<IpcRequest>(&buf) {
        Ok(IpcRequest::Execute(req)) => execute(&req),
        Ok(IpcRequest::GetConfig) => IpcReply::with_config(crate::config::Config::load()),
        Err(e) => IpcReply::err(format!("bad request: {e}")),
    };
    if let Ok(body) = serde_json::to_vec(&reply) {
        let mut frame = Vec::with_capacity(4 + body.len());
        frame.extend_from_slice(&(body.len() as u32).to_be_bytes());
        frame.extend_from_slice(&body);
        let _ = stream.write_all(&frame);
        let _ = stream.flush();
    }
    reply
}

/// Server side: listen for connections forever. Called by the host app.
pub fn serve_forever() {
    let path = socket_path();
    // Remove a stale socket file left by a previous run.
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("CtsClick: could not bind IPC socket {}: {e}", path.display());
            return;
        }
    };
    eprintln!("CtsClick: IPC server listening on {}", path.display());
    for conn in listener.incoming() {
        match conn {
            Ok(mut stream) => {
                let reply = handle_connection(&mut stream);
                if !reply.ok {
                    eprintln!(
                        "CtsClick: IPC request failed: {}",
                        reply.error.unwrap_or_default()
                    );
                }
            }
            Err(e) => eprintln!("CtsClick: IPC accept error: {e}"),
        }
    }
}

