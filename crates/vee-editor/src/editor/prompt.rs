//! Blocking Vim-style choice prompts (`W12` file-changed dialog, write conflict, ...).
//!
//! A prompt is shown as a centered `Overlay::Confirm` window and swallows keys until one of
//! its choices is picked; `<Esc>` always picks the default (safe) choice.

use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent};
use vee_core::BufferId;
use vee_ui::Overlay;

use super::Editor;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptKind {
    /// `W12`: file changed on disk while the buffer has unsaved edits.
    /// `[O]K` keeps the buffer, `(L)oad File` / `Load File (a)nd Options` reloads from disk.
    FileChanged { buffer: BufferId },
    /// `:w` on a file that changed on disk since it was read: `(y/n)` to overwrite.
    WriteConflict {
        buffer: BufferId,
        path_override: Option<String>,
    },
}

impl PromptKind {
    fn render(&self, file: &str) -> (String, Vec<String>) {
        match self {
            PromptKind::FileChanged { .. } => (
                "W12".into(),
                vec![
                    format!(
                        "W12: Warning: File \"{file}\" has changed and the buffer was changed in Vee as well"
                    ),
                    "See \":help W12\" for more info.".into(),
                    String::new(),
                    "[O]K, (L)oad File, Load File (a)nd Options:".into(),
                ],
            ),
            PromptKind::WriteConflict { .. } => (
                "WARNING".into(),
                vec![
                    format!("WARNING: The file \"{file}\" has been changed since reading it!!!"),
                    String::new(),
                    "Do you really want to write to it (y/n)?".into(),
                ],
            ),
        }
    }

    fn buffer(&self) -> BufferId {
        match self {
            PromptKind::FileChanged { buffer } | PromptKind::WriteConflict { buffer, .. } => {
                *buffer
            }
        }
    }
}

impl Editor {
    /// Opens a blocking choice prompt (replacing any plain overlay).
    pub(crate) fn open_prompt(&mut self, kind: PromptKind) {
        let file = self
            .buffers
            .get(&kind.buffer())
            .and_then(|b| b.kind.file_path().map(Path::to_path_buf))
            .map(|p| {
                p.strip_prefix(&self.workspace_root)
                    .unwrap_or(&p)
                    .display()
                    .to_string()
            })
            .unwrap_or_default();
        let (title, lines) = kind.render(&file);
        self.overlay = Some(Overlay::Confirm { title, lines });
        self.pending_prompt = Some(kind);
    }

    /// Whether a prompt can be opened right now without stealing focus from another modal.
    pub(crate) fn can_open_prompt(&self) -> bool {
        self.pending_prompt.is_none()
            && self.overlay.is_none()
            && self.finder.is_none()
            && self.pending_oil_ops.is_none()
    }

    /// Handles a key while a prompt is open. Returns `true` when the key was consumed.
    pub(crate) async fn handle_prompt_key(&mut self, key: KeyEvent) -> bool {
        let Some(kind) = self.pending_prompt.clone() else {
            return false;
        };
        let KeyCode::Char(c) = key.code else {
            if matches!(key.code, KeyCode::Esc | KeyCode::Enter) {
                self.close_prompt();
                self.prompt_default(&kind);
            }
            return true;
        };
        match (&kind, c.to_ascii_lowercase()) {
            (PromptKind::FileChanged { .. }, 'o') => {
                self.close_prompt();
                self.prompt_default(&kind);
            }
            (PromptKind::FileChanged { buffer }, 'l' | 'a') => {
                self.close_prompt();
                self.reload_buffer(*buffer, true);
            }
            (
                PromptKind::WriteConflict {
                    buffer,
                    path_override,
                },
                'y',
            ) => {
                self.close_prompt();
                if self.active_buffer == *buffer {
                    self.save_active_buffer_with(path_override.as_deref(), true)
                        .await;
                }
            }
            (PromptKind::WriteConflict { .. }, 'n') => {
                self.close_prompt();
                self.prompt_default(&kind);
            }
            _ => {}
        }
        true
    }

    fn close_prompt(&mut self) {
        self.pending_prompt = None;
        self.overlay = None;
    }

    fn prompt_default(&mut self, kind: &PromptKind) {
        match kind {
            PromptKind::FileChanged { .. } => {
                self.status_message = "Keeping buffer changes (use :e! to reload)".into();
            }
            PromptKind::WriteConflict { .. } => {
                self.status_message = "Write cancelled (use :w! to overwrite)".into();
            }
        }
    }
}
