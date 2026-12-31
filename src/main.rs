use std::io::{IsTerminal, Read, Write, stdout};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use crossterm::{
    cursor,
    event::{self, Event},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use vee_core::logging::{DEFAULT_MAX_LOG_BYTES, LogLevel, init_file_logger, install_panic_hook};
use vee_editor::config::keyboard::KeyInput;
#[cfg(unix)]
use vee_editor::config::keyboard::{TerminalEvent, parse_next_terminal_event};
use vee_editor::config::{EditorConfig, LanguagesConfig, try_load_config};
use vee_editor::editor::{Editor, resolve_restart_exe};
use vee_image::{
    ImageManager, TerminalCapabilities, TmuxInfo, detect_from_env, detect_tmux_capabilities,
    query_terminal_cell_size_with_tmux, query_tmux_info,
};
#[cfg(unix)]
use vee_image::{
    ProbeOutcome, kitty_graphics_query_bytes, parse_kitty_graphics_probe, resolve_capabilities,
};
use vee_ui::Surface;

/// RAII wrapper around [`ImageManager`] that deletes ONLY this process's transmitted
/// Kitty image IDs (`a=d,d=I,i=<id>`) on drop (including early returns or panics),
/// never emitting global `d=a` that would disturb other tmux panes or apps.
struct ImageSession(ImageManager);

impl ImageSession {
    fn on_resize(&mut self, in_tmux: bool, tmux_info: &mut Option<TmuxInfo>) {
        if in_tmux {
            *tmux_info = query_tmux_info();
            if let Some(info) = tmux_info.as_ref() {
                self.0
                    .set_pane_offset((info.pane_offset_x, info.pane_offset_y));
            }
        }
        self.0
            .set_cell_size(query_terminal_cell_size_with_tmux(tmux_info.as_ref()));
    }

    fn on_focus_gained(&mut self, in_tmux: bool, tmux_info: &mut Option<TmuxInfo>) -> bool {
        let mut dirty = false;
        if self.0.is_hidden() {
            self.0.set_hidden(false);
            dirty = true;
        }
        if in_tmux {
            *tmux_info = query_tmux_info();
            if let Some(info) = tmux_info.as_ref() {
                self.0
                    .set_pane_offset((info.pane_offset_x, info.pane_offset_y));
            }
            if !self.0.uses_unicode_placeholders() {
                dirty = true;
            }
        }
        dirty
    }

    fn on_focus_lost(&mut self, out: &mut std::io::Stdout) {
        if !self.0.uses_unicode_placeholders() && self.0.supports_images() {
            self.0.set_hidden(true);
            let mut hide_buf = Vec::new();
            if self
                .0
                .sync_frame(&mut hide_buf, &[], false)
                .unwrap_or(false)
                && !hide_buf.is_empty()
            {
                let _ = out.write_all(&hide_buf);
                let _ = out.flush();
            }
        }
    }
}

impl Drop for ImageSession {
    fn drop(&mut self) {
        let mut out = stdout();
        if self.0.clear_all(&mut out).unwrap_or(false) {
            let _ = out.flush();
        }
    }
}

struct TerminalGuard {
    kitty_keyboard: bool,
    image_caps: TerminalCapabilities,
    tmux_info: Option<TmuxInfo>,
}

impl TerminalGuard {
    fn enter() -> Result<Self> {
        terminal::enable_raw_mode()?;
        let mut out = stdout();
        execute!(
            out,
            EnterAlternateScreen,
            event::EnableFocusChange,
            event::EnableBracketedPaste,
            cursor::Hide
        )?;
        let (kitty_keyboard, image_caps, tmux_info) = probe_terminal_capabilities(&mut out);
        if kitty_keyboard {
            // Enable Kitty Keyboard Protocol:
            // 1 (DISAMBIGUATE_ESCAPE_CODES) | 4 (REPORT_ALTERNATE_KEYS) | 8 (REPORT_ALL_KEYS_AS_ESCAPE_CODES) = 13
            // so the terminal reports physical US-QWERTY base_layout_key for any language layout.
            let _ = out.write_all(b"\x1b[>13u");
            let _ = out.flush();
        }
        Ok(Self {
            kitty_keyboard,
            image_caps,
            tmux_info,
        })
    }
}

#[cfg(unix)]
fn contains_kitty_keyboard_reply(resp: &[u8]) -> bool {
    let mut i = 0;
    while i + 3 < resp.len() {
        if resp[i] == 0x1b && resp[i + 1] == b'[' && resp[i + 2] == b'?' {
            let mut j = i + 3;
            while j < resp.len() && resp[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 3 && j < resp.len() && resp[j] == b'u' {
                return true;
            }
        }
        i += 1;
    }
    false
}

#[cfg(unix)]
fn contains_da1_reply(resp: &[u8]) -> bool {
    let mut i = 0;
    while i + 3 < resp.len() {
        if resp[i] == 0x1b && resp[i + 1] == b'[' && resp[i + 2] == b'?' {
            let mut j = i + 3;
            while j < resp.len() && (resp[j].is_ascii_digit() || resp[j] == b';') {
                j += 1;
            }
            if j < resp.len() && resp[j] == b'c' {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Fast non-blocking batched probe for Kitty Keyboard Protocol (`CSI ? u`) and
/// Kitty Graphics Protocol (`_Gi=31,...,a=q` + DA1 `CSI c` terminator).
/// Inside `tmux`, queries `tmux` directly instead of APC probing because `tmux`
/// drops inbound APC replies and answers DA1 itself.
fn probe_terminal_capabilities(
    out: &mut std::io::Stdout,
) -> (bool, TerminalCapabilities, Option<TmuxInfo>) {
    let env_caps = detect_from_env(|k| std::env::var(k).ok());
    let tmux_info = if env_caps.in_tmux {
        query_tmux_info()
    } else {
        None
    };

    #[cfg(unix)]
    {
        let should_probe_graphics = !env_caps.in_tmux
            && !matches!(
                env_caps.terminal_name.as_deref(),
                Some("override" | "disabled" | "zellij" | "dumb")
            );
        let mut query = Vec::with_capacity(96);
        query.extend_from_slice(b"\x1b[?u");
        if should_probe_graphics {
            query.extend_from_slice(&kitty_graphics_query_bytes(false));
            query.extend_from_slice(b"\x1b[c");
        }
        if out.write_all(&query).is_err() || out.flush().is_err() {
            let caps = match &tmux_info {
                Some(info) => detect_tmux_capabilities(env_caps, info),
                None => resolve_capabilities(env_caps, ProbeOutcome::Inconclusive),
            };
            return (false, caps, tmux_info);
        }

        let mut resp = Vec::with_capacity(128);
        let deadline = std::time::Instant::now() + Duration::from_millis(25);
        loop {
            let remaining = deadline
                .saturating_duration_since(std::time::Instant::now())
                .as_millis() as i32;
            if remaining <= 0 {
                break;
            }
            match poll_stdin_bytes(&mut resp, remaining) {
                Ok(true) => {
                    if should_probe_graphics {
                        if contains_da1_reply(&resp) {
                            break;
                        }
                    } else if contains_kitty_keyboard_reply(&resp) {
                        break;
                    }
                }
                _ => break,
            }
        }

        let kitty_keyboard = contains_kitty_keyboard_reply(&resp);
        let image_caps = if let Some(ref info) = tmux_info {
            detect_tmux_capabilities(env_caps, info)
        } else {
            let probe = if should_probe_graphics {
                parse_kitty_graphics_probe(&resp)
            } else {
                ProbeOutcome::Inconclusive
            };
            resolve_capabilities(env_caps, probe)
        };
        (kitty_keyboard, image_caps, tmux_info)
    }
    #[cfg(not(unix))]
    {
        // On Windows, crossterm reads native Win32 console KEY_EVENT_RECORDs via
        // ReadConsoleInputW, so we must not push raw Kitty CSI >13u mode onto stdout.
        let _ = out;
        let image_caps = match &tmux_info {
            Some(info) => detect_tmux_capabilities(env_caps, info),
            None => env_caps,
        };
        (false, image_caps, tmux_info)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut out = stdout();
        if self.kitty_keyboard {
            let _ = out.write_all(b"\x1b[<u");
        }
        let _ = execute!(
            out,
            event::DisableBracketedPaste,
            event::DisableFocusChange,
            cursor::SetCursorStyle::DefaultUserShape,
            cursor::Show,
            LeaveAlternateScreen
        );
        let _ = out.flush();
        let _ = terminal::disable_raw_mode();
    }
}

#[cfg(unix)]
fn poll_stdin_bytes(buf: &mut Vec<u8>, timeout_ms: i32) -> Result<bool> {
    let mut pfd = libc::pollfd {
        fd: libc::STDIN_FILENO,
        events: libc::POLLIN,
        revents: 0,
    };
    let rc = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
    if rc > 0 && (pfd.revents & libc::POLLIN) != 0 {
        let mut read_any = false;
        let mut tmp = [0u8; 4096];
        loop {
            let n = unsafe { libc::read(libc::STDIN_FILENO, tmp.as_mut_ptr().cast(), tmp.len()) };
            if n > 0 {
                buf.extend_from_slice(&tmp[..n as usize]);
                read_any = true;
            } else {
                break;
            }
            // Drain any immediately queued bytes (e.g. large bracketed paste) without blocking.
            if buf.len() >= 256 * 1024 {
                break;
            }
            let more = unsafe { libc::poll(&mut pfd, 1, 0) };
            if more <= 0 || (pfd.revents & libc::POLLIN) == 0 {
                break;
            }
        }
        return Ok(read_any);
    }
    Ok(false)
}

/// Returns the number of unread Win32 console input records currently queued in `STD_INPUT_HANDLE`.
/// Used on Windows so draining queued crossterm events does not stop early on ignored modifier-only
/// records (e.g. `VK_SHIFT`) when real keystrokes are already queued behind them.
#[cfg(windows)]
fn pending_win32_console_events() -> u32 {
    const STD_INPUT_HANDLE: u32 = (-10i32) as u32;
    unsafe extern "system" {
        fn GetStdHandle(n_std_handle: u32) -> isize;
        fn GetNumberOfConsoleInputEvents(
            h_console_input: isize,
            lpc_number_of_events: *mut u32,
        ) -> i32;
    }
    unsafe {
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        if handle == 0 || handle == -1 {
            return 0;
        }
        let mut count: u32 = 0;
        if GetNumberOfConsoleInputEvents(handle, &mut count) != 0 {
            count
        } else {
            0
        }
    }
}

/// Non-blocking check for another already-queued crossterm event so bursts of input
/// (key repeat, fast typing, ConPTY paste, or press+release pairs) are drained before rendering.
fn poll_next_queued_crossterm_event() -> Result<bool> {
    #[cfg(windows)]
    {
        for _ in 0..32 {
            if event::poll(Duration::ZERO)? {
                return Ok(true);
            }
            if pending_win32_console_events() == 0 {
                return Ok(false);
            }
        }
        Ok(false)
    }
    #[cfg(not(windows))]
    {
        Ok(event::poll(Duration::ZERO)?)
    }
}

/// Maximum number of queued terminal events processed in a single batch before flushing a frame.
const MAX_EVENT_BATCH: usize = 128;

/// Returns `true` if a crossterm event should be processed (filtering out Windows ConPTY key
/// releases and unhandled mouse noise so they never trigger redundant editor renders).
fn is_actionable_crossterm_event(ev: &Event) -> bool {
    match ev {
        Event::Key(key) => key.kind != event::KeyEventKind::Release,
        Event::Paste(_) | Event::Resize(_, _) | Event::FocusGained | Event::FocusLost => true,
        _ => false,
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct CliArgs {
    paths: Vec<PathBuf>,
    read_stdin: bool,
    require_save_stdin: bool,
    log_level: Option<LogLevel>,
}

fn parse_cli_args(args: &[String]) -> CliArgs {
    let mut parsed = CliArgs::default();
    let mut literal_only = false;
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if literal_only {
            parsed.paths.push(vee_core::path::normalize_path(arg));
            i += 1;
            continue;
        }
        match arg.as_str() {
            "--" => {
                literal_only = true;
            }
            "-" => {
                parsed.read_stdin = true;
            }
            "--require-save" | "--confirm-stdin" => {
                parsed.require_save_stdin = true;
            }
            "--log-level" => {
                if let Some(val) = args.get(i + 1) {
                    parsed.log_level = LogLevel::parse(val);
                    i += 1;
                }
            }
            other if other.starts_with("--log-level=") => {
                let val = &other["--log-level=".len()..];
                parsed.log_level = LogLevel::parse(val);
            }
            _ => {
                parsed.paths.push(vee_core::path::normalize_path(arg));
            }
        }
        i += 1;
    }
    parsed
}

fn read_piped_stdin(explicit_dash: bool) -> Result<Option<String>> {
    let stdin_is_tty = std::io::stdin().is_terminal();
    if !explicit_dash && stdin_is_tty {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    std::io::stdin().read_to_end(&mut bytes)?;
    #[cfg(unix)]
    {
        // Reattach STDIN_FILENO to /dev/tty so interactive terminal input works after reading a pipe.
        let tty_fd = unsafe { libc::open(c"/dev/tty".as_ptr(), libc::O_RDWR) };
        if tty_fd >= 0 {
            unsafe {
                libc::dup2(tty_fd, libc::STDIN_FILENO);
                if tty_fd != libc::STDIN_FILENO {
                    libc::close(tty_fd);
                }
            }
        }
    }
    Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
}

fn parse_cli_log_level(args: &[String]) -> Option<LogLevel> {
    parse_cli_args(args).log_level
}

fn init_subprocess_logging(args: &[String]) {
    let (path, cfg_level, max_bytes) = match try_load_config() {
        Ok((cfg, _)) => (
            cfg.log.resolved_log_path(),
            cfg.log.parse_level().0,
            cfg.log.max_size_bytes,
        ),
        Err(_) => (None, LogLevel::Info, DEFAULT_MAX_LOG_BYTES),
    };
    let level = parse_cli_log_level(args).unwrap_or(cfg_level);
    init_file_logger(path, level, max_bytes);
    install_panic_hook();
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--editor-shim") {
        init_subprocess_logging(&args[1..]);
        let code = vee_editor::features::git::runner::run_editor_shim_cli(&args[1..]);
        std::process::exit(code);
    }
    if args.first().map(String::as_str) == Some("--spell-lsp") {
        init_subprocess_logging(&args[1..]);
        let code = vee_spell::run_cli(&args[1..]);
        std::process::exit(code);
    }
    let cli = parse_cli_args(&args);
    let piped_stdin = read_piped_stdin(cli.read_stdin)?;

    let cwd = vee_core::path::canonicalize_path(vee_core::path::current_dir()?);
    let workspace_root = if cli.paths.len() == 1 {
        let candidate = if cli.paths[0].is_absolute() {
            cli.paths[0].clone()
        } else {
            vee_core::path::join_path(&cwd, &cli.paths[0])
        };
        if candidate.is_dir() {
            vee_core::path::canonicalize_path(&candidate)
        } else {
            cwd.clone()
        }
    } else {
        cwd.clone()
    };
    let (cfg, langs, config_err) = match try_load_config() {
        Ok((c, l)) => (c, l, None),
        Err(e) => (
            EditorConfig::default(),
            LanguagesConfig::default(),
            Some(format!("Config error: {e}")),
        ),
    };

    let (cfg_log_level, log_level_valid) = cfg.log.parse_level();
    let parsed_log_level = cli.log_level.unwrap_or(cfg_log_level);
    let log_path = init_file_logger(
        cfg.log.resolved_log_path(),
        parsed_log_level,
        cfg.log.max_size_bytes,
    );
    install_panic_hook();
    if !log_level_valid {
        tracing::warn!(
            target: "vee::config",
            configured = %cfg.log.level,
            "invalid [log].level value; falling back to 'info'"
        );
    }
    if let Some(ref err_msg) = config_err {
        tracing::error!(target: "vee::config", "{err_msg}");
    }
    tracing::info!(
        target: "vee",
        version = env!("CARGO_PKG_VERSION"),
        cwd = %cwd.display(),
        level = %vee_core::logging::current_log_level().as_str(),
        log_path = ?log_path,
        "starting vee"
    );

    let restart_plan: Option<(PathBuf, Vec<String>)> = {
        let guard = TerminalGuard::enter()?;
        #[cfg(unix)]
        let kitty_keyboard = guard.kitty_keyboard;
        #[cfg(unix)]
        let mut stdin_buf: Vec<u8> = Vec::with_capacity(256);
        #[cfg(not(unix))]
        let _guard = &guard;
        let mut editor = Editor::new(workspace_root.clone(), cfg, langs, true);
        editor.set_image_capabilities(guard.image_caps.clone());
        let mut image_session = ImageSession(ImageManager::new(
            guard.image_caps.clone(),
            query_terminal_cell_size_with_tmux(guard.tmux_info.as_ref()),
        ));
        if let Some(ref info) = guard.tmux_info {
            image_session
                .0
                .set_pane_offset((info.pane_offset_x, info.pane_offset_y));
        }
        let mut tmux_info = guard.tmux_info.clone();
        let sync_graphics = !guard.image_caps.in_tmux;
        let mut images_dirty = false;
        tracing::info!(
            target: "vee",
            kitty_keyboard = guard.kitty_keyboard,
            image_protocol = ?guard.image_caps.protocol,
            unicode_placeholders = guard.image_caps.unicode_placeholders,
            in_tmux = guard.image_caps.in_tmux,
            terminal = ?guard.image_caps.terminal_name,
            "detected terminal capabilities"
        );
        editor.ensure_configured_treesitter_languages();
        editor.ensure_configured_spell_dictionaries();
        if let Some(err_msg) = config_err {
            editor.status_message = err_msg;
        }

        if !cli.paths.is_empty() {
            let mut first_opened = None;
            for raw_target in &cli.paths {
                let target = if raw_target.is_absolute() {
                    raw_target.clone()
                } else {
                    cwd.join(raw_target)
                };
                match editor.open_path(&target).await {
                    Ok(bid) => {
                        if first_opened.is_none() {
                            first_opened = Some(bid);
                        }
                    }
                    Err(e) => {
                        let msg = format!("Error opening {}: {e}", raw_target.display());
                        tracing::error!(target: "vee", path = %target.display(), error = %e, "failed to open initial path");
                        editor.status_message = msg;
                    }
                }
            }
            if let Some(first_id) = first_opened
                && cli.paths.len() > 1
            {
                editor.switch_buffer(first_id);
            }
        }
        if let Some(ref piped_text) = piped_stdin {
            editor.open_piped_input(piped_text, cli.require_save_stdin);
        } else if cli.paths.is_empty() {
            // Default: open current working directory in oil.nvim view if no file or stdin given
            if let Err(e) = editor.open_oil(&workspace_root, true) {
                tracing::warn!(target: "vee", cwd = %workspace_root.display(), error = %e, "failed to open initial oil view");
            }
        }

        let (w, h) = terminal::size()?;
        let mut surface = Surface::new(w, h);
        let mut out = stdout();
        let mut last_cursor_shape = None;
        let mut last_cursor_pos: Option<Option<(u16, u16)>> = None;
        let mut needs_render = true;

        loop {
            if editor.poll_lsp_events() {
                needs_render = true;
            }
            for stale_img in editor.take_image_invalidations() {
                image_session.0.invalidate_path(&stale_img);
                images_dirty = true;
                needs_render = true;
            }
            if images_dirty || editor.has_due_render_timer() {
                needs_render = true;
            }

            if needs_render {
                let cursor_pos = editor.render(&mut surface);
                let desired_shape = editor.desired_cursor_shape();
                let shape_update = (last_cursor_shape != Some(desired_shape))
                    .then(|| desired_shape.to_crossterm());
                let pos_changed = last_cursor_pos != Some(cursor_pos);
                let placements = editor.image_placements();
                if image_session.0.uses_unicode_placeholders() {
                    let mut pre_gfx = Vec::new();
                    let _ = image_session
                        .0
                        .sync_frame(&mut pre_gfx, placements, images_dirty)?;
                    images_dirty = false;
                    for ph in image_session.0.active_placeholders() {
                        surface.set_image_placeholder_rect(
                            ph.rect.x,
                            ph.rect.y,
                            ph.rect.width,
                            ph.rect.height,
                            ph.kitty_id,
                            ph.placement_id,
                        );
                    }
                    surface.flush_with_cursor_and_pre_graphics(
                        &mut out,
                        cursor_pos,
                        shape_update,
                        pos_changed,
                        sync_graphics,
                        &pre_gfx,
                    )?;
                } else {
                    surface.flush_with_cursor_and_graphics(
                        &mut out,
                        cursor_pos,
                        shape_update,
                        pos_changed,
                        sync_graphics,
                        |gfx_buf, cells_changed| {
                            let wrote = image_session.0.sync_frame(
                                gfx_buf,
                                placements,
                                cells_changed || images_dirty,
                            )?;
                            images_dirty = false;
                            Ok(wrote)
                        },
                    )?;
                }
                last_cursor_shape = Some(desired_shape);
                last_cursor_pos = Some(cursor_pos);
                needs_render = false;
            }

            if editor.should_quit {
                break;
            }

            let poll_ms = if editor.has_pending_async_work() {
                2
            } else {
                16
            };
            #[cfg(unix)]
            if kitty_keyboard {
                if let Ok((nw, nh)) = terminal::size()
                    && (nw != surface.width || nh != surface.height)
                {
                    surface.resize(nw, nh);
                    image_session.on_resize(guard.image_caps.in_tmux, &mut tmux_info);
                    images_dirty = true;
                    needs_render = true;
                }
                if stdin_buf.is_empty() {
                    let _ = poll_stdin_bytes(&mut stdin_buf, poll_ms as i32)?;
                }
                while !stdin_buf.is_empty() {
                    match parse_next_terminal_event(&mut stdin_buf) {
                        Ok(Some(TerminalEvent::Key(key_input))) => {
                            editor.handle_key_input(key_input).await;
                            needs_render = true;
                            if editor.should_quit {
                                break;
                            }
                        }
                        Ok(Some(TerminalEvent::Paste(text))) => {
                            editor.handle_paste(text);
                            needs_render = true;
                        }
                        Ok(Some(TerminalEvent::FocusGained)) => {
                            editor.set_terminal_focused(true);
                            needs_render = true;
                            if image_session
                                .on_focus_gained(guard.image_caps.in_tmux, &mut tmux_info)
                            {
                                images_dirty = true;
                            }
                        }
                        Ok(Some(TerminalEvent::FocusLost)) => {
                            editor.set_terminal_focused(false);
                            needs_render = true;
                            image_session.on_focus_lost(&mut out);
                        }
                        Ok(None) => {}
                        Err(_) => {
                            let wait_ms = if stdin_buf.starts_with(b"\x1b[200~") {
                                50
                            } else {
                                5
                            };
                            if !poll_stdin_bytes(&mut stdin_buf, wait_ms)? {
                                stdin_buf.clear();
                                break;
                            }
                        }
                    }
                }
                if editor.should_quit {
                    break;
                }
                continue;
            }
            if event::poll(Duration::from_millis(poll_ms))? {
                let mut processed = 0usize;
                let mut pending_resize: Option<(u16, u16)> = None;
                let mut has_event = true;
                while has_event && processed < MAX_EVENT_BATCH {
                    let ev = event::read()?;
                    if is_actionable_crossterm_event(&ev) {
                        match ev {
                            Event::Key(key) => {
                                editor.handle_key_input(KeyInput::from(key)).await;
                                needs_render = true;
                                if editor.should_quit {
                                    break;
                                }
                            }
                            Event::Paste(text) => {
                                editor.handle_paste(text);
                                needs_render = true;
                            }
                            Event::Resize(nw, nh) => {
                                pending_resize = Some((nw, nh));
                                needs_render = true;
                            }
                            Event::FocusGained => {
                                editor.set_terminal_focused(true);
                                needs_render = true;
                                if image_session
                                    .on_focus_gained(guard.image_caps.in_tmux, &mut tmux_info)
                                {
                                    images_dirty = true;
                                }
                            }
                            Event::FocusLost => {
                                editor.set_terminal_focused(false);
                                needs_render = true;
                                image_session.on_focus_lost(&mut out);
                            }
                            _ => {}
                        }
                    }
                    processed += 1;
                    has_event = poll_next_queued_crossterm_event()?;
                }
                if let Some((nw, nh)) = pending_resize {
                    surface.resize(nw, nh);
                    image_session.on_resize(guard.image_caps.in_tmux, &mut tmux_info);
                    images_dirty = true;
                    needs_render = true;
                }
                if editor.should_quit {
                    break;
                }
            }
        }

        let plan = if editor.should_restart {
            let restart_args = if editor.restart_args.is_empty() {
                args.iter()
                    .map(|a| {
                        let p = vee_core::path::normalize_path(a);
                        if p.is_relative() {
                            vee_core::path::display_path(vee_core::path::join_path(&cwd, &p))
                        } else {
                            vee_core::path::display_path(&p)
                        }
                    })
                    .collect()
            } else {
                std::mem::take(&mut editor.restart_args)
            };
            Some((editor.workspace_root.clone(), restart_args))
        } else {
            None
        };

        // Drop editor (LSP children, FFF engine) before TerminalGuard restores the terminal.
        drop(editor);
        tracing::info!(target: "vee", restarting = plan.is_some(), "exiting vee");
        plan
    };

    if let Some((restart_cwd, restart_args)) = restart_plan {
        let exe = std::env::current_exe()
            .map(resolve_restart_exe)
            .or_else(|_| {
                std::env::args_os()
                    .next()
                    .map(PathBuf::from)
                    .ok_or_else(|| anyhow::anyhow!("unable to determine executable path"))
            })?;
        tracing::info!(
            target: "vee",
            exe = %exe.display(),
            cwd = %restart_cwd.display(),
            args = ?restart_args,
            "restarting vee"
        );
        let mut cmd = std::process::Command::new(&exe);
        cmd.args(&restart_args)
            .current_dir(vee_core::path::to_os_path(&restart_cwd));
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let err = cmd.exec();
            tracing::error!(target: "vee", exe = %exe.display(), error = %err, "exec restart failed");
            return Err(err.into());
        }
        #[cfg(not(unix))]
        {
            let status = cmd.status()?;
            std::process::exit(status.code().unwrap_or(0));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cli_args_handles_files_dirs_stdin_and_flags() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();

        let parsed = parse_cli_args(&s(&["src/main.rs", "crates/vee-editor"]));
        assert_eq!(
            parsed.paths,
            vec![
                PathBuf::from("src/main.rs"),
                PathBuf::from("crates/vee-editor")
            ]
        );
        assert!(!parsed.read_stdin);
        assert!(!parsed.require_save_stdin);

        let piped = parse_cli_args(&s(&["--require-save", "-"]));
        assert!(piped.paths.is_empty());
        assert!(piped.read_stdin);
        assert!(piped.require_save_stdin);

        let with_log = parse_cli_args(&s(&["--log-level=debug", "--", "-literal.txt"]));
        assert_eq!(with_log.log_level, Some(LogLevel::Debug));
        assert!(!with_log.read_stdin);
        assert_eq!(with_log.paths, vec![PathBuf::from("-literal.txt")]);
    }

    #[test]
    fn actionable_crossterm_events_ignore_windows_key_releases_and_mouse() {
        let press = Event::Key(event::KeyEvent::new_with_kind(
            event::KeyCode::Char('a'),
            event::KeyModifiers::NONE,
            event::KeyEventKind::Press,
        ));
        let repeat = Event::Key(event::KeyEvent::new_with_kind(
            event::KeyCode::Char('a'),
            event::KeyModifiers::NONE,
            event::KeyEventKind::Repeat,
        ));
        let release = Event::Key(event::KeyEvent::new_with_kind(
            event::KeyCode::Char('a'),
            event::KeyModifiers::NONE,
            event::KeyEventKind::Release,
        ));
        assert!(is_actionable_crossterm_event(&press));
        assert!(is_actionable_crossterm_event(&repeat));
        assert!(!is_actionable_crossterm_event(&release));
        assert!(is_actionable_crossterm_event(&Event::Resize(120, 40)));
        assert!(is_actionable_crossterm_event(&Event::FocusGained));
        assert!(is_actionable_crossterm_event(&Event::FocusLost));
        assert!(is_actionable_crossterm_event(&Event::Paste("hi".into())));
        assert!(!is_actionable_crossterm_event(&Event::Mouse(
            event::MouseEvent {
                kind: event::MouseEventKind::Moved,
                column: 0,
                row: 0,
                modifiers: event::KeyModifiers::NONE,
            }
        )));
    }
}
