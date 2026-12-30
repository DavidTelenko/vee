use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vee_lsp::normalize_root_dir;

use super::nvim_lsp_registry::BUILTIN_LSP_ROOTS;

/// Single entry in an LSP server's `root_markers` list, matching Neovim 0.11+ `vim.fs.root`
/// semantics:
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

/// Static counterpart to [`RootMarkerEntry`] used in [`BUILTIN_LSP_ROOTS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StaticMarker {
    S(&'static str),
    G(&'static [&'static str]),
}

impl StaticMarker {
    pub fn to_owned_entry(self) -> RootMarkerEntry {
        match self {
            Self::S(s) => RootMarkerEntry::Single(s.to_string()),
            Self::G(gs) => RootMarkerEntry::Group(gs.iter().map(|s| (*s).to_string()).collect()),
        }
    }
}

/// Root-resolution strategy mirroring `nvim-lspconfig`'s static `root_markers` and custom
/// `root_dir` handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RootStrategy {
    /// Standard Neovim `vim.fs.root(path, root_markers)` tiered upward marker search.
    #[default]
    Markers,
    /// Rust (`rust_analyzer`, `rust_glancer`): upward `Cargo.toml`, preferring the outermost
    /// ancestor `Cargo.toml` declaring `[workspace]`, falling back to `rust-project.json`, `.git`.
    CargoWorkspace,
    /// Elixir (`expert`, `elixirls`): searches upward for up to 2 `mix.exs` files and prefers the
    /// outermost one (umbrella root).
    ElixirUmbrella,
    /// Node JS/TS (`ts_ls`, `tsc`, `tsgo`, `vtsls`, `stylelint_lsp`):
    /// lockfile tier -> `.git`, aborting if a Deno project (`deno.lock`/`deno.json(c)`) is closer.
    NodeNonDeno,
    /// Deno (`denols`): attaches only when `deno.lock` or `deno.json(c)` is present and closer
    /// than any Node package manager lockfile.
    Deno,
    /// Biome: lockfile tier -> biome config files -> `.git`, gated on a Biome config file (or
    /// `biome` in `package.json`) within the project root.
    Biome,
    /// ESLint: lockfile tier -> `.git` (excluding Deno), gated on an ESLint config file (or
    /// `eslintConfig` in `package.json`) within the project root.
    Eslint,
    /// Oxlint: attaches at nearest `.oxlintrc.json(c)`, `oxlint.config.ts`, `package.json` with
    /// `oxlint`/`vite-plus`, or `vite.config.ts` with `vite-plus` + `lint:`.
    Oxlint,
    /// Oxfmt: attaches at nearest `.oxfmtrc.json(c)`, `oxfmt.config.ts`, `package.json` with
    /// `oxfmt`/`vite-plus`, or `vite.config.ts` with `vite-plus` + `fmt:`.
    Oxfmt,
    /// TailwindCSS: attaches at nearest `tailwind.config.*` / `postcss.config.*` / `package.json`
    /// with `tailwindcss` / `mix.lock` or `Gemfile.lock` with `tailwind` / `.git`.
    TailwindCss,
    /// GitHub / Forgejo / Gitea Actions (`gh_actions_ls`): attaches only when the file's parent
    /// directory ends with `/.github/workflows`, `/.forgejo/workflows`, or `/.gitea/workflows`.
    WorkflowDir,
}

/// Built-in Neovim `nvim-lspconfig` root specification for a single language server.
#[derive(Debug, Clone, Copy)]
pub struct BuiltinLspRootSpec {
    pub name: &'static str,
    pub bins: &'static [&'static str],
    pub markers: &'static [StaticMarker],
    pub strategy: RootStrategy,
    pub workspace_required: bool,
}

impl BuiltinLspRootSpec {
    pub fn owned_markers(&self) -> Vec<RootMarkerEntry> {
        self.markers.iter().map(|m| m.to_owned_entry()).collect()
    }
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

/// Looks up the built-in Neovim `nvim-lspconfig` root specification by server name, executable
/// basename, or canonical language alias.
pub fn lookup_builtin_lsp_root(
    server_name: Option<&str>,
    binary_name: &str,
    lang: Option<&str>,
) -> Option<&'static BuiltinLspRootSpec> {
    if let Some(name) = server_name {
        let lower = name.trim().to_ascii_lowercase();
        if let Some(spec) = BUILTIN_LSP_ROOTS
            .iter()
            .find(|s| s.name.eq_ignore_ascii_case(&lower))
        {
            return Some(spec);
        }
    }

    let bin = normalize_bin_name(binary_name);
    if !bin.is_empty()
        && let Some(spec) = BUILTIN_LSP_ROOTS
            .iter()
            .find(|s| s.bins.iter().any(|b| b.eq_ignore_ascii_case(&bin)))
    {
        return Some(spec);
    }

    if let Some(lang) = lang {
        let alias = match lang.to_ascii_lowercase().as_str() {
            "rust" => Some("rust_analyzer"),
            "lua" => Some("lua_ls"),
            "python" => Some("pyright"),
            "go" => Some("gopls"),
            "typescript" | "tsx" | "javascript" | "jsx" => Some("tsc"),
            "bash" | "sh" => Some("bashls"),
            "json" | "jsonc" => Some("jsonls"),
            "yaml" | "yml" => Some("yamlls"),
            "css" | "scss" | "less" => Some("cssls"),
            "html" => Some("html"),
            "toml" => Some("taplo"),
            "typst" => Some("tinymist"),
            "svelte" => Some("svelte"),
            "odin" => Some("ols"),
            "elixir" => Some("expert"),
            "c" | "cpp" => Some("clangd"),
            "zig" => Some("zls"),
            "c3" => Some("c3_lsp"),
            "nu" | "nushell" => Some("nushell"),
            "gleam" => Some("gleam"),
            _ => None,
        };
        if let Some(target) = alias
            && let Some(spec) = BUILTIN_LSP_ROOTS.iter().find(|s| s.name == target)
        {
            return Some(spec);
        }
    }

    None
}

/// Resolves the concrete `root_dir` for a buffer file path according to `markers`, `strategy`,
/// and `require_root_markers`.
///
/// Returns `None` when the server should *not* attach to this buffer (e.g. `require_root_markers`
/// is `true` and no marker matched, or a Deno/Node exclusion rule rejected the buffer).
pub fn resolve_root_dir(
    file_path: &Path,
    workspace_root: &Path,
    markers: &[RootMarkerEntry],
    strategy: RootStrategy,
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

    let fallback = || -> PathBuf {
        if start_dir.starts_with(&norm_workspace) {
            norm_workspace.clone()
        } else {
            start_dir.clone()
        }
    };

    match strategy {
        RootStrategy::Markers => {
            if let Some(found) = find_root_with_markers(&start_dir, markers) {
                Some(found)
            } else if require_root_markers {
                None
            } else {
                Some(fallback())
            }
        }
        RootStrategy::CargoWorkspace => {
            if let Some(found) = resolve_cargo_workspace_root(&start_dir) {
                Some(found)
            } else if require_root_markers {
                None
            } else {
                Some(fallback())
            }
        }
        RootStrategy::ElixirUmbrella => {
            if let Some(found) = find_outermost_marker(&start_dir, "mix.exs", 2) {
                Some(found)
            } else if require_root_markers {
                None
            } else {
                Some(fallback())
            }
        }
        RootStrategy::NodeNonDeno => resolve_node_non_deno(&start_dir, markers, &fallback),
        RootStrategy::Deno => resolve_deno(&start_dir),
        RootStrategy::Biome => resolve_biome(&start_dir, &fallback, require_root_markers),
        RootStrategy::Eslint => resolve_eslint(&start_dir, &fallback, require_root_markers),
        RootStrategy::Oxlint => resolve_ox_tool(
            &start_dir,
            &[".oxlintrc.json", ".oxlintrc.jsonc", "oxlint.config.ts"],
            &["oxlint", "vite-plus"],
            "lint:",
            require_root_markers,
            &fallback,
        ),
        RootStrategy::Oxfmt => resolve_ox_tool(
            &start_dir,
            &[".oxfmtrc.json", ".oxfmtrc.jsonc", "oxfmt.config.ts"],
            &["oxfmt", "vite-plus"],
            "fmt:",
            require_root_markers,
            &fallback,
        ),
        RootStrategy::TailwindCss => {
            resolve_tailwindcss(&start_dir, require_root_markers, &fallback)
        }
        RootStrategy::WorkflowDir => {
            if matches_workflow_dir(&start_dir) {
                Some(start_dir)
            } else if require_root_markers {
                None
            } else {
                Some(fallback())
            }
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

fn find_first_any_marker(start_dir: &Path, markers: &[&str]) -> Option<PathBuf> {
    for dir in start_dir.ancestors() {
        if markers.iter().any(|m| marker_exists_in_dir(dir, m)) {
            return Some(normalize_root_dir(dir));
        }
    }
    None
}

fn find_first_any_marker_until(
    start_dir: &Path,
    markers: &[&str],
    stop_inclusive: &Path,
) -> Option<PathBuf> {
    for dir in start_dir.ancestors() {
        if markers.iter().any(|m| marker_exists_in_dir(dir, m)) {
            return Some(normalize_root_dir(dir));
        }
        if dir == stop_inclusive {
            break;
        }
    }
    None
}

fn find_outermost_marker(start_dir: &Path, marker: &str, limit: usize) -> Option<PathBuf> {
    let mut found = None;
    let mut count = 0usize;
    for dir in start_dir.ancestors() {
        if marker_exists_in_dir(dir, marker) {
            found = Some(normalize_root_dir(dir));
            count += 1;
            if count >= limit {
                break;
            }
        }
    }
    found
}

/// Resolves Rust project roots matching `rust_analyzer.lua`:
/// walks upward for `Cargo.toml` and prefers the outermost ancestor `Cargo.toml` containing a
/// `[workspace]` table; otherwise returns the nearest `Cargo.toml`, then `rust-project.json`,
/// then `.git`.
fn resolve_cargo_workspace_root(start_dir: &Path) -> Option<PathBuf> {
    let mut nearest_cargo: Option<PathBuf> = None;
    let mut workspace_cargo: Option<PathBuf> = None;

    for dir in start_dir.ancestors() {
        let cargo_toml = dir.join("Cargo.toml");
        if cargo_toml.is_file() {
            if nearest_cargo.is_none() {
                nearest_cargo = Some(normalize_root_dir(dir));
            }
            if cargo_toml_has_workspace(&cargo_toml) {
                workspace_cargo = Some(normalize_root_dir(dir));
            }
        }
    }

    if let Some(ws) = workspace_cargo {
        return Some(ws);
    }
    if let Some(crate_dir) = nearest_cargo {
        return Some(crate_dir);
    }

    let fallback_markers = [
        RootMarkerEntry::single("rust-project.json"),
        RootMarkerEntry::single(".git"),
    ];
    find_root_with_markers(start_dir, &fallback_markers)
}

fn cargo_toml_has_workspace(path: &Path) -> bool {
    let Ok(content) = std::fs::read_to_string(path) else {
        return false;
    };
    content.lines().any(|line| {
        let trimmed = line.trim();
        trimmed == "[workspace]" || trimmed.starts_with("[workspace.")
    })
}

fn path_depth(p: &Path) -> usize {
    p.components().count()
}

fn resolve_node_non_deno(
    start_dir: &Path,
    markers: &[RootMarkerEntry],
    fallback: &dyn Fn() -> PathBuf,
) -> Option<PathBuf> {
    let deno_root = find_first_any_marker(start_dir, &["deno.json", "deno.jsonc"]);
    let deno_lock_root = find_first_any_marker(start_dir, &["deno.lock"]);
    let project_root = find_root_with_markers(start_dir, markers);

    if let Some(ref dl) = deno_lock_root
        && project_root
            .as_ref()
            .is_none_or(|pr| path_depth(dl) > path_depth(pr))
    {
        return None;
    }
    if let Some(ref dr) = deno_root
        && project_root
            .as_ref()
            .is_none_or(|pr| path_depth(dr) >= path_depth(pr))
    {
        return None;
    }

    Some(project_root.unwrap_or_else(fallback))
}

fn resolve_deno(start_dir: &Path) -> Option<PathBuf> {
    let deno_root = find_first_any_marker(start_dir, &["deno.json", "deno.jsonc"]);
    let deno_lock_root = find_first_any_marker(start_dir, &["deno.lock"]);
    let node_lock_root = find_first_any_marker(
        start_dir,
        &[
            "package-lock.json",
            "yarn.lock",
            "pnpm-lock.yaml",
            "bun.lockb",
            "bun.lock",
        ],
    );

    let deno_lock_wins = deno_lock_root.as_ref().is_some_and(|dl| {
        node_lock_root
            .as_ref()
            .is_none_or(|nl| path_depth(dl) > path_depth(nl))
    });
    let deno_cfg_wins = deno_root.as_ref().is_some_and(|dr| {
        node_lock_root
            .as_ref()
            .is_none_or(|nl| path_depth(dr) >= path_depth(nl))
    });

    if deno_lock_wins || deno_cfg_wins {
        let markers = [
            RootMarkerEntry::group(["deno.lock", "deno.json", "deno.jsonc"]),
            RootMarkerEntry::single(".git"),
        ];
        find_root_with_markers(start_dir, &markers)
            .or(deno_lock_root)
            .or(deno_root)
    } else {
        None
    }
}

fn resolve_biome(
    start_dir: &Path,
    fallback: &dyn Fn() -> PathBuf,
    require_root_markers: bool,
) -> Option<PathBuf> {
    const BIOME_CONFIGS: &[&str] = &["biome.json", "biome.jsonc", ".biome.json", ".biome.jsonc"];
    let root_markers = [
        RootMarkerEntry::group([
            "package-lock.json",
            "yarn.lock",
            "pnpm-lock.yaml",
            "bun.lockb",
            "bun.lock",
            "deno.lock",
        ]),
        RootMarkerEntry::group(BIOME_CONFIGS.iter().copied()),
        RootMarkerEntry::single(".git"),
    ];
    let project_root = find_root_with_markers(start_dir, &root_markers).unwrap_or_else(fallback);

    let has_biome_cfg = find_first_any_marker_until(start_dir, BIOME_CONFIGS, &project_root)
        .is_some()
        || find_package_json_with_any_key(start_dir, &["biome"], Some(&project_root)).is_some();

    if has_biome_cfg || !require_root_markers {
        Some(project_root)
    } else {
        None
    }
}

fn resolve_eslint(
    start_dir: &Path,
    fallback: &dyn Fn() -> PathBuf,
    require_root_markers: bool,
) -> Option<PathBuf> {
    if find_first_any_marker(start_dir, &["deno.json", "deno.jsonc", "deno.lock"]).is_some() {
        return None;
    }

    const ESLINT_CONFIGS: &[&str] = &[
        ".eslintrc",
        ".eslintrc.js",
        ".eslintrc.cjs",
        ".eslintrc.yaml",
        ".eslintrc.yml",
        ".eslintrc.json",
        "eslint.config.js",
        "eslint.config.mjs",
        "eslint.config.cjs",
        "eslint.config.ts",
        "eslint.config.mts",
        "eslint.config.cts",
    ];
    let root_markers = [
        RootMarkerEntry::group([
            "package-lock.json",
            "yarn.lock",
            "pnpm-lock.yaml",
            "bun.lockb",
            "bun.lock",
        ]),
        RootMarkerEntry::single(".git"),
    ];
    let project_root = find_root_with_markers(start_dir, &root_markers).unwrap_or_else(fallback);

    let has_eslint_cfg = find_first_any_marker_until(start_dir, ESLINT_CONFIGS, &project_root)
        .is_some()
        || find_package_json_with_any_key(start_dir, &["eslintConfig"], Some(&project_root))
            .is_some();

    if has_eslint_cfg || !require_root_markers {
        Some(project_root)
    } else {
        None
    }
}

fn resolve_ox_tool(
    start_dir: &Path,
    config_files: &[&str],
    pkg_keys: &[&str],
    vite_field: &str,
    require_root_markers: bool,
    fallback: &dyn Fn() -> PathBuf,
) -> Option<PathBuf> {
    for dir in start_dir.ancestors() {
        if config_files.iter().any(|m| marker_exists_in_dir(dir, m)) {
            return Some(normalize_root_dir(dir));
        }
        let pkg = dir.join("package.json");
        if pkg.is_file() && file_contains_any(&pkg, pkg_keys) {
            return Some(normalize_root_dir(dir));
        }
        let vite = dir.join("vite.config.ts");
        if vite.is_file() && file_contains_all(&vite, &["vite-plus", vite_field]) {
            return Some(normalize_root_dir(dir));
        }
    }
    if require_root_markers {
        None
    } else {
        Some(fallback())
    }
}

fn resolve_tailwindcss(
    start_dir: &Path,
    require_root_markers: bool,
    fallback: &dyn Fn() -> PathBuf,
) -> Option<PathBuf> {
    const TW_FILES: &[&str] = &[
        "tailwind.config.js",
        "tailwind.config.cjs",
        "tailwind.config.mjs",
        "tailwind.config.ts",
        "postcss.config.js",
        "postcss.config.cjs",
        "postcss.config.mjs",
        "postcss.config.ts",
        "theme/static_src/tailwind.config.js",
        "theme/static_src/tailwind.config.cjs",
        "theme/static_src/tailwind.config.mjs",
        "theme/static_src/tailwind.config.ts",
        "theme/static_src/postcss.config.js",
    ];
    for dir in start_dir.ancestors() {
        if TW_FILES.iter().any(|m| marker_exists_in_dir(dir, m)) {
            return Some(normalize_root_dir(dir));
        }
        let pkg = dir.join("package.json");
        if pkg.is_file() && file_contains_any(&pkg, &["tailwindcss"]) {
            return Some(normalize_root_dir(dir));
        }
        for lock in ["mix.lock", "Gemfile.lock"] {
            let lp = dir.join(lock);
            if lp.is_file() && file_contains_any(&lp, &["tailwind"]) {
                return Some(normalize_root_dir(dir));
            }
        }
    }
    // Fallback for Tailwind v4 (where tailwind.config.* is optional) when `.git` exists
    if let Some(git_root) = find_first_any_marker(start_dir, &[".git"]) {
        return Some(git_root);
    }
    if require_root_markers {
        None
    } else {
        Some(fallback())
    }
}

fn find_package_json_with_any_key(
    start_dir: &Path,
    keys: &[&str],
    stop_inclusive: Option<&Path>,
) -> Option<PathBuf> {
    for dir in start_dir.ancestors() {
        let pkg = dir.join("package.json");
        if pkg.is_file() && file_contains_any(&pkg, keys) {
            return Some(normalize_root_dir(dir));
        }
        if stop_inclusive.is_some_and(|stop| dir == stop) {
            break;
        }
    }
    None
}

fn file_contains_any(path: &Path, needles: &[&str]) -> bool {
    let Ok(content) = std::fs::read_to_string(path) else {
        return false;
    };
    needles.iter().any(|n| content.contains(n))
}

fn file_contains_all(path: &Path, needles: &[&str]) -> bool {
    let Ok(content) = std::fs::read_to_string(path) else {
        return false;
    };
    needles.iter().all(|n| content.contains(n))
}

fn matches_workflow_dir(dir: &Path) -> bool {
    let normalized = dir.to_string_lossy().replace('\\', "/");
    normalized.ends_with("/.github/workflows")
        || normalized.ends_with("/.forgejo/workflows")
        || normalized.ends_with("/.gitea/workflows")
}

/// Checks whether a marker (exact filename, relative subpath, or simple `*`/`?` glob pattern)
/// exists inside `dir`.
pub fn marker_exists_in_dir(dir: &Path, marker: &str) -> bool {
    let trimmed = marker.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains('*') || trimmed.contains('?') {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && glob_match(trimmed, name)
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
/// `*.odin`, `.graphqlrc*`).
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
    use tempfile::tempdir;

    #[test]
    fn builtin_registry_matches_neovim_for_all_default_and_common_servers() {
        let expected_bins = [
            ("rust-analyzer", RootStrategy::CargoWorkspace, false),
            ("lua-language-server", RootStrategy::Markers, false),
            ("pyright-langserver", RootStrategy::Markers, false),
            ("gopls", RootStrategy::Markers, false),
            ("tsc", RootStrategy::NodeNonDeno, false),
            ("tsgo", RootStrategy::NodeNonDeno, false),
            (
                "typescript-language-server",
                RootStrategy::NodeNonDeno,
                false,
            ),
            ("vtsls", RootStrategy::NodeNonDeno, false),
            ("bash-language-server", RootStrategy::Markers, false),
            ("vscode-json-language-server", RootStrategy::Markers, false),
            ("yaml-language-server", RootStrategy::Markers, false),
            ("vscode-css-language-server", RootStrategy::Markers, false),
            ("vscode-html-language-server", RootStrategy::Markers, false),
            ("emmet-language-server", RootStrategy::Markers, false),
            ("taplo", RootStrategy::Markers, false),
            ("tinymist", RootStrategy::Markers, false),
            ("svelteserver", RootStrategy::Markers, false),
            ("ols", RootStrategy::Markers, false),
            ("expert", RootStrategy::ElixirUmbrella, false),
            ("clangd", RootStrategy::Markers, false),
            ("zls", RootStrategy::Markers, false),
            ("c3-lsp", RootStrategy::Markers, false),
            ("c3lsp", RootStrategy::Markers, false),
            ("nu", RootStrategy::Markers, false),
            ("gleam", RootStrategy::Markers, false),
            ("biome", RootStrategy::Biome, true),
            ("vscode-eslint-language-server", RootStrategy::Eslint, true),
            (
                "tailwindcss-language-server",
                RootStrategy::TailwindCss,
                true,
            ),
            ("oxlint", RootStrategy::Oxlint, true),
            ("oxfmt", RootStrategy::Oxfmt, true),
            ("deno", RootStrategy::Deno, true),
            (
                "gh-actions-language-server",
                RootStrategy::WorkflowDir,
                true,
            ),
        ];
        for (bin, strategy, ws_req) in expected_bins {
            let spec = lookup_builtin_lsp_root(None, bin, None)
                .unwrap_or_else(|| panic!("missing builtin nvim-lspconfig entry for `{bin}`"));
            assert_eq!(spec.strategy, strategy, "strategy mismatch for `{bin}`");
            assert_eq!(
                spec.workspace_required, ws_req,
                "workspace_required mismatch for `{bin}`"
            );
        }
        // Windows .exe/.cmd normalization
        assert_eq!(
            lookup_builtin_lsp_root(None, "lua-language-server.exe", None)
                .unwrap()
                .name,
            "lua_ls"
        );
        assert_eq!(
            lookup_builtin_lsp_root(None, "vscode-html-language-server.cmd", None)
                .unwrap()
                .name,
            "html"
        );
    }

    #[test]
    fn tiered_lua_ls_markers_prefer_luarc_over_deeper_stylua_and_parent_git() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join(".git")).unwrap();

        let nvim_dir = root.join("configs/nvim");
        let nvim_sub = nvim_dir.join("lua/plugins");
        std::fs::create_dir_all(&nvim_sub).unwrap();
        std::fs::write(nvim_dir.join(".luarc.json"), "{}").unwrap();
        // Deeper tier-2 marker must NOT shadow tier-1 `.luarc.json`
        std::fs::write(nvim_sub.join(".stylua.toml"), "").unwrap();
        let nvim_file = nvim_sub.join("lsp.lua");
        std::fs::write(&nvim_file, "").unwrap();

        let wez_dir = root.join("configs/wezterm");
        std::fs::create_dir_all(&wez_dir).unwrap();
        std::fs::write(wez_dir.join(".luarc.json"), "{}").unwrap();
        let wez_file = wez_dir.join("wezterm.lua");
        std::fs::write(&wez_file, "").unwrap();

        let plain_dir = root.join("misc");
        std::fs::create_dir_all(&plain_dir).unwrap();
        let plain_file = plain_dir.join("script.lua");
        std::fs::write(&plain_file, "").unwrap();

        let spec = lookup_builtin_lsp_root(None, "lua-language-server", Some("lua")).unwrap();
        let markers = spec.owned_markers();

        assert_eq!(
            resolve_root_dir(&nvim_file, root, &markers, spec.strategy, false),
            Some(normalize_root_dir(&nvim_dir))
        );
        assert_eq!(
            resolve_root_dir(&wez_file, root, &markers, spec.strategy, false),
            Some(normalize_root_dir(&wez_dir))
        );
        assert_eq!(
            resolve_root_dir(&plain_file, root, &markers, spec.strategy, false),
            Some(normalize_root_dir(root))
        );
    }

    #[test]
    fn cargo_workspace_prefers_outermost_workspace_toml_and_standalone_uses_crate() {
        let dir = tempdir().unwrap();
        let root = dir.path();

        // Workspace repo with nested member crate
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

        // Standalone sibling crate
        let solo = root.join("solo");
        std::fs::create_dir_all(solo.join("src")).unwrap();
        std::fs::write(solo.join("Cargo.toml"), "[package]\nname = \"solo\"\n").unwrap();
        let solo_rs = solo.join("src/lib.rs");
        std::fs::write(&solo_rs, "").unwrap();

        let spec = lookup_builtin_lsp_root(None, "rust-analyzer", Some("rust")).unwrap();
        let markers = spec.owned_markers();
        assert_eq!(
            resolve_root_dir(&member_rs, root, &markers, spec.strategy, false),
            Some(normalize_root_dir(&ws))
        );
        assert_eq!(
            resolve_root_dir(&solo_rs, root, &markers, spec.strategy, false),
            Some(normalize_root_dir(&solo))
        );
    }

    #[test]
    fn elixir_umbrella_node_deno_biome_eslint_workflow_and_glob_strategies() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join(".git")).unwrap();

        // 1. Elixir umbrella (2 mix.exs levels)
        let umbrella = root.join("umb");
        let child_lib = umbrella.join("apps/web/lib");
        std::fs::create_dir_all(&child_lib).unwrap();
        std::fs::write(umbrella.join("mix.exs"), "").unwrap();
        std::fs::write(umbrella.join("apps/web/mix.exs"), "").unwrap();
        let ex_file = child_lib.join("web.ex");
        std::fs::write(&ex_file, "").unwrap();
        let expert = lookup_builtin_lsp_root(None, "expert", Some("elixir")).unwrap();
        assert_eq!(
            resolve_root_dir(
                &ex_file,
                root,
                &expert.owned_markers(),
                expert.strategy,
                false
            ),
            Some(normalize_root_dir(&umbrella))
        );

        // 2. Node subdir vs Deno subdir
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

        let tsc = lookup_builtin_lsp_root(None, "tsc", Some("typescript")).unwrap();
        let deno = lookup_builtin_lsp_root(None, "deno", None).unwrap();
        assert_eq!(
            resolve_root_dir(&node_ts, root, &tsc.owned_markers(), tsc.strategy, false),
            Some(normalize_root_dir(&node_app))
        );
        assert_eq!(
            resolve_root_dir(&node_ts, root, &deno.owned_markers(), deno.strategy, true),
            None
        );
        assert_eq!(
            resolve_root_dir(&deno_ts, root, &tsc.owned_markers(), tsc.strategy, false),
            None
        );
        assert_eq!(
            resolve_root_dir(&deno_ts, root, &deno.owned_markers(), deno.strategy, true),
            Some(normalize_root_dir(&deno_app))
        );

        // 3. Biome requires config file / package.json entry
        let biome = lookup_builtin_lsp_root(None, "biome", None).unwrap();
        assert_eq!(
            resolve_root_dir(&node_ts, root, &biome.owned_markers(), biome.strategy, true),
            None
        );
        std::fs::write(node_app.join("biome.json"), "{}").unwrap();
        assert_eq!(
            resolve_root_dir(&node_ts, root, &biome.owned_markers(), biome.strategy, true),
            Some(normalize_root_dir(&node_app))
        );

        // 4. GitHub Actions workflow dir gating
        let gha = lookup_builtin_lsp_root(None, "gh-actions-language-server", None).unwrap();
        let wf_dir = root.join(".github/workflows");
        std::fs::create_dir_all(&wf_dir).unwrap();
        let ci_yml = wf_dir.join("ci.yml");
        std::fs::write(&ci_yml, "").unwrap();
        let plain_yml = root.join("config.yml");
        std::fs::write(&plain_yml, "").unwrap();
        assert_eq!(
            resolve_root_dir(&ci_yml, root, &gha.owned_markers(), gha.strategy, true),
            Some(normalize_root_dir(&wf_dir))
        );
        assert_eq!(
            resolve_root_dir(&plain_yml, root, &gha.owned_markers(), gha.strategy, true),
            None
        );

        // 5. Glob marker (*.csproj / *.sln)
        let cs_dir = root.join("dotnet_app");
        std::fs::create_dir_all(&cs_dir).unwrap();
        std::fs::write(cs_dir.join("MyApp.csproj"), "").unwrap();
        let cs_file = cs_dir.join("Program.cs");
        std::fs::write(&cs_file, "").unwrap();
        let csharp = lookup_builtin_lsp_root(None, "csharp-ls", None).unwrap();
        assert_eq!(
            resolve_root_dir(
                &cs_file,
                root,
                &csharp.owned_markers(),
                csharp.strategy,
                false
            ),
            Some(normalize_root_dir(&cs_dir))
        );
    }

    #[test]
    fn toml_parses_flat_and_tiered_root_markers_and_require_root_markers_override() {
        let toml_src = r#"
[lsp.servers.lua]
command = "lua-language-server"
root_markers = [[".luarc.json", ".luarc.jsonc"], [".git"]]

[lsp.servers.custom]
command = "my-custom-ls"
filetypes = ["lua"]
root_markers = ["my.toml", ".git"]
require_root_markers = true
"#;
        let cfg = EditorConfig::from_toml_str(toml_src).unwrap();
        let resolved = cfg
            .lsp
            .resolve_servers("lua", &crate::config::LanguagesConfig::default());
        let lua = resolved
            .iter()
            .find(|s| s.id == "lua-language-server")
            .unwrap();
        assert_eq!(
            lua.root_markers,
            vec![
                RootMarkerEntry::group([".luarc.json", ".luarc.jsonc"]),
                RootMarkerEntry::group([".git"]),
            ]
        );
        assert!(!lua.require_root_markers);

        let custom = resolved.iter().find(|s| s.id == "custom").unwrap();
        assert_eq!(
            custom.root_markers,
            vec![
                RootMarkerEntry::single("my.toml"),
                RootMarkerEntry::single(".git"),
            ]
        );
        assert!(custom.require_root_markers);
    }
}
