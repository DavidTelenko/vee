use std::io::stdout;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use crossterm::{
    cursor,
    event::{self, Event},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use vee_editor::config::load_config;
use vee_editor::editor::Editor;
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
        let _ = execute!(
            stdout(),
            cursor::SetCursorStyle::DefaultUserShape,
            cursor::Show,
            LeaveAlternateScreen
        );
        let _ = terminal::disable_raw_mode();
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir()?;
    let (cfg, langs) = load_config();

    let mut editor = Editor::new(cwd.clone(), cfg, langs, true);

    if let Some(first_arg) = args.first() {
        let target = PathBuf::from(first_arg);
        if let Err(e) = editor.open_path(&target).await {
            editor.status_message = format!("Error opening {}: {e}", target.display());
        }
    } else {
        // Default: open current working directory in oil.nvim view if no file given
        let _ = editor.open_oil(&cwd, true);
    }

    let _guard = TerminalGuard::enter()?;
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
                }
                Event::Resize(nw, nh) => {
                    surface.resize(nw, nh);
                }
                _ => {}
            }
        }
    }

    Ok(())
}
