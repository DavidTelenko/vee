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
use vee_editor::config::{EditorConfig, LanguagesConfig, try_load_config};
use vee_editor::editor::{Editor, resolve_restart_exe};
use vee_ui::Surface;

struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> Result<Self> {
        terminal::enable_raw_mode()?;
        execute!(stdout(), EnterAlternateScreen, cursor::Hide)?;
        Ok(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut out = stdout();
        let _ = execute!(
            out,
            cursor::SetCursorStyle::DefaultUserShape,
            cursor::Show,
            LeaveAlternateScreen
        );
        let _ = out.flush();
        let _ = terminal::disable_raw_mode();
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir()?;
    let (cfg, langs, config_err) = match try_load_config() {
        Ok((c, l)) => (c, l, None),
        Err(e) => (
            EditorConfig::default(),
            LanguagesConfig::default(),
            Some(format!("Config error: {e}")),
        ),
    };

    let restart_plan: Option<(PathBuf, Vec<String>)> = {
        let _guard = TerminalGuard::enter()?;
        let mut editor = Editor::new(cwd.clone(), cfg, langs, true);
        if let Some(err_msg) = config_err {
            editor.status_message = err_msg;
        }

        if let Some(first_arg) = args.first() {
            let target = PathBuf::from(first_arg);
            if let Err(e) = editor.open_path(&target).await {
                editor.status_message = format!("Error opening {}: {e}", target.display());
            }
        } else {
            // Default: open current working directory in oil.nvim view if no file given
            let _ = editor.open_oil(&cwd, true);
        }

        let (w, h) = terminal::size()?;
        let mut surface = Surface::new(w, h);
        let mut out = stdout();
        let mut last_cursor_shape = None;
        let mut last_cursor_pos: Option<Option<(u16, u16)>> = None;

        loop {
            editor.poll_lsp_events();
            let cursor_pos = editor.render(&mut surface);
            let did_flush = surface.flush(&mut out)?;

            let desired_shape = editor.desired_cursor_shape();
            if last_cursor_shape != Some(desired_shape) {
                execute!(out, desired_shape.to_crossterm())?;
                last_cursor_shape = Some(desired_shape);
            }
            if did_flush || last_cursor_pos != Some(cursor_pos) {
                if let Some((cx, cy)) = cursor_pos {
                    execute!(out, cursor::MoveTo(cx, cy), cursor::Show)?;
                } else {
                    execute!(out, cursor::Hide)?;
                }
                last_cursor_pos = Some(cursor_pos);
            }

            if editor.should_quit {
                break;
            }

            let poll_ms = if editor.has_pending_async_work() {
                2
            } else {
                16
            };
            if event::poll(Duration::from_millis(poll_ms))? {
                match event::read()? {
                    Event::Key(key) => {
                        editor.handle_key(key).await;
                        if editor.should_quit {
                            break;
                        }
                    }
                    Event::Resize(nw, nh) => {
                        surface.resize(nw, nh);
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
        let mut cmd = std::process::Command::new(&exe);
        cmd.args(&restart_args).current_dir(&restart_cwd);
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let err = cmd.exec();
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
