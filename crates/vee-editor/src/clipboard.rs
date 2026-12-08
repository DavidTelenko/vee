use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::Mutex;

/// Clipboard integration mode (mirrors Neovim `'clipboard'` option).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardMode {
    /// Only `"+` / `"*` registers access the OS clipboard.
    None,
    /// Unnamed register (`y`, `d`, `c`, `p`, `P`) syncs with the OS clipboard (`unnamedplus`).
    UnnamedPlus,
    /// Unnamed register syncs with the primary/OS clipboard (`unnamed`).
    Unnamed,
}

impl ClipboardMode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "unnamedplus" | "system" | "plus" | "true" | "yes" | "on" => Self::UnnamedPlus,
            "unnamed" => Self::Unnamed,
            _ => Self::None,
        }
    }

    pub fn uses_system_by_default(self) -> bool {
        matches!(self, Self::UnnamedPlus | Self::Unnamed)
    }
}

/// Abstract clipboard backend so production uses the OS clipboard and tests remain isolated.
pub trait ClipboardBackend: Send + Sync {
    fn get(&self) -> Option<String>;
    fn set(&self, text: &str) -> bool;
}

/// In-memory clipboard backend for deterministic unit/E2E tests.
#[derive(Debug, Default)]
pub struct MemoryClipboard {
    content: Mutex<Option<String>>,
}

impl MemoryClipboard {
    pub fn new(initial: Option<&str>) -> Self {
        Self {
            content: Mutex::new(initial.map(String::from)),
        }
    }
}

impl ClipboardBackend for MemoryClipboard {
    fn get(&self) -> Option<String> {
        self.content.lock().ok().and_then(|g| g.clone())
    }

    fn set(&self, text: &str) -> bool {
        if let Ok(mut g) = self.content.lock() {
            *g = Some(text.to_string());
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OsTool {
    Wayland,
    Xclip,
    Xsel,
    Pbcopy,
    Wsl,
    None,
}

/// Native OS clipboard backend auto-detecting Wayland (`wl-copy`/`wl-paste`),
/// X11 (`xclip`/`xsel`), macOS (`pbcopy`/`pbpaste`), or WSL/Windows.
pub struct SystemClipboard {
    tool: OsTool,
}

impl SystemClipboard {
    pub fn detect() -> Self {
        let tool = detect_os_tool();
        Self { tool }
    }
}

fn command_exists(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(name).is_file())
}

fn detect_os_tool() -> OsTool {
    if cfg!(target_os = "macos") {
        if command_exists("pbcopy") && command_exists("pbpaste") {
            return OsTool::Pbcopy;
        }
    }
    if std::env::var_os("WAYLAND_DISPLAY").is_some()
        && command_exists("wl-copy")
        && command_exists("wl-paste")
    {
        return OsTool::Wayland;
    }
    if std::env::var_os("DISPLAY").is_some() {
        if command_exists("xclip") {
            return OsTool::Xclip;
        }
        if command_exists("xsel") {
            return OsTool::Xsel;
        }
    }
    // Fallback if Wayland/X11 env vars aren't set but tools exist
    if command_exists("wl-copy") && command_exists("wl-paste") {
        return OsTool::Wayland;
    }
    if command_exists("xclip") {
        return OsTool::Xclip;
    }
    if command_exists("xsel") {
        return OsTool::Xsel;
    }
    if command_exists("clip.exe") && command_exists("powershell.exe") {
        return OsTool::Wsl;
    }
    OsTool::None
}

fn run_write(cmd: &str, args: &[&str], text: &str) -> bool {
    let Ok(mut child) = Command::new(cmd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        if stdin.write_all(text.as_bytes()).is_err() {
            return false;
        }
    }
    child.wait().is_ok_and(|s| s.success())
}

fn run_read(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout).ok()
}

impl ClipboardBackend for SystemClipboard {
    fn get(&self) -> Option<String> {
        match self.tool {
            OsTool::Wayland => run_read("wl-paste", &["--no-newline"]),
            OsTool::Xclip => run_read("xclip", &["-selection", "clipboard", "-o"]),
            OsTool::Xsel => run_read("xsel", &["--clipboard", "--output"]),
            OsTool::Pbcopy => run_read("pbpaste", &[]),
            OsTool::Wsl => run_read("powershell.exe", &["-NoProfile", "-Command", "Get-Clipboard"])
                .map(|s| s.replace("\r\n", "\n")),
            OsTool::None => None,
        }
    }

    fn set(&self, text: &str) -> bool {
        match self.tool {
            OsTool::Wayland => run_write("wl-copy", &["--type", "text/plain;charset=utf-8"], text),
            OsTool::Xclip => run_write("xclip", &["-selection", "clipboard"], text),
            OsTool::Xsel => run_write("xsel", &["--clipboard", "--input"], text),
            OsTool::Pbcopy => run_write("pbcopy", &[], text),
            OsTool::Wsl => run_write("clip.exe", &[], text),
            OsTool::None => false,
        }
    }
}
