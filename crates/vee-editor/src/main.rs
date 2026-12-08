mod config;
mod editor;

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
use vee_ui::Surface;

use crate::config::load_config;
use crate::editor::Editor;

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
        let _ = execute!(stdout(), cursor::Show, LeaveAlternateScreen);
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
        let _ = editor.open_oil(&cwd, false);
    }

    let _guard = TerminalGuard::enter()?;
    let (w, h) = terminal::size()?;
    let mut surface = Surface::new(w, h);
    let mut out = stdout();

    loop {
        editor.poll_lsp_events();
        let _cursor_pos = editor.render(&mut surface);
        surface.flush(&mut out)?;

        if editor.should_quit {
            break;
        }

        if event::poll(Duration::from_millis(16))? {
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
