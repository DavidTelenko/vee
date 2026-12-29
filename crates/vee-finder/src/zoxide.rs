use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

use crate::PickerItem;

/// A single directory entry reported by `zoxide query --list --score`.
#[derive(Debug, Clone, PartialEq)]
pub struct ZoxideEntry {
    pub path: PathBuf,
    pub score: f64,
}

/// Returns `true` when `path` is a regular executable file on this platform.
fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Locates the `zoxide` executable in an explicit `PATH`-style value.
pub fn find_zoxide_binary_in_path(path_os: Option<&OsStr>) -> Option<PathBuf> {
    let path_os = path_os?;
    #[cfg(windows)]
    const NAMES: &[&str] = &["zoxide.exe", "zoxide.cmd", "zoxide.bat", "zoxide"];
    #[cfg(not(windows))]
    const NAMES: &[&str] = &["zoxide"];

    for dir in std::env::split_paths(path_os) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        for name in NAMES {
            let candidate = dir.join(name);
            if is_executable_file(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Detects whether `zoxide` is installed on the current `PATH` and returns its binary path.
pub fn find_zoxide_binary() -> Option<PathBuf> {
    find_zoxide_binary_in_path(std::env::var_os("PATH").as_deref())
}

/// Returns `true` if `zoxide` is available on `PATH`.
pub fn is_zoxide_installed() -> bool {
    find_zoxide_binary().is_some()
}

/// Parses stdout from `zoxide query --list --score` (`<score> <path>` per line).
pub fn parse_zoxide_list(output: &str) -> Vec<ZoxideEntry> {
    let mut entries = Vec::new();
    for raw_line in output.lines() {
        let line = raw_line.trim_end_matches('\r').trim_start();
        if line.is_empty() {
            continue;
        }
        let Some(ws_idx) = line.find(|c: char| c.is_ascii_whitespace()) else {
            continue;
        };
        let score_str = &line[..ws_idx];
        let path_str = line[ws_idx..].trim_start();
        if path_str.is_empty() {
            continue;
        }
        let Ok(score) = score_str.parse::<f64>() else {
            continue;
        };
        if !score.is_finite() {
            continue;
        }
        entries.push(ZoxideEntry {
            path: PathBuf::from(path_str),
            score,
        });
    }
    entries
}

/// Runs `zoxide query --list --score` and returns all recorded directories in score order.
pub fn query_zoxide_entries(zoxide_bin: &Path) -> Result<Vec<ZoxideEntry>> {
    let output = Command::new(zoxide_bin)
        .args(["query", "--list", "--score"])
        .output()
        .with_context(|| format!("failed to execute {}", zoxide_bin.display()))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        if stderr.is_empty() {
            anyhow::bail!("zoxide exited with status {}", output.status);
        }
        anyhow::bail!("{stderr}");
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    Ok(parse_zoxide_list(&stdout))
}

/// Best-effort asynchronous `zoxide add -- <dir>` so jumping via `vee` (including `:cd`
/// and `<leader>sz`) bumps the directory's frecency score in zoxide's database.
pub fn record_zoxide_visit(zoxide_bin: PathBuf, dir: PathBuf) {
    let spawn_res = std::thread::Builder::new()
        .name("vee-zoxide-add".into())
        .spawn(move || {
            match Command::new(&zoxide_bin)
                .arg("add")
                .arg("--")
                .arg(&dir)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
            {
                Ok(status) if status.success() => {}
                Ok(status) => {
                    tracing::warn!(
                        target: "vee_finder::zoxide",
                        bin = %zoxide_bin.display(),
                        dir = %dir.display(),
                        code = ?status.code(),
                        "zoxide add exited with non-zero status"
                    );
                }
                Err(error) => {
                    tracing::warn!(
                        target: "vee_finder::zoxide",
                        bin = %zoxide_bin.display(),
                        dir = %dir.display(),
                        %error,
                        "failed to spawn zoxide add"
                    );
                }
            }
        });
    if let Err(error) = spawn_res {
        tracing::warn!(
            target: "vee_finder::zoxide",
            %error,
            "failed to spawn background thread for zoxide add"
        );
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn format_zoxide_display(path: &Path, home: Option<&Path>) -> String {
    if let Some(h) = home {
        if path == h {
            return "~".to_string();
        }
        if let Ok(rel) = path.strip_prefix(h) {
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if !rel_str.is_empty() {
                return format!("~/{rel_str}");
            }
        }
    }
    path.to_string_lossy().replace('\\', "/")
}

fn zoxide_frecency_badge(score: f64) -> Option<(char, i32)> {
    let rounded = score.round() as i32;
    if rounded <= 0 {
        return None;
    }
    let emoji = if score >= 500.0 {
        '🔥'
    } else if score >= 100.0 {
        '⭐'
    } else if score >= 10.0 {
        '✨'
    } else {
        '•'
    };
    Some((emoji, rounded))
}

/// Converts zoxide entries into `PickerItem`s ready for fuzzy finding.
pub fn zoxide_entries_to_picker_items(entries: &[ZoxideEntry]) -> Vec<PickerItem> {
    let home = home_dir();
    entries
        .iter()
        .map(|entry| PickerItem {
            display: format_zoxide_display(&entry.path, home.as_deref()),
            path: Some(entry.path.clone()),
            relative_path: None,
            line: None,
            col: None,
            line_content: None,
            match_ranges: Vec::new(),
            buffer_id: None,
            preview_override: None,
            git_status: None,
            frecency: zoxide_frecency_badge(entry.score),
            is_binary: false,
        })
        .collect()
}

fn subsequence_score(hay: &str, needle: &[char]) -> Option<i64> {
    let mut ni = 0usize;
    let mut score = 0i64;
    let mut consecutive = 0i64;
    let mut prev_sep = true;
    for ch in hay.chars() {
        if ni < needle.len() && ch == needle[ni] {
            ni += 1;
            consecutive += 1;
            score += 10 + consecutive * 5;
            if prev_sep {
                // Strong word/path-segment boundary bonus (e.g. matching `/vee` or `/projects`)
                score += 12;
            }
        } else {
            consecutive = 0;
        }
        prev_sep = matches!(ch, '/' | '\\' | '-' | '_' | ' ' | '.');
    }
    if ni == needle.len() {
        Some(score)
    } else {
        None
    }
}

/// Multi-token fuzzy filter for Zoxide directory entries with basename and frecency bias.
///
/// Each whitespace-separated query token must subsequence-match either the abbreviated display
/// path or the full on-disk path (case-insensitively). Empty queries preserve zoxide's
/// native descending frecency ordering.
pub fn filter_zoxide_items(items: &[PickerItem], query: &str) -> Vec<PickerItem> {
    let tokens: Vec<Vec<char>> = query
        .split_whitespace()
        .map(|t| t.to_lowercase().chars().collect())
        .collect();
    if tokens.is_empty() {
        return items.to_vec();
    }

    let mut scored: Vec<(i64, usize, PickerItem)> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| {
            let disp_lower = item.display.to_lowercase();
            let full_lower = item
                .path
                .as_ref()
                .map(|p| p.to_string_lossy().replace('\\', "/").to_lowercase());
            let base_lower = item
                .path
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_lowercase());

            let mut total = 0i64;
            for tok in &tokens {
                let disp_s = subsequence_score(&disp_lower, tok);
                let full_s = full_lower
                    .as_deref()
                    .and_then(|f| subsequence_score(f, tok));
                let best = match (disp_s, full_s) {
                    (Some(a), Some(b)) => a.max(b),
                    (Some(a), None) => a,
                    (None, Some(b)) => b,
                    (None, None) => return None,
                };
                total += best;
                if let Some(base) = base_lower.as_deref()
                    && let Some(bs) = subsequence_score(base, tok)
                {
                    total += bs;
                }
            }

            // Mild length penalty + logarithmic zoxide frecency bonus so popular dirs win ties.
            let frec_bonus = item
                .frecency
                .map(|(_, s)| ((s.max(1) as f64).ln() * 6.0) as i64)
                .unwrap_or(0);
            let final_score = total + frec_bonus - (disp_lower.len() as i64 / 2);
            Some((final_score, idx, item.clone()))
        })
        .collect();

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, item)| item).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parses_zoxide_list_including_spaces_and_crlf() {
        let raw = "2746.0 /home/david/.configs\r\n  412.5 /home/david/My Projects/vee editor\n\ninvalid_line\n  12.0 /tmp/work\n";
        let entries = parse_zoxide_list(raw);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].path, PathBuf::from("/home/david/.configs"));
        assert!((entries[0].score - 2746.0).abs() < 1e-6);
        assert_eq!(
            entries[1].path,
            PathBuf::from("/home/david/My Projects/vee editor")
        );
        assert!((entries[1].score - 412.5).abs() < 1e-6);
        assert_eq!(entries[2].path, PathBuf::from("/tmp/work"));
    }

    #[test]
    fn detects_zoxide_binary_in_custom_path() {
        let dir = tempdir().unwrap();
        assert!(find_zoxide_binary_in_path(Some(dir.path().as_os_str())).is_none());

        #[cfg(windows)]
        let bin = dir.path().join("zoxide.exe");
        #[cfg(not(windows))]
        let bin = dir.path().join("zoxide");

        std::fs::write(&bin, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            // Non-executable file must NOT be detected on Unix.
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(find_zoxide_binary_in_path(Some(dir.path().as_os_str())).is_none());
            // Making it executable makes detection succeed.
            std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(
            find_zoxide_binary_in_path(Some(dir.path().as_os_str())),
            Some(bin)
        );
    }

    #[test]
    fn filters_zoxide_items_with_multi_token_and_frecency_bias() {
        let entries = vec![
            ZoxideEntry {
                path: PathBuf::from("/work/personal/vee"),
                score: 412.0,
            },
            ZoxideEntry {
                path: PathBuf::from("/work/archive/vee"),
                score: 10.0,
            },
            ZoxideEntry {
                path: PathBuf::from("/work/docs/notes"),
                score: 900.0,
            },
        ];
        let items = zoxide_entries_to_picker_items(&entries);

        // Empty query preserves original zoxide score order.
        let empty = filter_zoxide_items(&items, "");
        assert_eq!(empty.len(), 3);
        assert_eq!(empty[0].path, Some(PathBuf::from("/work/personal/vee")));

        // Multi-token query matches across path segments.
        let multi = filter_zoxide_items(&items, "pers vee");
        assert_eq!(multi.len(), 1);
        assert_eq!(multi[0].path, Some(PathBuf::from("/work/personal/vee")));

        // Single token "vee" ranks higher-frecency personal/vee above archive/vee.
        let tied = filter_zoxide_items(&items, "vee");
        assert_eq!(tied.len(), 2);
        assert_eq!(tied[0].path, Some(PathBuf::from("/work/personal/vee")));
    }
}
