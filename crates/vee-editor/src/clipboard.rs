#[cfg(not(windows))]
use std::io::Write;
#[cfg(not(windows))]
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
    #[cfg(windows)]
    Win32,
    #[cfg(not(windows))]
    Wayland,
    #[cfg(not(windows))]
    Xclip,
    #[cfg(not(windows))]
    Xsel,
    #[cfg(not(windows))]
    Pbcopy,
    #[cfg(not(windows))]
    Wsl,
    #[cfg(not(windows))]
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

#[cfg(not(windows))]
fn command_exists(name: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path_var).any(|dir| dir.join(name).is_file())
}

fn detect_os_tool() -> OsTool {
    #[cfg(windows)]
    {
        OsTool::Win32
    }
    #[cfg(not(windows))]
    {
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
}

#[cfg(not(windows))]
fn run_write(cmd: &str, args: &[&str], text: &str) -> bool {
    let mut child = match Command::new(cmd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!(target: "vee_editor::clipboard", command = %cmd, error = %e, "failed to spawn clipboard writer");
            return false;
        }
    };
    if let Some(mut stdin) = child.stdin.take()
        && let Err(e) = stdin.write_all(text.as_bytes())
    {
        tracing::warn!(target: "vee_editor::clipboard", command = %cmd, error = %e, "failed to write to clipboard stdin");
        return false;
    }
    match child.wait() {
        Ok(s) if s.success() => true,
        Ok(s) => {
            tracing::warn!(target: "vee_editor::clipboard", command = %cmd, code = ?s.code(), "clipboard writer exited non-zero");
            false
        }
        Err(e) => {
            tracing::warn!(target: "vee_editor::clipboard", command = %cmd, error = %e, "failed waiting on clipboard writer");
            false
        }
    }
}

#[cfg(not(windows))]
fn run_read(cmd: &str, args: &[&str]) -> Option<String> {
    let out = match Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    {
        Ok(o) => o,
        Err(e) => {
            tracing::warn!(target: "vee_editor::clipboard", command = %cmd, error = %e, "failed to spawn clipboard reader");
            return None;
        }
    };
    if !out.status.success() {
        tracing::debug!(target: "vee_editor::clipboard", command = %cmd, code = ?out.status.code(), "clipboard reader returned non-zero");
        return None;
    }
    match String::from_utf8(out.stdout) {
        Ok(s) => Some(s),
        Err(e) => {
            tracing::warn!(target: "vee_editor::clipboard", command = %cmd, error = %e, "clipboard output was not valid UTF-8");
            None
        }
    }
}

#[cfg(windows)]
mod win32_clip {
    use std::ffi::c_void;

    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(hWndNewOwner: *mut c_void) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn GetClipboardData(uFormat: u32) -> *mut c_void;
        fn SetClipboardData(uFormat: u32, hMem: *mut c_void) -> *mut c_void;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> *mut c_void;
        fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(hMem: *mut c_void) -> i32;
        fn GlobalFree(hMem: *mut c_void) -> *mut c_void;
    }

    struct ClipboardGuard;

    impl ClipboardGuard {
        fn open() -> Option<Self> {
            for attempt in 0..5 {
                if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                    return Some(Self);
                }
                if attempt < 4 {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            }
            None
        }
    }

    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }

    pub fn get() -> Option<String> {
        let _guard = ClipboardGuard::open()?;
        unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT);
            if handle.is_null() {
                return None;
            }
            let ptr = GlobalLock(handle) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = String::from_utf16_lossy(slice);
            GlobalUnlock(handle);
            Some(text.replace("\r\n", "\n"))
        }
    }

    pub fn set(text: &str) -> bool {
        let Some(_guard) = ClipboardGuard::open() else {
            return false;
        };
        // Convert bare `\n` to `\r\n` for Win32 clipboard interoperability while avoiding `\r\r\n`.
        let mut crlf = String::with_capacity(text.len());
        let mut prev_cr = false;
        for ch in text.chars() {
            if ch == '\n' && !prev_cr {
                crlf.push('\r');
            }
            crlf.push(ch);
            prev_cr = ch == '\r';
        }
        let wide: Vec<u16> = crlf.encode_utf16().chain(std::iter::once(0)).collect();
        let byte_len = wide.len() * std::mem::size_of::<u16>();

        unsafe {
            if EmptyClipboard() == 0 {
                return false;
            }
            let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
            if hmem.is_null() {
                return false;
            }
            let dst = GlobalLock(hmem) as *mut u16;
            if dst.is_null() {
                GlobalFree(hmem);
                return false;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            GlobalUnlock(hmem);
            if SetClipboardData(CF_UNICODETEXT, hmem).is_null() {
                GlobalFree(hmem);
                return false;
            }
            // Ownership of `hmem` is now held by the system clipboard.
            true
        }
    }
}

impl ClipboardBackend for SystemClipboard {
    fn get(&self) -> Option<String> {
        match self.tool {
            #[cfg(windows)]
            OsTool::Win32 => win32_clip::get(),
            #[cfg(not(windows))]
            OsTool::Wayland => run_read("wl-paste", &["--no-newline"]),
            #[cfg(not(windows))]
            OsTool::Xclip => run_read("xclip", &["-selection", "clipboard", "-o"]),
            #[cfg(not(windows))]
            OsTool::Xsel => run_read("xsel", &["--clipboard", "--output"]),
            #[cfg(not(windows))]
            OsTool::Pbcopy => run_read("pbpaste", &[]),
            #[cfg(not(windows))]
            OsTool::Wsl => run_read(
                "powershell.exe",
                &["-NoProfile", "-Command", "Get-Clipboard"],
            )
            .map(|s| s.replace("\r\n", "\n")),
            #[cfg(not(windows))]
            OsTool::None => None,
        }
    }

    fn set(&self, text: &str) -> bool {
        match self.tool {
            #[cfg(windows)]
            OsTool::Win32 => win32_clip::set(text),
            #[cfg(not(windows))]
            OsTool::Wayland => run_write("wl-copy", &["--type", "text/plain;charset=utf-8"], text),
            #[cfg(not(windows))]
            OsTool::Xclip => run_write("xclip", &["-selection", "clipboard"], text),
            #[cfg(not(windows))]
            OsTool::Xsel => run_write("xsel", &["--clipboard", "--input"], text),
            #[cfg(not(windows))]
            OsTool::Pbcopy => run_write("pbcopy", &[], text),
            #[cfg(not(windows))]
            OsTool::Wsl => run_write("clip.exe", &[], text),
            #[cfg(not(windows))]
            OsTool::None => {
                tracing::warn!(target: "vee_editor::clipboard", "no system clipboard tool available (wl-copy/xclip/xsel/pbcopy)");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_clipboard_detects_platform_backend() {
        let clip = SystemClipboard::detect();
        #[cfg(windows)]
        assert_eq!(clip.tool, OsTool::Win32);
        #[cfg(not(windows))]
        let _ = clip.tool;
    }
}
