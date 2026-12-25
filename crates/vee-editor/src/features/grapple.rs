use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A single Grapple quick-list entry, matching `grapple.nvim`'s `Tag` struct.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GrappleTag {
    /// Absolute path to the tagged file.
    pub path: PathBuf,
    /// Optional user-assigned name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Optional saved cursor position `(line_1_indexed, col_0_indexed)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<(usize, usize)>,
}

/// On-disk JSON format for a scope's tag list.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PersistedScope {
    scope_id: String,
    tags: Vec<GrappleTag>,
}

/// Resolved Grapple scope identifying which persisted quick list is active.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedGrappleScope {
    /// Unique identifier persisted on disk (e.g. `/repo/root:main`).
    pub id: String,
    /// Human-readable label shown in the Grapple window title (e.g. `main` or dir basename).
    pub label: String,
    /// Base directory used to compute relative display paths.
    pub base_dir: PathBuf,
}

/// Resolves the active Grapple scope (`git_branch` | `git` | `cwd` | `global`).
pub fn resolve_scope(scope_name: &str, workspace_root: &Path) -> ResolvedGrappleScope {
    let canonical_ws =
        std::fs::canonicalize(workspace_root).unwrap_or_else(|_| workspace_root.to_path_buf());
    match scope_name {
        "global" => ResolvedGrappleScope {
            id: "global".to_string(),
            label: "global".to_string(),
            base_dir: canonical_ws,
        },
        "cwd" => {
            let label = canonical_ws
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("cwd")
                .to_string();
            ResolvedGrappleScope {
                id: canonical_ws.to_string_lossy().into_owned(),
                label,
                base_dir: canonical_ws,
            }
        }
        "git" => {
            if let Some(root) = vee_git::find_repo_root(&canonical_ws) {
                let canon_root = std::fs::canonicalize(&root).unwrap_or(root);
                let label = canon_root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("git")
                    .to_string();
                ResolvedGrappleScope {
                    id: canon_root.to_string_lossy().into_owned(),
                    label,
                    base_dir: canon_root,
                }
            } else {
                resolve_scope("cwd", &canonical_ws)
            }
        }
        // Default: "git_branch" (matches grapple.nvim & ~/.configs/configs/nvim/lua/plugins/menus/grapple.lua)
        _ => {
            if let Some(root) = vee_git::find_repo_root(&canonical_ws) {
                let canon_root = std::fs::canonicalize(&root).unwrap_or(root);
                if let Some(branch) = vee_git::current_branch(&canon_root) {
                    let id = format!("{}:{}", canon_root.to_string_lossy(), branch);
                    return ResolvedGrappleScope {
                        id,
                        label: branch,
                        base_dir: canon_root,
                    };
                }
                let label = canon_root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("git")
                    .to_string();
                ResolvedGrappleScope {
                    id: canon_root.to_string_lossy().into_owned(),
                    label,
                    base_dir: canon_root,
                }
            } else {
                resolve_scope("cwd", &canonical_ws)
            }
        }
    }
}

/// Percent-encodes a scope ID into a safe filename, matching `grapple.nvim`'s `state.lua`.
pub fn scope_save_path(save_dir: &Path, scope_id: &str) -> PathBuf {
    let mut encoded = String::with_capacity(scope_id.len() * 2);
    for b in scope_id.as_bytes() {
        if b.is_ascii_alphanumeric() {
            encoded.push(*b as char);
        } else {
            encoded.push_str(&format!("%{:02X}", b));
        }
    }
    // Guard against filesystem 255-byte filename limits for deeply nested paths
    if encoded.len() > 200 {
        let mut hash: u64 = 0xcbf29ce484222325;
        for &b in scope_id.as_bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        encoded.truncate(160);
        encoded.push_str(&format!("_{hash:016x}"));
    }
    save_dir.join(format!("{encoded}.json"))
}

/// Persistent per-scope quick-list container.
#[derive(Debug, Clone)]
pub struct GrappleStore {
    pub scope: ResolvedGrappleScope,
    pub tags: Vec<GrappleTag>,
    save_dir: Option<PathBuf>,
}

impl GrappleStore {
    pub fn load(scope: ResolvedGrappleScope, save_dir: Option<PathBuf>) -> Self {
        let tags = save_dir
            .as_deref()
            .map(|dir| scope_save_path(dir, &scope.id))
            .and_then(|p| match std::fs::read_to_string(&p) {
                Ok(raw) => match serde_json::from_str::<PersistedScope>(&raw) {
                    Ok(parsed) => Some(parsed.tags),
                    Err(e) => {
                        tracing::warn!(
                            target: "vee_editor::grapple",
                            path = %p.display(),
                            error = %e,
                            "corrupt grapple scope JSON; starting empty"
                        );
                        None
                    }
                },
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => {
                    tracing::warn!(
                        target: "vee_editor::grapple",
                        path = %p.display(),
                        error = %e,
                        "failed to read grapple scope file"
                    );
                    None
                }
            })
            .unwrap_or_default();
        Self {
            scope,
            tags,
            save_dir,
        }
    }

    fn save_logged(&self) {
        if let Err(e) = self.save() {
            tracing::warn!(
                target: "vee_editor::grapple",
                scope = %self.scope.id,
                error = %e,
                "failed to persist grapple quick list"
            );
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let Some(dir) = &self.save_dir else {
            return Ok(());
        };
        std::fs::create_dir_all(dir)?;
        let path = scope_save_path(dir, &self.scope.id);
        let payload = PersistedScope {
            scope_id: self.scope.id.clone(),
            tags: self.tags.clone(),
        };
        let json = serde_json::to_string_pretty(&payload)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        let tmp_name = format!(
            ".{}.tmp.{}",
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("grapple"),
            std::process::id()
        );
        let tmp_path = path.with_file_name(tmp_name);
        std::fs::write(&tmp_path, json)?;
        std::fs::rename(&tmp_path, &path)?;
        Ok(())
    }

    fn normalize(path: &Path) -> PathBuf {
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }

    pub fn find_index(&self, path: &Path) -> Option<usize> {
        let target = Self::normalize(path);
        self.tags
            .iter()
            .position(|t| t.path == path || Self::normalize(&t.path) == target)
    }

    /// Toggles `path` in the quick list. Returns `true` if added, `false` if removed.
    pub fn toggle(&mut self, path: &Path, cursor: Option<(usize, usize)>) -> bool {
        if let Some(idx) = self.find_index(path) {
            self.tags.remove(idx);
            self.save_logged();
            false
        } else {
            let norm = Self::normalize(path);
            self.tags.push(GrappleTag {
                path: norm,
                name: None,
                cursor,
            });
            self.save_logged();
            true
        }
    }

    /// Adds or updates a tag for `path` (preserving order if already present).
    pub fn tag(&mut self, path: &Path, name: Option<String>, cursor: Option<(usize, usize)>) {
        if let Some(idx) = self.find_index(path) {
            if let Some(n) = name {
                self.tags[idx].name = Some(n);
            }
            if cursor.is_some() {
                self.tags[idx].cursor = cursor;
            }
        } else {
            self.tags.push(GrappleTag {
                path: Self::normalize(path),
                name,
                cursor,
            });
        }
        self.save_logged();
    }

    /// Removes `path` from the quick list if present. Returns `true` if removed.
    pub fn untag(&mut self, path: &Path) -> bool {
        if let Some(idx) = self.find_index(path) {
            self.tags.remove(idx);
            self.save_logged();
            true
        } else {
            false
        }
    }

    /// Removes the tag at 0-based `idx`.
    pub fn remove_at(&mut self, idx: usize) -> Option<GrappleTag> {
        if idx < self.tags.len() {
            let removed = self.tags.remove(idx);
            self.save_logged();
            Some(removed)
        } else {
            None
        }
    }

    /// Swaps the tag at `idx` up (`delta = -1`) or down (`delta = 1`). Returns the new index.
    pub fn move_tag(&mut self, idx: usize, delta: isize) -> Option<usize> {
        if idx >= self.tags.len() {
            return None;
        }
        let target = idx as isize + delta;
        if target < 0 || target >= self.tags.len() as isize {
            return None;
        }
        let target = target as usize;
        self.tags.swap(idx, target);
        self.save_logged();
        Some(target)
    }

    /// Selects a tag by 1-based index.
    pub fn select_index(&self, one_based: usize) -> Option<&GrappleTag> {
        if one_based == 0 {
            return None;
        }
        self.tags.get(one_based - 1)
    }

    /// Selects a tag by its assigned name.
    pub fn select_name(&self, name: &str) -> Option<&GrappleTag> {
        self.tags.iter().find(|t| t.name.as_deref() == Some(name))
    }

    /// Cycles to the next (`next == true`) or previous (`next == false`) tag relative to `current_path`.
    pub fn cycle(&self, next: bool, current_path: Option<&Path>) -> Option<&GrappleTag> {
        if self.tags.is_empty() {
            return None;
        }
        let cur_idx = current_path.and_then(|p| self.find_index(p));
        let target_idx = match cur_idx {
            Some(i) => {
                if next {
                    (i + 1) % self.tags.len()
                } else {
                    (i + self.tags.len() - 1) % self.tags.len()
                }
            }
            None => {
                if next {
                    0
                } else {
                    self.tags.len() - 1
                }
            }
        };
        self.tags.get(target_idx)
    }

    /// Updates the stored cursor position for `path` if it is currently tagged.
    pub fn update_cursor(&mut self, path: &Path, line_1_based: usize, col_0_based: usize) {
        if let Some(idx) = self.find_index(path) {
            let next = Some((line_1_based, col_0_based));
            if self.tags[idx].cursor != next {
                self.tags[idx].cursor = next;
                self.save_logged();
            }
        }
    }

    /// Clears all tags in the current scope.
    pub fn reset(&mut self) {
        self.tags.clear();
        self.save_logged();
    }

    /// Formats a tag's path relative to `self.scope.base_dir`.
    pub fn display_path(&self, tag: &GrappleTag) -> String {
        tag.path
            .strip_prefix(&self.scope.base_dir)
            .unwrap_or(&tag.path)
            .to_string_lossy()
            .into_owned()
    }
}

mod editor_impl {
    use crate::editor::*;

    impl Editor {
        pub(crate) fn ensure_grapple_store(&mut self) -> &mut GrappleStore {
            let resolved = resolve_scope(&self.config.grapple.scope, &self.workspace_root);
            let needs_reload = self
                .grapple_store
                .as_ref()
                .is_none_or(|s| s.scope.id != resolved.id);
            if needs_reload {
                let dir = self.config.resolved_grapple_dir();
                self.grapple_store = Some(GrappleStore::load(resolved, dir));
            }
            self.grapple_store.as_mut().unwrap()
        }

        pub(crate) fn active_file_path_and_cursor(&self) -> Option<(PathBuf, (usize, usize))> {
            let buf = self.active();
            let path = buf.kind.file_path()?.to_path_buf();
            let (line0, col) = buf.cursor_line_col(buf.cursors.primary().head);
            Some((path, (line0 + 1, col)))
        }

        /// Toggles the active file buffer in the current branch's Grapple quick list (`<leader>ha`).
        pub fn grapple_toggle(&mut self) {
            let Some((path, cursor)) = self.active_file_path_and_cursor() else {
                self.status_message = "Grapple: active buffer is not a file".into();
                return;
            };
            let (added, label, count) = {
                let store = self.ensure_grapple_store();
                let added = store.toggle(&path, Some(cursor));
                (added, store.scope.label.clone(), store.tags.len())
            };
            let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
            self.status_message = if added {
                format!("Grapple [{label}]: tagged {fname} ({count} total)")
            } else {
                format!("Grapple [{label}]: untagged {fname} ({count} total)")
            };
            if self.grapple_menu.is_some() {
                self.refresh_grapple_overlay();
            }
        }

        /// Clears all tags in the current branch's Grapple quick list.
        pub fn grapple_reset(&mut self) {
            let label = {
                let store = self.ensure_grapple_store();
                store.reset();
                store.scope.label.clone()
            };
            self.status_message = format!("Grapple [{label}]: cleared all tags");
            if self.grapple_menu.is_some() {
                self.refresh_grapple_overlay();
            }
        }

        /// Opens or closes the interactive Grapple quick-list menu (`<leader><leader>`).
        pub fn grapple_toggle_menu(&mut self) {
            if self.grapple_menu.is_some() {
                self.grapple_menu = None;
                self.overlay = None;
                return;
            }
            // Update stored cursor for current buffer if tagged, and pre-select it in the menu
            let active_info = self.active_file_path_and_cursor();
            let initial_selected = {
                let store = self.ensure_grapple_store();
                if let Some((ref path, (line1, col))) = active_info {
                    store.update_cursor(path, line1, col);
                    store.find_index(path).unwrap_or(0)
                } else {
                    0
                }
            };
            self.grapple_menu = Some(GrappleSession {
                selected: initial_selected,
                pending_g: false,
            });
            self.refresh_grapple_overlay();
        }

        pub(crate) fn refresh_grapple_overlay(&mut self) {
            let active_path = self.active().kind.file_path().map(PathBuf::from);
            let quick_chars: Vec<char> = self.config.grapple.quick_select.chars().collect();
            let nerd = self.config.nerd_font;
            let width = self.config.grapple.width;
            let height = self.config.grapple.height;
            let border = BorderStyle::parse(&self.config.grapple.border);

            let (title, items, len) = {
                let store = self.ensure_grapple_store();
                let title = format!(" Grapple ({}) ", store.scope.label);
                let items: Vec<GrappleItem> = store
                    .tags
                    .iter()
                    .enumerate()
                    .map(|(idx, tag)| {
                        let display_path = store.display_path(tag);
                        let is_current = active_path
                            .as_deref()
                            .is_some_and(|p| paths_match(p, &tag.path));
                        let exists = tag.path.exists();
                        let icon = if nerd {
                            let fname = tag
                                .path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or(&display_path);
                            let dev = vee_ui::icons::file_icon(fname);
                            Some((dev.glyph.to_string(), Some(dev.color)))
                        } else {
                            None
                        };
                        GrappleItem {
                            quick_key: quick_chars.get(idx).copied(),
                            display_path,
                            name: tag.name.clone(),
                            is_current,
                            exists,
                            icon,
                        }
                    })
                    .collect();
                let len = items.len();
                (title, items, len)
            };

            let selected = if let Some(sess) = self.grapple_menu.as_mut() {
                if len == 0 {
                    sess.selected = 0;
                } else if sess.selected >= len {
                    sess.selected = len - 1;
                }
                sess.selected
            } else {
                0
            };

            self.overlay = Some(Overlay::Grapple {
            title,
            footer:
                "<CR> open · 1-9 quick · d remove · J/K reorder · <C-v>/<C-h> split · q/<Esc> close"
                    .to_string(),
            items,
            selected,
            width,
            height,
            border,
        });
        }

        pub(crate) async fn grapple_open_tag(
            &mut self,
            tag: GrappleTag,
            split: Option<SplitDirection>,
        ) {
            // Save current file's cursor before leaving if it is tagged
            if let Some((cur_path, (line1, col))) = self.active_file_path_and_cursor() {
                let store = self.ensure_grapple_store();
                store.update_cursor(&cur_path, line1, col);
            }
            self.record_current_jump();
            if let Some(dir) = split {
                self.window_split(dir, SplitPlacement::After, None);
            }
            match self.open_path(&tag.path).await {
                Ok(_) => {
                    if let Some((line1, col)) = tag.cursor {
                        let buf = self.active_mut();
                        let line0 = line1
                            .saturating_sub(1)
                            .min(buf.line_count().saturating_sub(1));
                        let line_start = motion::line_start_char(&buf.rope, line0);
                        let line_end = motion::line_last_char(&buf.rope, line0, false);
                        let pos = (line_start + col).min(line_end).min(buf.rope.len_chars());
                        buf.cursors = CursorSet::single(Cursor::point(pos));
                    }
                }
                Err(e) => {
                    self.status_message =
                        format!("Grapple: failed to open {}: {e}", tag.path.display());
                }
            }
        }

        /// Cycles to the next (`next == true`, `]h`) or previous (`next == false`, `[h`) Grapple tag.
        pub async fn grapple_cycle(&mut self, next: bool) {
            let cur_path = self.active().kind.file_path().map(PathBuf::from);
            let target = {
                let store = self.ensure_grapple_store();
                store.cycle(next, cur_path.as_deref()).cloned()
            };
            if let Some(tag) = target {
                self.grapple_open_tag(tag, None).await;
            } else {
                self.status_message = "Grapple: quick list is empty".into();
            }
        }

        pub(crate) async fn handle_grapple_key(&mut self, key: KeyEvent) {
            let Some(sess) = self.grapple_menu.as_mut() else {
                return;
            };
            if sess.pending_g {
                sess.pending_g = false;
                if key.code == KeyCode::Char('g') && key.modifiers.is_empty() {
                    sess.selected = 0;
                    self.refresh_grapple_overlay();
                }
                return;
            }

            // Quick-select keys (default `1`..`9`) jump immediately
            if key.modifiers.is_empty()
                && let KeyCode::Char(c) = key.code
                && let Some(idx) = self
                    .config
                    .grapple
                    .quick_select
                    .chars()
                    .position(|q| q == c)
            {
                let tag = {
                    let store = self.ensure_grapple_store();
                    store.tags.get(idx).cloned()
                };
                if let Some(tag) = tag {
                    self.grapple_menu = None;
                    self.overlay = None;
                    self.grapple_open_tag(tag, None).await;
                    return;
                }
            }

            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => {
                    self.grapple_menu = None;
                    self.overlay = None;
                }
                KeyCode::Char('j') | KeyCode::Down
                    if !key.modifiers.contains(KeyModifiers::CONTROL) =>
                {
                    let len = self.ensure_grapple_store().tags.len();
                    if len > 0
                        && let Some(s) = self.grapple_menu.as_mut()
                    {
                        s.selected = (s.selected + 1).min(len - 1);
                    }
                    self.refresh_grapple_overlay();
                }
                KeyCode::Char('k') | KeyCode::Up
                    if !key.modifiers.contains(KeyModifiers::CONTROL) =>
                {
                    if let Some(s) = self.grapple_menu.as_mut() {
                        s.selected = s.selected.saturating_sub(1);
                    }
                    self.refresh_grapple_overlay();
                }
                KeyCode::Char('g') if key.modifiers.is_empty() => {
                    if let Some(s) = self.grapple_menu.as_mut() {
                        s.pending_g = true;
                    }
                }
                KeyCode::Char('G') => {
                    let len = self.ensure_grapple_store().tags.len();
                    if let Some(s) = self.grapple_menu.as_mut() {
                        s.selected = len.saturating_sub(1);
                    }
                    self.refresh_grapple_overlay();
                }
                KeyCode::Enter => {
                    let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                    let tag = self.ensure_grapple_store().tags.get(idx).cloned();
                    self.grapple_menu = None;
                    self.overlay = None;
                    if let Some(tag) = tag {
                        self.grapple_open_tag(tag, None).await;
                    }
                }
                KeyCode::Char('v') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                    let tag = self.ensure_grapple_store().tags.get(idx).cloned();
                    self.grapple_menu = None;
                    self.overlay = None;
                    if let Some(tag) = tag {
                        self.grapple_open_tag(tag, Some(SplitDirection::Vertical))
                            .await;
                    }
                }
                KeyCode::Char('h' | 's') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                    let tag = self.ensure_grapple_store().tags.get(idx).cloned();
                    self.grapple_menu = None;
                    self.overlay = None;
                    if let Some(tag) = tag {
                        self.grapple_open_tag(tag, Some(SplitDirection::Horizontal))
                            .await;
                    }
                }
                KeyCode::Char('d' | 'x') | KeyCode::Delete => {
                    let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                    let _ = self.ensure_grapple_store().remove_at(idx);
                    self.refresh_grapple_overlay();
                }
                KeyCode::Char('J') | KeyCode::Char('j')
                    if key.code == KeyCode::Char('J')
                        || key.modifiers.contains(KeyModifiers::CONTROL) =>
                {
                    let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                    if let Some(new_idx) = self.ensure_grapple_store().move_tag(idx, 1)
                        && let Some(s) = self.grapple_menu.as_mut()
                    {
                        s.selected = new_idx;
                    }
                    self.refresh_grapple_overlay();
                }
                KeyCode::Char('K') | KeyCode::Char('k')
                    if key.code == KeyCode::Char('K')
                        || key.modifiers.contains(KeyModifiers::CONTROL) =>
                {
                    let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                    if let Some(new_idx) = self.ensure_grapple_store().move_tag(idx, -1)
                        && let Some(s) = self.grapple_menu.as_mut()
                    {
                        s.selected = new_idx;
                    }
                    self.refresh_grapple_overlay();
                }
                KeyCode::Char('c') if key.modifiers.is_empty() => {
                    self.grapple_reset();
                }
                _ => {}
            }
        }

        pub(crate) async fn execute_grapple_ex_command(&mut self, arg: &str) {
            let mut parts = arg.split_whitespace();
            let sub = parts.next().unwrap_or("toggle");
            match sub {
                "toggle" => self.grapple_toggle(),
                "tag" => {
                    let name = parts.next().map(String::from);
                    if let Some((path, cursor)) = self.active_file_path_and_cursor() {
                        let store = self.ensure_grapple_store();
                        store.tag(&path, name.clone(), Some(cursor));
                        let label = store.scope.label.clone();
                        self.status_message =
                            format!("Grapple [{label}]: tagged {}", path.display());
                    } else {
                        self.status_message = "Grapple: active buffer is not a file".into();
                    }
                }
                "untag" => {
                    if let Some((path, _)) = self.active_file_path_and_cursor() {
                        let removed = self.ensure_grapple_store().untag(&path);
                        self.status_message = if removed {
                            format!("Grapple: untagged {}", path.display())
                        } else {
                            "Grapple: file is not tagged".into()
                        };
                    }
                }
                "tags" => self.grapple_toggle_menu(),
                "cycle" => {
                    let dir = parts.next().unwrap_or("next");
                    let next = !matches!(dir, "prev" | "previous" | "backward");
                    self.grapple_cycle(next).await;
                }
                "select" => {
                    let Some(key) = parts.next() else {
                        self.status_message = "Usage: :grapple select <index|name>".into();
                        return;
                    };
                    let tag = {
                        let store = self.ensure_grapple_store();
                        if let Ok(idx) = key.parse::<usize>() {
                            store.select_index(idx).cloned()
                        } else {
                            store.select_name(key).cloned()
                        }
                    };
                    if let Some(tag) = tag {
                        self.grapple_open_tag(tag, None).await;
                    } else {
                        self.status_message = format!("Grapple: no tag matching `{key}`");
                    }
                }
                "reset" | "clear" => self.grapple_reset(),
                other => {
                    self.status_message = format!("Unknown Grapple subcommand: {other}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn grapple_store_persists_per_git_branch_and_cycles() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        let save_dir = dir.path().join("grapple-data");
        std::fs::create_dir_all(&repo).unwrap();

        let git = |args: &[&str]| {
            let out = Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {:?} failed", args);
        };

        git(&["init", "-b", "main"]);
        let a = repo.join("a.rs");
        let b = repo.join("b.rs");
        let c = repo.join("c.rs");
        std::fs::write(&a, "fn a() {}\n").unwrap();
        std::fs::write(&b, "fn b() {}\n").unwrap();
        std::fs::write(&c, "fn c() {}\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "init"]);

        // Branch `main`: tag a.rs and b.rs
        let scope_main = resolve_scope("git_branch", &repo);
        assert_eq!(scope_main.label, "main");
        assert!(scope_main.id.ends_with(":main"));

        let mut store = GrappleStore::load(scope_main.clone(), Some(save_dir.clone()));
        assert!(store.toggle(&a, Some((1, 0))));
        assert!(store.toggle(&b, Some((2, 3))));
        assert_eq!(store.tags.len(), 2);

        // Cycle wraps around
        assert_eq!(
            store.cycle(true, Some(&a)).unwrap().path,
            std::fs::canonicalize(&b).unwrap()
        );
        assert_eq!(
            store.cycle(true, Some(&b)).unwrap().path,
            std::fs::canonicalize(&a).unwrap()
        );
        assert_eq!(
            store.cycle(false, Some(&a)).unwrap().path,
            std::fs::canonicalize(&b).unwrap()
        );

        // Reorder b above a
        assert_eq!(store.move_tag(1, -1), Some(0));
        assert_eq!(store.tags[0].path, std::fs::canonicalize(&b).unwrap());

        // Switch to a new branch `feature` -> isolated empty quick list!
        git(&["checkout", "-b", "feature"]);
        let scope_feat = resolve_scope("git_branch", &repo);
        assert_eq!(scope_feat.label, "feature");
        assert!(scope_feat.id.ends_with(":feature"));

        let mut feat_store = GrappleStore::load(scope_feat.clone(), Some(save_dir.clone()));
        assert!(feat_store.tags.is_empty());
        assert!(feat_store.toggle(&c, Some((1, 0))));
        assert_eq!(feat_store.tags.len(), 1);

        // Switch back to `main` -> original reordered list [b, a] is restored from disk!
        git(&["checkout", "main"]);
        let reloaded_main =
            GrappleStore::load(resolve_scope("git_branch", &repo), Some(save_dir.clone()));
        assert_eq!(reloaded_main.tags.len(), 2);
        assert_eq!(
            reloaded_main.tags[0].path,
            std::fs::canonicalize(&b).unwrap()
        );
        assert_eq!(
            reloaded_main.tags[1].path,
            std::fs::canonicalize(&a).unwrap()
        );
    }
}
