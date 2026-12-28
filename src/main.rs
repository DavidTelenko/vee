use std::io::{Write, stdout};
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
    ImageManager, ProbeOutcome, TerminalCapabilities, TmuxInfo, detect_from_env,
    detect_tmux_capabilities, kitty_graphics_query_bytes, parse_kitty_graphics_probe,
    query_terminal_cell_size_with_tmux, query_tmux_info, resolve_capabilities, write_delete_all,
};
use vee_ui::Surface;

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
        if self.image_caps.supports_images() {
            let _ = write_delete_all(&mut out, self.image_caps.in_tmux);
        }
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

fn parse_cli_log_level(args: &[String]) -> Option<LogLevel> {
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--log-level"
            && let Some(val) = args.get(i + 1)
        {
            return LogLevel::parse(val);
        }
        i += 1;
    }
    None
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
    let cwd = std::env::current_dir()?;
    let (cfg, langs, config_err) = match try_load_config() {
        Ok((c, l)) => (c, l, None),
        Err(e) => (
            EditorConfig::default(),
            LanguagesConfig::default(),
            Some(format!("Config error: {e}")),
        ),
    };

    let (parsed_log_level, log_level_valid) = cfg.log.parse_level();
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
        let mut editor = Editor::new(cwd.clone(), cfg, langs, true);
        editor.set_image_capabilities(guard.image_caps.clone());
        let mut image_manager = ImageManager::new(
            guard.image_caps.clone(),
            query_terminal_cell_size_with_tmux(guard.tmux_info.as_ref()),
        );
        if let Some(ref info) = guard.tmux_info {
            image_manager.set_pane_offset((info.pane_offset_x, info.pane_offset_y));
        }
        let mut tmux_info = guard.tmux_info.clone();
        let sync_graphics = !guard.image_caps.in_tmux;
        let mut images_dirty = false;
        tracing::info!(
            target: "vee",
            kitty_keyboard = guard.kitty_keyboard,
            image_protocol = ?guard.image_caps.protocol,
            in_tmux = guard.image_caps.in_tmux,
            terminal = ?guard.image_caps.terminal_name,
            "detected terminal capabilities"
        );
        editor.ensure_configured_treesitter_languages();
        editor.ensure_configured_spell_dictionaries();
        if let Some(err_msg) = config_err {
            editor.status_message = err_msg;
        }

        if let Some(first_arg) = args.first() {
            let target = PathBuf::from(first_arg);
            if let Err(e) = editor.open_path(&target).await {
                let msg = format!("Error opening {}: {e}", target.display());
                tracing::error!(target: "vee", path = %target.display(), error = %e, "failed to open initial path");
                editor.status_message = msg;
            }
        } else {
            // Default: open current working directory in oil.nvim view if no file given
            if let Err(e) = editor.open_oil(&cwd, true) {
                tracing::warn!(target: "vee", cwd = %cwd.display(), error = %e, "failed to open initial oil view");
            }
        }

        let (w, h) = terminal::size()?;
        let mut surface = Surface::new(w, h);
        let mut out = stdout();
        let mut last_cursor_shape = None;
        let mut last_cursor_pos: Option<Option<(u16, u16)>> = None;

        loop {
            editor.poll_lsp_events();
            for stale_img in editor.take_image_invalidations() {
                image_manager.invalidate_path(&stale_img);
                images_dirty = true;
            }
            let cursor_pos = editor.render(&mut surface);
            let desired_shape = editor.desired_cursor_shape();
            let shape_update =
                (last_cursor_shape != Some(desired_shape)).then(|| desired_shape.to_crossterm());
            let pos_changed = last_cursor_pos != Some(cursor_pos);
            let placements = editor.image_placements();
            surface.flush_with_cursor_and_graphics(
                &mut out,
                cursor_pos,
                shape_update,
                pos_changed,
                sync_graphics,
                |gfx_buf, cells_changed| {
                    let wrote = image_manager.sync_frame(
                        gfx_buf,
                        placements,
                        cells_changed || images_dirty,
                    )?;
                    images_dirty = false;
                    Ok(wrote)
                },
            )?;
            last_cursor_shape = Some(desired_shape);
            last_cursor_pos = Some(cursor_pos);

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
                    if guard.image_caps.in_tmux {
                        tmux_info = query_tmux_info();
                        if let Some(ref info) = tmux_info {
                            image_manager.set_pane_offset((info.pane_offset_x, info.pane_offset_y));
                        }
                    }
                    image_manager
                        .set_cell_size(query_terminal_cell_size_with_tmux(tmux_info.as_ref()));
                    images_dirty = true;
                }
                if stdin_buf.is_empty() {
                    let _ = poll_stdin_bytes(&mut stdin_buf, poll_ms as i32)?;
                }
                while !stdin_buf.is_empty() {
                    match parse_next_terminal_event(&mut stdin_buf) {
                        Ok(Some(TerminalEvent::Key(key_input))) => {
                            editor.handle_key_input(key_input).await;
                            if editor.should_quit {
                                break;
                            }
                        }
                        Ok(Some(TerminalEvent::Paste(text))) => {
                            editor.handle_paste(text);
                        }
                        Ok(Some(TerminalEvent::FocusGained)) => {
                            editor.set_terminal_focused(true);
                            if guard.image_caps.in_tmux {
                                tmux_info = query_tmux_info();
                                if let Some(ref info) = tmux_info {
                                    image_manager
                                        .set_pane_offset((info.pane_offset_x, info.pane_offset_y));
                                }
                                images_dirty = true;
                            }
                        }
                        Ok(Some(TerminalEvent::FocusLost)) => {
                            editor.set_terminal_focused(false);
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
                match event::read()? {
                    Event::Key(key) => {
                        // Windows ConPTY emits both Press and Release events for every keystroke;
                        // ignore Release so keys are never processed twice.
                        if key.kind == event::KeyEventKind::Release {
                            continue;
                        }
                        editor.handle_key_input(KeyInput::from(key)).await;
                        if editor.should_quit {
                            break;
                        }
                    }
                    Event::Paste(text) => {
                        editor.handle_paste(text);
                    }
                    Event::Resize(nw, nh) => {
                        surface.resize(nw, nh);
                        if guard.image_caps.in_tmux {
                            tmux_info = query_tmux_info();
                            if let Some(ref info) = tmux_info {
                                image_manager
                                    .set_pane_offset((info.pane_offset_x, info.pane_offset_y));
                            }
                        }
                        image_manager
                            .set_cell_size(query_terminal_cell_size_with_tmux(tmux_info.as_ref()));
                        images_dirty = true;
                    }
                    Event::FocusGained => {
                        editor.set_terminal_focused(true);
                        if guard.image_caps.in_tmux {
                            tmux_info = query_tmux_info();
                            if let Some(ref info) = tmux_info {
                                image_manager
                                    .set_pane_offset((info.pane_offset_x, info.pane_offset_y));
                            }
                            images_dirty = true;
                        }
                    }
                    Event::FocusLost => {
                        editor.set_terminal_focused(false);
                    }
                    _ => {}
                }
            }
        }

        let plan = if editor.should_restart {
            let restart_args = if editor.restart_args.is_empty() {
                args.iter()
                    .map(|a| {
                        let p = PathBuf::from(a);
                        if p.is_relative() {
                            cwd.join(p).to_string_lossy().into_owned()
                        } else {
                            a.clone()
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
        cmd.args(&restart_args).current_dir(&restart_cwd);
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
