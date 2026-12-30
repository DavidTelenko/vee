use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vee_lsp::normalize_root_dir;

use super::home_dir;
use super::nvim_lsp_registry::BUILTIN_LSP_ROOTS;

/// Single entry in a user-configured LSP server's `root_markers` list, matching Neovim 0.11+
/// `vim.fs.root` semantics:
/// - `Single("foo")` searches upward for `"foo"`.
/// - `Group(["a", "b"])` searches upward for the closest ancestor containing *any* marker in the
///   group (equal priority within a tier).
///
/// Entries in `root_markers` are evaluated in order: tier 1 is searched all the way up before
/// falling back to tier 2, matching Neovim's `vim.fs.root(path, { tier1, tier2, { '.git' } })`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RootMarkerEntry {
    Single(String),
    Group(Vec<String>),
}

impl RootMarkerEntry {
    pub fn single(marker: impl Into<String>) -> Self {
        Self::Single(marker.into())
    }

    pub fn group<I, S>(markers: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::Group(markers.into_iter().map(Into::into).collect())
    }

    fn matches_dir(&self, dir: &Path) -> bool {
        match self {
            Self::Single(m) => marker_exists_in_dir(dir, m),
            Self::Group(ms) => ms.iter().any(|m| marker_exists_in_dir(dir, m)),
        }
    }
}

/// Content predicate evaluated against a candidate marker file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileContentCheck {
    /// File text contains ANY of the substrings.
    ContainsAny(&'static [&'static str]),
    /// File text contains ALL of the substrings.
    ContainsAll(&'static [&'static str]),
    /// File contains a trimmed line equal to `[<section>]` or starting with `[<section>.`.
    TomlSection(&'static str),
    /// First non-blank, non-`#`-comment line (with ASCII whitespace stripped) starts with prefix.
    FirstCodeLinePrefix(&'static str),
}

impl FileContentCheck {
    fn matches_file(self, path: &Path) -> bool {
        let Ok(content) = std::fs::read_to_string(path) else {
            return false;
        };
        match self {
            Self::ContainsAny(needles) => needles.iter().any(|n| content.contains(n)),
            Self::ContainsAll(needles) => needles.iter().all(|n| content.contains(n)),
            Self::TomlSection(section) => content.lines().any(|line| {
                let trimmed = line.trim();
                let Some(rest) = trimmed.strip_prefix('[') else {
                    return false;
                };
                let Some(after) = rest.strip_prefix(section) else {
                    return false;
                };
                after == "]" || after.starts_with('.')
            }),
            Self::FirstCodeLinePrefix(prefix) => {
                for line in content.lines() {
                    let trimmed = line.trim();
                    if trimmed.is_empty() || trimmed.starts_with('#') {
                        continue;
                    }
                    let compact: String = trimmed
                        .chars()
                        .filter(|c| !c.is_ascii_whitespace())
                        .collect();
                    return compact.starts_with(prefix);
                }
                false
            }
        }
    }
}

/// Static declarative marker tier used in the built-in `nvim-lspconfig` root registry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaticMarker {
    /// Exact filename, relative subpath, trailing-`/` dir, or `*`/`?` glob; nearest ancestor wins.
    S(&'static str),
    /// Equal-priority group of filenames/subpaths/globs; nearest ancestor matching ANY wins.
    G(&'static [&'static str]),
    /// Nearest ancestor containing any of `files` whose content satisfies `check`.
    FileContent {
        files: &'static [&'static str],
        check: FileContentCheck,
    },
    /// Equal-priority tier combining filename/glob markers AND content-checked files;
    /// nearest ancestor matching ANY wins.
    AnyOf {
        names: &'static [&'static str],
        content: &'static [(&'static [&'static str], FileContentCheck)],
    },
    /// Outermost ancestor (up to `max_levels`, `None` = unbounded) matching `marker`
    /// (optionally gated by `content`).
    Outermost {
        marker: &'static str,
        content: Option<FileContentCheck>,
        max_levels: Option<usize>,
    },
    /// Matches when the normalized path contains `segment` (e.g. `"/lean/library"`),
    /// returning the path prefix up to and including `segment`.
    PathSegment(&'static str),
}

impl StaticMarker {
    fn resolve(&self, abs_file: &Path, start_dir: &Path) -> Option<PathBuf> {
        match *self {
            Self::S(m) => {
                for dir in start_dir.ancestors() {
                    if marker_exists_in_dir(dir, m) {
                        return Some(normalize_root_dir(dir));
                    }
                }
                None
            }
            Self::G(ms) => {
                for dir in start_dir.ancestors() {
                    if ms.iter().any(|m| marker_exists_in_dir(dir, m)) {
                        return Some(normalize_root_dir(dir));
                    }
                }
                None
            }
            Self::FileContent { files, check } => {
                for dir in start_dir.ancestors() {
                    if dir_matches_content(dir, files, check) {
                        return Some(normalize_root_dir(dir));
                    }
                }
                None
            }
            Self::AnyOf { names, content } => {
                for dir in start_dir.ancestors() {
                    if names.iter().any(|m| marker_exists_in_dir(dir, m))
                        || content
                            .iter()
                            .any(|(files, check)| dir_matches_content(dir, files, *check))
                    {
                        return Some(normalize_root_dir(dir));
                    }
                }
                None
            }
            Self::Outermost {
                marker,
                content,
                max_levels,
            } => {
                let mut found = None;
                let mut count = 0usize;
                for dir in start_dir.ancestors() {
                    let matched = match content {
                        Some(check) => dir_matches_content(dir, &[marker], check),
                        None => marker_exists_in_dir(dir, marker),
                    };
                    if matched {
                        found = Some(normalize_root_dir(dir));
                        count += 1;
                        if max_levels.is_some_and(|limit| count >= limit) {
                            break;
                        }
                    }
                }
                found
            }
            Self::PathSegment(segment) => {
                let normalized = abs_file.to_string_lossy().replace('\\', "/");
                let idx = normalized.find(segment)?;
                let prefix = &normalized[..idx + segment.len()];
                Some(normalize_root_dir(Path::new(prefix)))
            }
        }
    }
}

/// Optional path-level gate evaluated before marker search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathGate {
    /// Buffer's parent directory (normalized with `/`) must end with one of these suffixes.
    ParentSuffix(&'static [&'static str]),
    /// Either parent directory ends with one of `parent_suffixes`, or full file path ends with
    /// one of `path_suffixes`.
    ParentOrPathSuffix {
        parent_suffixes: &'static [&'static str],
        path_suffixes: &'static [&'static str],
    },
    /// Buffer's normalized full file path must end with one of these suffixes.
    FileSuffix(&'static [&'static str]),
}

impl PathGate {
    fn matches(self, abs_file: &Path, start_dir: &Path) -> bool {
        let norm_parent = start_dir.to_string_lossy().replace('\\', "/");
        let norm_file = abs_file.to_string_lossy().replace('\\', "/");
        match self {
            Self::ParentSuffix(suffixes) => suffixes.iter().any(|s| norm_parent.ends_with(s)),
            Self::ParentOrPathSuffix {
                parent_suffixes,
                path_suffixes,
            } => {
                parent_suffixes.iter().any(|s| norm_parent.ends_with(s))
                    || path_suffixes.iter().any(|s| norm_file.ends_with(s))
            }
            Self::FileSuffix(suffixes) => suffixes.iter().any(|s| norm_file.ends_with(s)),
        }
    }
}

/// Exclusion or relative-precedence check against competing project ecosystems.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootExclusion {
    /// Abort attachment if ANY of these markers exists in any ancestor directory.
    AnyAncestor(&'static [&'static str]),
    /// Abort attachment if any `strict` marker is strictly closer than the resolved root
    /// (or root is `None`), OR any `non_strict` marker is closer-or-equal to the resolved root.
    CloserThanRoot {
        strict: &'static [&'static str],
        non_strict: &'static [&'static str],
    },
    /// Attach ONLY if a `strict` marker is strictly closer than all `competitors`,
    /// OR a `non_strict` marker is closer-or-equal to all `competitors`.
    RequireCloserThan {
        strict: &'static [&'static str],
        non_strict: &'static [&'static str],
        competitors: &'static [&'static str],
    },
}

/// Requires at least one matching config file (or content-checked file) between `start_dir`
/// and the resolved project root (inclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InRootGate {
    pub names: &'static [&'static str],
    pub content: &'static [(&'static [&'static str], FileContentCheck)],
}

impl InRootGate {
    fn matches(self, start_dir: &Path, stop_inclusive: &Path) -> bool {
        for dir in start_dir.ancestors() {
            if self.names.iter().any(|m| marker_exists_in_dir(dir, m))
                || self
                    .content
                    .iter()
                    .any(|(files, check)| dir_matches_content(dir, files, *check))
            {
                return true;
            }
            if dir == stop_inclusive {
                break;
            }
        }
        false
    }
}

/// Optional post-processing applied to a matched root directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RootPostProcess {
    #[default]
    None,
    /// Expand an anchored match upward to an enclosing marker if present (else keep anchor).
    ExpandToMarker(&'static str),
    /// Prefer `workspace_root` when the matched root is a descendant of `workspace_root`.
    PreferWorkspaceIfDescendant,
}

/// Fallback when no marker matches and `require_root_markers` is `false`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RootFallback {
    /// Use `workspace_root` if the buffer is inside it, else the buffer's parent directory.
    #[default]
    Workspace,
    /// Always use the buffer's parent directory.
    FileDir,
    /// Use the user's home directory (falling back to `Workspace` if unavailable).
    HomeDir,
}

/// Built-in Neovim `nvim-lspconfig` root specification for a single language server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinLspRootSpec {
    pub name: &'static str,
    /// Unambiguous standalone executable basenames (from `nvim-lspconfig` and Mason).
    pub bins: &'static [&'static str],
    /// Optional generic runtime launcher match `(launcher_bins, arg_substring_hint)`
    /// (e.g. `(&["dart"], "language-server")`, `(&["dotnet"], "FSharpLanguageServer.dll")`).
    pub launcher: Option<(&'static [&'static str], &'static str)>,
    /// Filetypes declared in `nvim-lspconfig` (used to disambiguate shared binaries).
    pub filetypes: &'static [&'static str],
    pub markers: &'static [StaticMarker],
    pub path_gate: Option<PathGate>,
    pub exclusion: Option<RootExclusion>,
    pub in_root_gate: Option<InRootGate>,
    pub post_process: RootPostProcess,
    pub fallback: RootFallback,
    pub workspace_required: bool,
}

/// Concrete root resolver attached to a [`super::ResolvedLspServer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootResolver {
    /// Inherit the full built-in `nvim-lspconfig` specification (zero allocation).
    Builtin(&'static BuiltinLspRootSpec),
    /// User-configured or default fallback marker list (Neovim `vim.fs.root` tiered search).
    Custom(Vec<RootMarkerEntry>),
}

/// Strips Windows executable extensions (`.exe`, `.cmd`, `.bat`, `.ps1`) and lowercases for lookup.
fn normalize_bin_name(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(raw);
    let lower = base.to_ascii_lowercase();
    for ext in [".exe", ".cmd", ".bat", ".ps1"] {
        if let Some(stripped) = lower.strip_suffix(ext) {
            return stripped.to_string();
        }
    }
    lower
}

fn normalize_server_key(raw: &str) -> String {
    raw.trim().to_ascii_lowercase().replace('-', "_")
}

fn spec_matches_lang(spec: &BuiltinLspRootSpec, lang: &str) -> bool {
    let norm_lang = vee_core::language::normalize_language_id(lang);
    spec.filetypes.iter().any(|ft| {
        ft.eq_ignore_ascii_case(lang) || vee_core::language::normalize_language_id(ft) == norm_lang
    })
}

/// Looks up the built-in Neovim `nvim-lspconfig` root specification by:
/// 1. Explicit `server_name` (exact case-insensitive, then `-`/`_` normalized),
/// 2. Generic runtime `launcher` binary + `args` hint,
/// 3. Unambiguous executable basename (disambiguating shared binaries via `lang` / `filetypes`).
///
/// Unknown binaries return `None` rather than guessing from language name alone.
pub fn lookup_builtin_lsp_root(
    server_name: Option<&str>,
    binary_name: &str,
    args: &[String],
    lang: Option<&str>,
) -> Option<&'static BuiltinLspRootSpec> {
    if let Some(name) = server_name {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            if let Some(spec) = BUILTIN_LSP_ROOTS
                .iter()
                .find(|s| s.name.eq_ignore_ascii_case(trimmed))
            {
                return Some(spec);
            }
            let normalized = normalize_server_key(trimmed);
            if let Some(spec) = BUILTIN_LSP_ROOTS
                .iter()
                .find(|s| normalize_server_key(s.name) == normalized)
            {
                return Some(spec);
            }
        }
    }

    let bin = normalize_bin_name(binary_name);
    if bin.is_empty() {
        return None;
    }

    // Launcher + argument hint match (e.g. `dart language-server`, `dotnet FSharpLanguageServer.dll`)
    if !args.is_empty() {
        for spec in BUILTIN_LSP_ROOTS {
            if let Some((launcher_bins, hint)) = spec.launcher
                && launcher_bins.iter().any(|b| b.eq_ignore_ascii_case(&bin))
            {
                let hint_lower = hint.to_ascii_lowercase();
                if args
                    .iter()
                    .any(|a| a.to_ascii_lowercase().contains(&hint_lower))
                {
                    return Some(spec);
                }
            }
        }
    }

    // Unambiguous executable basename match (disambiguate shared binaries by `lang`)
    let mut first_match: Option<&'static BuiltinLspRootSpec> = None;
    for spec in BUILTIN_LSP_ROOTS {
        if spec.bins.iter().any(|b| b.eq_ignore_ascii_case(&bin)) {
            if let Some(l) = lang
                && spec_matches_lang(spec, l)
            {
                return Some(spec);
            }
            if first_match.is_none() {
                first_match = Some(spec);
            }
        }
    }

    first_match
}

/// Resolves the concrete `root_dir` for a buffer file path according to `resolver` and
/// `require_root_markers`.
///
/// Returns `None` when the server should *not* attach to this buffer (e.g. `require_root_markers`
/// is `true` and no marker matched, a path/in-root config gate did not pass, or an exclusion rule
/// rejected the buffer).
pub fn resolve_root_dir(
    file_path: &Path,
    workspace_root: &Path,
    resolver: &RootResolver,
    require_root_markers: bool,
) -> Option<PathBuf> {
    let abs_file = if file_path.is_absolute() {
        file_path.to_path_buf()
    } else {
        workspace_root.join(file_path)
    };
    let start_dir = abs_file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(workspace_root);
    let start_dir = normalize_root_dir(start_dir);
    let norm_workspace = normalize_root_dir(workspace_root);

    let workspace_fallback = || -> PathBuf {
        if start_dir.starts_with(&norm_workspace) {
            norm_workspace.clone()
        } else {
            start_dir.clone()
        }
    };

    match resolver {
        RootResolver::Custom(markers) => {
            if let Some(found) = find_root_with_markers(&start_dir, markers) {
                Some(found)
            } else if require_root_markers {
                None
            } else {
                Some(workspace_fallback())
            }
        }
        RootResolver::Builtin(spec) => {
            // 1. Optional path gate
            if let Some(gate) = spec.path_gate
                && !gate.matches(&abs_file, &start_dir)
            {
                return None;
            }

            // 2. Pre-search exclusion checks
            if let Some(excl) = spec.exclusion {
                match excl {
                    RootExclusion::AnyAncestor(markers) => {
                        if find_first_any_marker(&start_dir, markers).is_some() {
                            return None;
                        }
                    }
                    RootExclusion::RequireCloserThan {
                        strict,
                        non_strict,
                        competitors,
                    } => {
                        let strict_root = find_first_any_marker(&start_dir, strict);
                        let non_strict_root = find_first_any_marker(&start_dir, non_strict);
                        let comp_root = find_first_any_marker(&start_dir, competitors);
                        let strict_wins = strict_root.as_ref().is_some_and(|s| {
                            comp_root
                                .as_ref()
                                .is_none_or(|c| path_depth(s) > path_depth(c))
                        });
                        let non_strict_wins = non_strict_root.as_ref().is_some_and(|ns| {
                            comp_root
                                .as_ref()
                                .is_none_or(|c| path_depth(ns) >= path_depth(c))
                        });
                        if !strict_wins && !non_strict_wins {
                            return None;
                        }
                    }
                    RootExclusion::CloserThanRoot { .. } => {}
                }
            }

            // 3. Tiered marker search (or path-gate-only server such as workflow dirs)
            let found_root = if spec.markers.is_empty() && spec.path_gate.is_some() {
                Some(start_dir.clone())
            } else {
                find_root_with_static_markers(&abs_file, &start_dir, spec.markers)
            };

            // 4. Post-search exclusion check
            if let Some(RootExclusion::CloserThanRoot { strict, non_strict }) = spec.exclusion {
                if let Some(sr) = find_first_any_marker(&start_dir, strict)
                    && found_root
                        .as_ref()
                        .is_none_or(|r| path_depth(&sr) > path_depth(r))
                {
                    return None;
                }
                if let Some(nsr) = find_first_any_marker(&start_dir, non_strict)
                    && found_root
                        .as_ref()
                        .is_none_or(|r| path_depth(&nsr) >= path_depth(r))
                {
                    return None;
                }
            }

            // 5. Post-process match or apply fallback / require_root_markers
            let resolved = match found_root {
                Some(root) => match spec.post_process {
                    RootPostProcess::None => root,
                    RootPostProcess::ExpandToMarker(marker) => {
                        find_first_any_marker(&root, &[marker]).unwrap_or(root)
                    }
                    RootPostProcess::PreferWorkspaceIfDescendant => {
                        if root.starts_with(&norm_workspace) {
                            norm_workspace.clone()
                        } else {
                            root
                        }
                    }
                },
                None if require_root_markers && spec.in_root_gate.is_none() => return None,
                None => match spec.fallback {
                    RootFallback::Workspace => workspace_fallback(),
                    RootFallback::FileDir => start_dir.clone(),
                    RootFallback::HomeDir => home_dir()
                        .map(|h| normalize_root_dir(&h))
                        .unwrap_or_else(workspace_fallback),
                },
            };

            // 6. Optional in-root config gate (e.g. biome / eslint / stylelint)
            if let Some(gate) = spec.in_root_gate
                && require_root_markers
                && !gate.matches(&start_dir, &resolved)
            {
                return None;
            }

            Some(resolved)
        }
    }
}

/// Exact Rust equivalent of Neovim's `vim.fs.root(path, markers)`.
pub fn find_root_with_markers(start_dir: &Path, markers: &[RootMarkerEntry]) -> Option<PathBuf> {
    for entry in markers {
        for dir in start_dir.ancestors() {
            if entry.matches_dir(dir) {
                return Some(normalize_root_dir(dir));
            }
        }
    }
    None
}

fn find_root_with_static_markers(
    abs_file: &Path,
    start_dir: &Path,
    markers: &[StaticMarker],
) -> Option<PathBuf> {
    for entry in markers {
        if let Some(found) = entry.resolve(abs_file, start_dir) {
            return Some(found);
        }
    }
    None
}

fn find_first_any_marker(start_dir: &Path, markers: &[&str]) -> Option<PathBuf> {
    for dir in start_dir.ancestors() {
        if markers.iter().any(|m| marker_exists_in_dir(dir, m)) {
            return Some(normalize_root_dir(dir));
        }
    }
    None
}

fn dir_matches_content(dir: &Path, files: &[&str], check: FileContentCheck) -> bool {
    files.iter().any(|name| {
        let candidate = dir.join(name);
        candidate.is_file() && check.matches_file(&candidate)
    })
}

fn path_depth(p: &Path) -> usize {
    p.components().count()
}

/// Checks whether a marker (exact filename, relative subpath, trailing-`/` directory,
/// or `*`/`?` glob pattern) exists inside `dir`.
pub fn marker_exists_in_dir(dir: &Path, marker: &str) -> bool {
    let trimmed = marker.trim();
    if trimmed.is_empty() {
        return false;
    }
    if let Some(dir_only) = trimmed.strip_suffix('/') {
        return !dir_only.is_empty() && dir.join(dir_only).is_dir();
    }
    if trimmed.contains('*') || trimmed.contains('?') {
        let (search_dir, pattern) = match trimmed.rsplit_once('/') {
            Some((sub, pat)) => (dir.join(sub), pat),
            None => (dir.to_path_buf(), trimmed),
        };
        let Ok(entries) = std::fs::read_dir(&search_dir) else {
            return false;
        };
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && glob_match(pattern, name)
            {
                return true;
            }
        }
        false
    } else {
        dir.join(trimmed).exists()
    }
}

/// Minimal `*` / `?` wildcard matcher for LSP root-marker globs (e.g. `*.sln`, `*.csproj`,
/// `*.*proj`, `.graphqlrc*`).
fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti = 0usize;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            star_ti = ti;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::EditorConfig;
    use std::collections::HashSet;
    use tempfile::tempdir;

    fn resolve_builtin(
        spec: &'static BuiltinLspRootSpec,
        file_path: &Path,
        workspace_root: &Path,
    ) -> Option<PathBuf> {
        resolve_root_dir(
            file_path,
            workspace_root,
            &RootResolver::Builtin(spec),
            spec.workspace_required,
        )
    }

    #[test]
    fn registry_invariants_hold_for_all_nvim_lspconfig_servers() {
        assert!(
            BUILTIN_LSP_ROOTS.len() >= 435,
            "expected all vendored nvim-lspconfig servers, got {}",
            BUILTIN_LSP_ROOTS.len()
        );

        let mut seen_names = HashSet::new();
        for spec in BUILTIN_LSP_ROOTS {
            assert!(!spec.name.is_empty());
            assert!(
                seen_names.insert(spec.name),
                "duplicate server name `{}`",
                spec.name
            );

            // Lookup by exact name and `-`/`_` normalized name
            assert_eq!(
                lookup_builtin_lsp_root(Some(spec.name), "", &[], None),
                Some(spec),
                "name lookup failed for `{}`",
                spec.name
            );
            let dashed = spec.name.replace('_', "-");
            assert!(
                lookup_builtin_lsp_root(Some(&dashed), "", &[], None).is_some(),
                "normalized name lookup failed for `{}`",
                spec.name
            );

            // No duplicate binaries within a single server spec
            let mut local_bins = HashSet::new();
            for &bin in spec.bins {
                assert!(
                    local_bins.insert(bin.to_ascii_lowercase()),
                    "duplicate bin `{bin}` in `{}`",
                    spec.name
                );
                let lang = spec.filetypes.first().copied();
                let found = lookup_builtin_lsp_root(None, bin, &[], lang)
                    .unwrap_or_else(|| panic!("bin lookup failed for `{bin}` (`{}`)", spec.name));
                assert_eq!(
                    (
                        found.markers,
                        found.path_gate,
                        found.exclusion,
                        found.in_root_gate,
                        found.post_process,
                        found.fallback,
                        found.workspace_required,
                    ),
                    (
                        spec.markers,
                        spec.path_gate,
                        spec.exclusion,
                        spec.in_root_gate,
                        spec.post_process,
                        spec.fallback,
                        spec.workspace_required,
                    ),
                    "bin `{bin}` resolved to incompatible spec `{}` instead of `{}`",
                    found.name,
                    spec.name
                );
            }

            // Launcher + arg hint lookup succeeds with hint and does not falsely match without args
            if let Some((launcher_bins, hint)) = spec.launcher {
                let args = vec![format!("--flag={hint}")];
                for &lb in launcher_bins {
                    let found =
                        lookup_builtin_lsp_root(None, lb, &args, None).unwrap_or_else(|| {
                            panic!(
                                "launcher lookup failed for `{lb}` + `{hint}` (`{}`)",
                                spec.name
                            )
                        });
                    assert_eq!(found.name, spec.name);
                    assert_ne!(
                        lookup_builtin_lsp_root(None, lb, &[], None).map(|s| s.name),
                        Some(spec.name),
                        "generic launcher `{lb}` must not match `{}` without arg hint",
                        spec.name
                    );
                }
            }
        }
    }

    #[test]
    fn lookup_handles_windows_extensions_mason_bins_launchers_disambiguation_and_unknowns() {
        // Windows .exe / .cmd normalization
        assert_eq!(
            lookup_builtin_lsp_root(None, "lua-language-server.exe", &[], None)
                .unwrap()
                .name,
            "lua_ls"
        );
        assert_eq!(
            lookup_builtin_lsp_root(None, "vscode-html-language-server.cmd", &[], None)
                .unwrap()
                .name,
            "html"
        );

        // Mason standalone wrapper binaries
        assert_eq!(
            lookup_builtin_lsp_root(None, "bicep-lsp", &[], None)
                .unwrap()
                .name,
            "bicep"
        );
        assert_eq!(
            lookup_builtin_lsp_root(None, "julia-lsp", &[], None)
                .unwrap()
                .name,
            "julials"
        );
        assert_eq!(
            lookup_builtin_lsp_root(None, "actions-languageserver", &[], None)
                .unwrap()
                .name,
            "gh_actions_ls"
        );

        // Runtime launcher + args matching
        assert_eq!(
            lookup_builtin_lsp_root(
                None,
                "dart",
                &["language-server".into(), "--protocol=lsp".into()],
                None
            )
            .unwrap()
            .name,
            "dartls"
        );
        assert_eq!(
            lookup_builtin_lsp_root(None, "dotnet", &["FSharpLanguageServer.dll".into()], None)
                .unwrap()
                .name,
            "fsharp_language_server"
        );
        assert_eq!(
            lookup_builtin_lsp_root(
                None,
                "racket",
                &["--lib".into(), "racket-langserver".into()],
                None
            )
            .unwrap()
            .name,
            "racket_langserver"
        );

        // Shared binary disambiguated by filetype
        assert_eq!(
            lookup_builtin_lsp_root(None, "ziggy", &[], Some("ziggy"))
                .unwrap()
                .name,
            "ziggy"
        );
        assert_eq!(
            lookup_builtin_lsp_root(None, "ziggy", &[], Some("ziggy_schema"))
                .unwrap()
                .name,
            "ziggy_schema"
        );

        // Unknown binary must NOT inherit a language-specific builtin server
        for lang in ["rust", "python", "lua", "typescript", "elixir", "odin"] {
            assert_eq!(
                lookup_builtin_lsp_root(None, "my-custom-lsp", &[], Some(lang)),
                None,
                "unknown binary should not guess builtin from lang `{lang}`"
            );
        }
    }

    #[test]
    fn root_pattern_servers_follow_strict_sequential_priority() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        // ols: `util.root_pattern('ols.json', '.git', '*.odin')`
        // Top-level `ols.json` or `.git` must beat a closer `*.odin` in a subdirectory.
        let odin_repo = root.join("odin_proj");
        let odin_sub = odin_repo.join("src/pkg");
        std::fs::create_dir_all(&odin_sub).unwrap();
        std::fs::create_dir(odin_repo.join(".git")).unwrap();
        std::fs::write(odin_sub.join("other.odin"), "").unwrap();
        let odin_file = odin_sub.join("main.odin");
        std::fs::write(&odin_file, "").unwrap();

        let ols = lookup_builtin_lsp_root(Some("ols"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(ols, &odin_file, root),
            Some(normalize_root_dir(&odin_repo))
        );

        // fsautocomplete: `*.sln` at repo root beats deeper `*.fsproj`
        let fs_repo = root.join("fs_proj");
        let fs_sub = fs_repo.join("src/App");
        std::fs::create_dir_all(&fs_sub).unwrap();
        std::fs::write(fs_repo.join("Solution.sln"), "").unwrap();
        std::fs::write(fs_sub.join("App.fsproj"), "").unwrap();
        let fs_file = fs_sub.join("Program.fs");
        std::fs::write(&fs_file, "").unwrap();

        let fsac = lookup_builtin_lsp_root(Some("fsautocomplete"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(fsac, &fs_file, root),
            Some(normalize_root_dir(&fs_repo))
        );
    }

    #[test]
    fn tiered_markers_prefer_higher_priority_tier_over_closer_lower_tier() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join(".git")).unwrap();

        let proj_a = root.join("pkg_a");
        let proj_a_sub = proj_a.join("src/nested");
        std::fs::create_dir_all(&proj_a_sub).unwrap();
        std::fs::write(proj_a.join(".luarc.json"), "{}").unwrap();
        // Deeper tier-2 marker must NOT shadow tier-1 `.luarc.json`
        std::fs::write(proj_a_sub.join(".stylua.toml"), "").unwrap();
        let file_a = proj_a_sub.join("init.lua");
        std::fs::write(&file_a, "").unwrap();

        let proj_b = root.join("pkg_b");
        std::fs::create_dir_all(&proj_b).unwrap();
        std::fs::write(proj_b.join(".luarc.json"), "{}").unwrap();
        let file_b = proj_b.join("app.lua");
        std::fs::write(&file_b, "").unwrap();

        let plain = root.join("misc/script.lua");
        std::fs::create_dir_all(plain.parent().unwrap()).unwrap();
        std::fs::write(&plain, "").unwrap();

        let lua_ls = lookup_builtin_lsp_root(Some("lua_ls"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(lua_ls, &file_a, root),
            Some(normalize_root_dir(&proj_a))
        );
        assert_eq!(
            resolve_builtin(lua_ls, &file_b, root),
            Some(normalize_root_dir(&proj_b))
        );
        assert_eq!(
            resolve_builtin(lua_ls, &plain, root),
            Some(normalize_root_dir(root))
        );
    }

    #[test]
    fn outermost_markers_cover_cargo_workspace_elixir_umbrella_and_dbt() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        // 1. Cargo workspace vs standalone crate
        let ws = root.join("ws");
        let member_src = ws.join("crates/app/src");
        std::fs::create_dir_all(&member_src).unwrap();
        std::fs::write(
            ws.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/app\"]\n",
        )
        .unwrap();
        std::fs::write(
            ws.join("crates/app/Cargo.toml"),
            "[package]\nname = \"app\"\n",
        )
        .unwrap();
        let member_rs = member_src.join("main.rs");
        std::fs::write(&member_rs, "fn main() {}\n").unwrap();

        let solo = root.join("solo");
        std::fs::create_dir_all(solo.join("src")).unwrap();
        std::fs::write(solo.join("Cargo.toml"), "[package]\nname = \"solo\"\n").unwrap();
        let solo_rs = solo.join("src/lib.rs");
        std::fs::write(&solo_rs, "").unwrap();

        let ra = lookup_builtin_lsp_root(Some("rust_analyzer"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(ra, &member_rs, root),
            Some(normalize_root_dir(&ws))
        );
        assert_eq!(
            resolve_builtin(ra, &solo_rs, root),
            Some(normalize_root_dir(&solo))
        );

        // 2. Elixir umbrella (up to 2 mix.exs levels)
        let umb = root.join("umb");
        let umb_lib = umb.join("apps/web/lib");
        std::fs::create_dir_all(&umb_lib).unwrap();
        std::fs::write(umb.join("mix.exs"), "").unwrap();
        std::fs::write(umb.join("apps/web/mix.exs"), "").unwrap();
        let ex_file = umb_lib.join("web.ex");
        std::fs::write(&ex_file, "").unwrap();

        let elixir = lookup_builtin_lsp_root(Some("elixirls"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(elixir, &ex_file, root),
            Some(normalize_root_dir(&umb))
        );

        // 3. dbt (unbounded outermost `dbt_project.yml`, required)
        let dbt_top = root.join("analytics");
        let dbt_mid = dbt_top.join("sub");
        let dbt_leaf = dbt_mid.join("models/marts");
        std::fs::create_dir_all(&dbt_leaf).unwrap();
        std::fs::write(dbt_top.join("dbt_project.yml"), "name: top\n").unwrap();
        std::fs::write(dbt_mid.join("dbt_project.yml"), "name: mid\n").unwrap();
        std::fs::write(dbt_leaf.join("dbt_project.yml"), "name: leaf\n").unwrap();
        let dbt_sql = dbt_leaf.join("orders.sql");
        std::fs::write(&dbt_sql, "select 1").unwrap();

        let dbt = lookup_builtin_lsp_root(Some("dbt"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(dbt, &dbt_sql, root),
            Some(normalize_root_dir(&dbt_top))
        );
        let non_dbt = root.join("plain.sql");
        std::fs::write(&non_dbt, "select 1").unwrap();
        assert_eq!(resolve_builtin(dbt, &non_dbt, root), None);
    }

    #[test]
    fn content_predicate_meson_and_ox_and_tailwind_rules() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        // 1. mesonlsp / vala_ls / muon: only `meson.build` starting with `project(`
        let meson_root = root.join("meson_app");
        let meson_sub = meson_root.join("src");
        std::fs::create_dir_all(&meson_sub).unwrap();
        std::fs::write(
            meson_root.join("meson.build"),
            "# license header\n\n  project('demo', 'vala')\n",
        )
        .unwrap();
        std::fs::write(
            meson_sub.join("meson.build"),
            "# subdir\nexecutable('demo', 'main.vala')\n",
        )
        .unwrap();
        let vala_file = meson_sub.join("main.vala");
        std::fs::write(&vala_file, "").unwrap();

        for server in ["mesonlsp", "vala_ls", "muon"] {
            let spec = lookup_builtin_lsp_root(Some(server), "", &[], None).unwrap();
            assert_eq!(
                resolve_builtin(spec, &vala_file, root),
                Some(normalize_root_dir(&meson_root)),
                "{server} should skip subproject meson.build without project("
            );
        }

        // 2. oxlint / oxfmt via vite.config.ts (ContainsAll) and package.json5 (ContainsAny)
        let vp_app = root.join("vp_app");
        std::fs::create_dir_all(vp_app.join("src")).unwrap();
        std::fs::write(
            vp_app.join("vite.config.ts"),
            "import { defineConfig } from 'vite-plus';\nexport default defineConfig({ lint: {}, fmt: {} });\n",
        )
        .unwrap();
        let vp_ts = vp_app.join("src/index.ts");
        std::fs::write(&vp_ts, "").unwrap();

        let oxlint = lookup_builtin_lsp_root(Some("oxlint"), "", &[], None).unwrap();
        let oxfmt = lookup_builtin_lsp_root(Some("oxfmt"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(oxlint, &vp_ts, root),
            Some(normalize_root_dir(&vp_app))
        );
        assert_eq!(
            resolve_builtin(oxfmt, &vp_ts, root),
            Some(normalize_root_dir(&vp_app))
        );

        // 3. tailwindcss via package.json5
        let tw_app = root.join("tw_app");
        std::fs::create_dir_all(tw_app.join("src")).unwrap();
        std::fs::write(
            tw_app.join("package.json5"),
            "{ dependencies: { tailwindcss: '^4' } }",
        )
        .unwrap();
        let tw_css = tw_app.join("src/app.css");
        std::fs::write(&tw_css, "").unwrap();

        let tw = lookup_builtin_lsp_root(Some("tailwindcss"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(tw, &tw_css, root),
            Some(normalize_root_dir(&tw_app))
        );
    }

    #[test]
    fn exclusions_and_in_root_gates_cover_node_deno_biome_eslint_stylelint() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join(".git")).unwrap();

        let node_app = root.join("apps/node_app");
        std::fs::create_dir_all(node_app.join("src")).unwrap();
        std::fs::write(node_app.join("package-lock.json"), "{}").unwrap();
        let node_ts = node_app.join("src/index.ts");
        std::fs::write(&node_ts, "").unwrap();

        let deno_app = root.join("apps/deno_app");
        std::fs::create_dir_all(&deno_app).unwrap();
        std::fs::write(deno_app.join("deno.json"), "{}").unwrap();
        let deno_ts = deno_app.join("main.ts");
        std::fs::write(&deno_ts, "").unwrap();

        let ts_ls = lookup_builtin_lsp_root(Some("ts_ls"), "", &[], None).unwrap();
        let tsrs = lookup_builtin_lsp_root(None, "tsrs", &[], None).unwrap();
        let deno = lookup_builtin_lsp_root(Some("denols"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(ts_ls, &node_ts, root),
            Some(normalize_root_dir(&node_app))
        );
        assert_eq!(
            resolve_builtin(tsrs, &node_ts, root),
            Some(normalize_root_dir(&node_app))
        );
        assert_eq!(resolve_builtin(deno, &node_ts, root), None);
        assert_eq!(resolve_builtin(ts_ls, &deno_ts, root), None);
        assert_eq!(resolve_builtin(tsrs, &deno_ts, root), None);
        assert_eq!(
            resolve_builtin(deno, &deno_ts, root),
            Some(normalize_root_dir(&deno_app))
        );

        // Biome checks `biomejs` in package.json / package.json5 or biome config files
        let biome = lookup_builtin_lsp_root(Some("biome"), "", &[], None).unwrap();
        assert_eq!(resolve_builtin(biome, &node_ts, root), None);
        std::fs::write(
            node_app.join("package.json5"),
            "{ devDependencies: { '@biomejs/biome': '1.9' } }",
        )
        .unwrap();
        assert_eq!(
            resolve_builtin(biome, &node_ts, root),
            Some(normalize_root_dir(&node_app))
        );

        // Stylelint requires stylelint config (or stylelintConfig in package.json) and excludes Deno
        let stylelint = lookup_builtin_lsp_root(Some("stylelint_lsp"), "", &[], None).unwrap();
        assert_eq!(resolve_builtin(stylelint, &node_ts, root), None);
        std::fs::write(node_app.join(".stylelintrc.json"), "{}").unwrap();
        assert_eq!(
            resolve_builtin(stylelint, &node_ts, root),
            Some(normalize_root_dir(&node_app))
        );
        assert_eq!(resolve_builtin(stylelint, &deno_ts, root), None);

        // ESLint requires config file unless user overrides `require_root_markers = false`
        let eslint = lookup_builtin_lsp_root(Some("eslint"), "", &[], None).unwrap();
        assert_eq!(resolve_builtin(eslint, &node_ts, root), None);
        assert_eq!(
            resolve_root_dir(&node_ts, root, &RootResolver::Builtin(eslint), false),
            Some(normalize_root_dir(&node_app))
        );
    }

    #[test]
    fn path_gates_path_segments_post_process_and_fallbacks() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        // 1. gh_actions_ls & zizmor path gates + `.github/` directory marker
        let wf_dir = root.join(".github/workflows");
        std::fs::create_dir_all(&wf_dir).unwrap();
        let ci_yml = wf_dir.join("ci.yml");
        std::fs::write(&ci_yml, "").unwrap();
        let dependabot = root.join(".github/dependabot.yml");
        std::fs::write(&dependabot, "").unwrap();
        let plain_yml = root.join("config.yml");
        std::fs::write(&plain_yml, "").unwrap();

        let gha = lookup_builtin_lsp_root(Some("gh_actions_ls"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(gha, &ci_yml, root),
            Some(normalize_root_dir(&wf_dir))
        );
        assert_eq!(resolve_builtin(gha, &plain_yml, root), None);

        let zizmor = lookup_builtin_lsp_root(Some("zizmor"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(zizmor, &ci_yml, root),
            Some(normalize_root_dir(root))
        );
        assert_eq!(
            resolve_builtin(zizmor, &dependabot, root),
            Some(normalize_root_dir(root))
        );
        assert_eq!(resolve_builtin(zizmor, &plain_yml, root), None);

        // 2. elmls rejects unrelated .json files, accepts .elm and elm.json
        let elm_app = root.join("elm_app");
        std::fs::create_dir_all(elm_app.join("src")).unwrap();
        std::fs::write(elm_app.join("elm.json"), "{}").unwrap();
        let elm_file = elm_app.join("src/Main.elm");
        let other_json = elm_app.join("other.json");
        std::fs::write(&elm_file, "").unwrap();
        std::fs::write(&other_json, "{}").unwrap();

        let elmls = lookup_builtin_lsp_root(Some("elmls"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(elmls, &elm_file, root),
            Some(normalize_root_dir(&elm_app))
        );
        assert_eq!(
            resolve_builtin(elmls, &elm_app.join("elm.json"), root),
            Some(normalize_root_dir(&elm_app))
        );
        assert_eq!(resolve_builtin(elmls, &other_json, root), None);

        // 3. lean3ls PathSegment `/lean/library`
        let lean_std = root.join("elan/lean/library/init");
        std::fs::create_dir_all(&lean_std).unwrap();
        let lean_file = lean_std.join("core.lean");
        std::fs::write(&lean_file, "").unwrap();

        let lean3 = lookup_builtin_lsp_root(Some("lean3ls"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(lean3, &lean_file, root),
            Some(normalize_root_dir(&root.join("elan/lean/library")))
        );

        // 4. termux_language_server: anchor on PKGBUILD then expand to enclosing `.git`, reject plain git
        let termux_repo = root.join("arch_pkgs");
        let pkg_dir = termux_repo.join("my-pkg");
        std::fs::create_dir_all(&pkg_dir).unwrap();
        std::fs::create_dir(termux_repo.join(".git")).unwrap();
        std::fs::write(pkg_dir.join("PKGBUILD"), "").unwrap();
        let other_dir = termux_repo.join("docs");
        std::fs::create_dir_all(&other_dir).unwrap();

        let termux =
            lookup_builtin_lsp_root(Some("termux_language_server"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(termux, &pkg_dir.join("PKGBUILD"), root),
            Some(normalize_root_dir(&termux_repo))
        );
        assert_eq!(
            resolve_builtin(termux, &other_dir.join("note.sh"), root),
            None
        );

        // 5. phan / phptools / smarty_ls: PreferWorkspaceIfDescendant
        let php_sub = root.join("services/api");
        std::fs::create_dir_all(&php_sub).unwrap();
        std::fs::write(php_sub.join("composer.json"), "{}").unwrap();
        let php_file = php_sub.join("index.php");
        std::fs::write(&php_file, "<?php").unwrap();

        let phan = lookup_builtin_lsp_root(Some("phan"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(phan, &php_file, root),
            Some(normalize_root_dir(root))
        );

        // 6. FileDir fallback (`nushell`, `foam_ls`) when no `.git` exists
        let isolated = tempdir().unwrap();
        let nu_sub = isolated.path().join("scripts");
        std::fs::create_dir_all(&nu_sub).unwrap();
        let nu_file = nu_sub.join("run.nu");
        std::fs::write(&nu_file, "").unwrap();

        let nu = lookup_builtin_lsp_root(Some("nushell"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(nu, &nu_file, isolated.path()),
            Some(normalize_root_dir(&nu_sub))
        );

        // 7. laravel_lsp / roslyn_ls require their markers; vectorcode_server resolves `.vectorcode`
        let laravel = lookup_builtin_lsp_root(Some("laravel_lsp"), "", &[], None).unwrap();
        assert_eq!(resolve_builtin(laravel, &php_file, root), None);
        std::fs::write(php_sub.join("artisan"), "").unwrap();
        assert_eq!(
            resolve_builtin(laravel, &php_file, root),
            Some(normalize_root_dir(&php_sub))
        );

        let vc_dir = root.join("vc_proj");
        std::fs::create_dir_all(vc_dir.join(".vectorcode")).unwrap();
        let vc = lookup_builtin_lsp_root(Some("vectorcode_server"), "", &[], None).unwrap();
        assert_eq!(
            resolve_builtin(vc, &vc_dir.join("main.py"), root),
            Some(normalize_root_dir(&vc_dir))
        );
    }

    #[test]
    fn toml_parses_flat_tiered_and_unknown_server_defaults() {
        let toml_src = r#"
[lsp.servers.lua]
command = "lua-language-server"
root_markers = [[".luarc.json", ".luarc.jsonc"], [".git"]]

[lsp.servers.custom]
command = "my-custom-ls"
filetypes = ["lua"]
root_markers = ["my.toml", ".git"]
require_root_markers = true

[lsp.servers.unknown_py]
command = "some-unknown-python-lsp"
filetypes = ["python"]
"#;
        let cfg = EditorConfig::from_toml_str(toml_src).unwrap();
        let resolved_lua = cfg
            .lsp
            .resolve_servers("lua", &crate::config::LanguagesConfig::default());
        let lua = resolved_lua
            .iter()
            .find(|s| s.id == "lua-language-server")
            .unwrap();
        assert_eq!(
            lua.root_resolver,
            RootResolver::Custom(vec![
                RootMarkerEntry::group([".luarc.json", ".luarc.jsonc"]),
                RootMarkerEntry::group([".git"]),
            ])
        );
        assert!(!lua.require_root_markers);

        let custom = resolved_lua.iter().find(|s| s.id == "custom").unwrap();
        assert_eq!(
            custom.root_resolver,
            RootResolver::Custom(vec![
                RootMarkerEntry::single("my.toml"),
                RootMarkerEntry::single(".git"),
            ])
        );
        assert!(custom.require_root_markers);

        let resolved_py = cfg
            .lsp
            .resolve_servers("python", &crate::config::LanguagesConfig::default());
        let unknown_py = resolved_py.iter().find(|s| s.id == "unknown_py").unwrap();
        assert_eq!(
            unknown_py.root_resolver,
            RootResolver::Custom(vec![RootMarkerEntry::single(".git")])
        );
        assert!(!unknown_py.require_root_markers);
    }
}
