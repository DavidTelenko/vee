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
