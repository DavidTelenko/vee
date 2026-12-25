use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result, anyhow};
use flate2::read::GzDecoder;
use tar::Archive;

const BUILD_TARGET: &str = env!("VEE_BUILD_TARGET");
const BUILD_HOST: &str = env!("VEE_BUILD_HOST");

pub const DEFAULT_QUERIES_REPO: &str = "nvim-treesitter/nvim-treesitter";
pub const DEFAULT_QUERIES_BRANCH: &str = "main";

const QUERY_FILES: &[&str] = &[
    "highlights.scm",
    "injections.scm",
    "locals.scm",
    "indents.scm",
    "folds.scm",
    "textobjects.scm",
];

/// Metadata for an installable Tree-sitter parser parsed from `parsers.lua`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParserSpec {
    pub name: String,
    pub url: String,
    pub revision: Option<String>,
    pub branch: Option<String>,
    pub location: Option<String>,
    pub generate: bool,
}

/// Progress & completion events emitted during background parser installation.
#[derive(Debug, Clone)]
pub enum InstallEvent {
    Progress {
        lang: String,
        stage: String,
    },
    Completed {
        lang: String,
        parser_path: PathBuf,
        query_files: usize,
    },
    Failed {
        lang: String,
        error: String,
    },
}

/// Platform shared library extension for compiled Tree-sitter parsers.
pub fn parser_lib_extension() -> &'static str {
    if cfg!(target_os = "windows") {
        "dll"
    } else if cfg!(target_os = "macos") {
        "dylib"
    } else {
        "so"
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(PathBuf::from)
}

/// Standard OS data directory for `vee` (`$XDG_DATA_HOME/vee`, `%LOCALAPPDATA%\vee`, or `~/.local/share/vee`).
pub fn vee_data_dir() -> Option<PathBuf> {
    vee_core::vee_data_dir()
}

/// Standard OS config directory for `vee` (`$XDG_CONFIG_HOME/vee`, `%APPDATA%\vee`, or `~/.config/vee`).
pub fn vee_config_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("vee"));
    }
    #[cfg(windows)]
    if let Some(appdata) = std::env::var_os("APPDATA").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(appdata).join("vee"));
    }
    home_dir().map(|h| h.join(".config/vee"))
}

/// Standard OS cache directory for Tree-sitter catalog & build scratch files.
pub fn default_cache_dir() -> Option<PathBuf> {
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg).join("vee/treesitter"));
    }
    #[cfg(windows)]
    if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        return Some(
            PathBuf::from(local)
                .join("vee")
                .join("cache")
                .join("treesitter"),
        );
    }
    home_dir().map(|h| h.join(".cache/vee/treesitter"))
}

/// Default directory where `:treesitter` installs compiled parsers.
pub fn default_parser_install_dir() -> Option<PathBuf> {
    vee_data_dir().map(|d| d.join("parsers"))
}

/// Default directory where `:treesitter` installs downloaded `.scm` queries.
pub fn default_query_install_dir() -> Option<PathBuf> {
    vee_data_dir().map(|d| d.join("queries"))
}

/// Loads the cached `parsers.lua` catalog if present.
pub fn load_cached_catalog(cache_dir: &Path) -> Option<Vec<ParserSpec>> {
    let path = cache_dir.join("parsers.lua");
    let raw = fs::read_to_string(path).ok()?;
    let specs = parse_parsers_lua(&raw);
    if specs.is_empty() { None } else { Some(specs) }
}

/// Fetches `lua/nvim-treesitter/parsers.lua` from GitHub, caches it locally, and parses it.
pub fn fetch_and_cache_catalog(
    cache_dir: &Path,
    queries_repo: &str,
    queries_branch: &str,
) -> Result<Vec<ParserSpec>> {
    let url = format!(
        "https://raw.githubusercontent.com/{queries_repo}/{queries_branch}/lua/nvim-treesitter/parsers.lua"
    );
    let raw = http_get_string(&url)
        .with_context(|| format!("failed to fetch Tree-sitter parser catalog from {url}"))?;
    let specs = parse_parsers_lua(&raw);
    if specs.is_empty() {
        return Err(anyhow!(
            "fetched parser catalog from {url} contained no parsers"
        ));
    }
    if fs::create_dir_all(cache_dir).is_ok() {
        let tmp = cache_dir.join(format!("parsers.lua.tmp.{}", std::process::id()));
        if fs::write(&tmp, &raw).is_ok() {
            let _ = fs::rename(&tmp, cache_dir.join("parsers.lua"));
        }
    }
    Ok(specs)
}

/// Loads the cached `parsers.lua` catalog or fetches it once under a process-wide lock so
/// concurrent background parser installs share a single download.
pub fn load_or_fetch_catalog(
    cache_dir: &Path,
    queries_repo: &str,
    queries_branch: &str,
) -> Result<Vec<ParserSpec>> {
    if let Some(specs) = load_cached_catalog(cache_dir) {
        return Ok(specs);
    }
    static FETCH_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    let _guard = FETCH_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(specs) = load_cached_catalog(cache_dir) {
        return Ok(specs);
    }
    fetch_and_cache_catalog(cache_dir, queries_repo, queries_branch)
}

/// Parses `nvim-treesitter`'s `lua/nvim-treesitter/parsers.lua` into sorted `ParserSpec` entries.
pub fn parse_parsers_lua(src: &str) -> Vec<ParserSpec> {
    let mut specs = Vec::new();
    let lines: Vec<&str> = src.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        // Match top-level table entry: `rust = {` or `['c_sharp'] = {`
        if let Some(name) = extract_lua_entry_name(line) {
            let mut depth: i32 = count_braces(trimmed);
            let mut block = String::new();
            block.push_str(trimmed);
            block.push('\n');
            i += 1;
            while i < lines.len() && depth > 0 {
                let l = lines[i].trim();
                depth += count_braces(l);
                block.push_str(l);
                block.push('\n');
                i += 1;
            }
            if let Some(url) = extract_lua_string_field(&block, "url") {
                let revision = extract_lua_string_field(&block, "revision");
                let branch = extract_lua_string_field(&block, "branch");
                let location = extract_lua_string_field(&block, "location");
                let generate = extract_lua_bool_field(&block, "generate")
                    .or_else(|| extract_lua_bool_field(&block, "requires_generate_from_grammar"))
                    .unwrap_or(false);
                specs.push(ParserSpec {
                    name,
                    url,
                    revision,
                    branch,
                    location,
                    generate,
                });
            }
            continue;
        }
        i += 1;
    }

    specs.sort_by(|a, b| a.name.cmp(&b.name));
    specs.dedup_by(|a, b| a.name == b.name);
    specs
}

fn extract_lua_entry_name(line: &str) -> Option<String> {
    // Entries in `return { ... }` are indented by 2 spaces (or 1 tab).
    // Avoid matching nested fields like `install_info = {` or `maintainers = {`.
    let indent = line.len() - line.trim_start().len();
    if indent > 4 {
        return None;
    }
    let trimmed = line.trim();
    if trimmed.starts_with("--") || !trimmed.ends_with('{') {
        return None;
    }
    let (lhs, rhs) = trimmed.split_once('=')?;
    if rhs.trim() != "{" {
        return None;
    }
    let key = lhs.trim();
    let name = if let Some(inner) = key
        .strip_prefix("['")
        .and_then(|s| s.strip_suffix("']"))
        .or_else(|| key.strip_prefix("[\"").and_then(|s| s.strip_suffix("\"]")))
    {
        inner
    } else {
        key
    };
    if name.is_empty()
        || matches!(
            name,
            "return" | "install_info" | "maintainers" | "files" | "queries" | "requires"
        )
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    Some(name.to_string())
}

fn count_braces(s: &str) -> i32 {
    let mut delta = 0i32;
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_escape = false;
    for ch in s.chars() {
        if prev_escape {
            prev_escape = false;
            continue;
        }
        if ch == '\\' && (in_single || in_double) {
            prev_escape = true;
            continue;
        }
        if ch == '\'' && !in_double {
            in_single = !in_single;
            continue;
        }
        if ch == '"' && !in_single {
            in_double = !in_double;
            continue;
        }
        if in_single || in_double {
            continue;
        }
        if ch == '{' {
            delta += 1;
        } else if ch == '}' {
            delta -= 1;
        }
    }
    delta
}

fn extract_lua_string_field(block: &str, field: &str) -> Option<String> {
    for line in block.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(field) else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let val = rest.trim_start();
        let quote = val.chars().next()?;
        if quote != '\'' && quote != '"' {
            continue;
        }
        let inner = &val[quote.len_utf8()..];
        let end = inner.find(quote)?;
        return Some(inner[..end].to_string());
    }
    None
}

fn extract_lua_bool_field(block: &str, field: &str) -> Option<bool> {
    for line in block.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix(field) else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('=') else {
            continue;
        };
        let val = rest.trim_start().trim_end_matches(',').trim();
        if val == "true" {
            return Some(true);
        } else if val == "false" {
            return Some(false);
        }
    }
    None
}

/// Computes candidate `.tar.gz` archive download URLs for a parser repository.
pub fn archive_urls_for(spec: &ParserSpec) -> Result<Vec<String>> {
    let base = spec
        .url
        .trim()
        .trim_end_matches('/')
        .trim_end_matches(".git");
    let refs: Vec<String> = if let Some(rev) = &spec.revision {
        vec![rev.clone()]
    } else if let Some(branch) = &spec.branch {
        vec![branch.clone()]
    } else {
        vec!["HEAD".to_string(), "main".to_string(), "master".to_string()]
    };

    let mut urls = Vec::new();
    for r in refs {
        if base.contains("gitlab.com/") {
            let repo_name = base.rsplit('/').next().unwrap_or("archive");
            urls.push(format!("{base}/-/archive/{r}/{repo_name}-{r}.tar.gz"));
        } else {
            urls.push(format!("{base}/archive/{r}.tar.gz"));
        }
    }
    if urls.is_empty() {
        return Err(anyhow!("could not construct archive URL for {}", spec.url));
    }
    Ok(urls)
}

fn http_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into()
}

fn http_get_bytes(url: &str) -> Result<Option<Vec<u8>>> {
    let agent = http_agent();
    let resp = agent
        .get(url)
        .header("User-Agent", "vee-editor/0.1")
        .call()
        .with_context(|| format!("HTTP GET failed for {url}"))?;
    let status = resp.status().as_u16();
    if status == 404 {
        return Ok(None);
    }
    if !(200..300).contains(&status) {
        return Err(anyhow!("HTTP {status} for {url}"));
    }
    let mut bytes = Vec::new();
    resp.into_body()
        .into_reader()
        .read_to_end(&mut bytes)
        .with_context(|| format!("failed to read HTTP body from {url}"))?;
    Ok(Some(bytes))
}

fn http_get_string(url: &str) -> Result<String> {
    let bytes = http_get_bytes(url)?.ok_or_else(|| anyhow!("HTTP 404 for {url}"))?;
    String::from_utf8(bytes).with_context(|| format!("non-UTF-8 response from {url}"))
}

fn download_and_extract_tarball(urls: &[String], dest_dir: &Path) -> Result<PathBuf> {
    if dest_dir.exists() {
        let _ = fs::remove_dir_all(dest_dir);
    }
    fs::create_dir_all(dest_dir)?;

    let mut last_err = anyhow!("no archive URLs available");
    let mut tarball_bytes = None;
    for url in urls {
        match http_get_bytes(url) {
            Ok(Some(bytes)) => {
                tarball_bytes = Some(bytes);
                break;
            }
            Ok(None) => {
                last_err = anyhow!("archive not found (404): {url}");
            }
            Err(e) => {
                last_err = e;
            }
        }
    }
    let bytes = tarball_bytes.ok_or(last_err)?;

    let decoder = GzDecoder::new(&bytes[..]);
    let mut archive = Archive::new(decoder);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let rel = entry.path()?.into_owned();
        if rel.is_absolute()
            || rel.components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            continue;
        }
        let target = dest_dir.join(&rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        entry.unpack(&target)?;
    }

    // Tarballs from GitHub/GitLab unpack into a single top-level directory.
    let mut dirs: Vec<PathBuf> = fs::read_dir(dest_dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    if dirs.len() == 1 {
        Ok(dirs.remove(0))
    } else {
        Ok(dest_dir.to_path_buf())
    }
}

/// Ensures `src/parser.c` exists (generating from `grammar.json` via bundled `tree-sitter-generate`
/// if necessary) and compiles it (+ optional `scanner.c`/`scanner.cc`/`scanner.cpp`) into
/// `output_path` using `cc::Build`.
pub fn compile_parser_from_source(lang: &str, src_dir: &Path, output_path: &Path) -> Result<()> {
    let parser_c = src_dir.join("parser.c");
    if !parser_c.is_file() {
        let grammar_json_path = src_dir.join("grammar.json");
        if grammar_json_path.is_file() {
            let grammar_json = fs::read_to_string(&grammar_json_path)
                .with_context(|| format!("failed to read {}", grammar_json_path.display()))?;
            let (_name, c_code) =
                tree_sitter_generate::generate_parser_for_grammar(&grammar_json, None)
                    .map_err(|e| anyhow!("tree-sitter-generate failed for {lang}: {e}"))?;
            fs::write(&parser_c, c_code)?;
            let ts_header_dir = src_dir.join("tree_sitter");
            fs::create_dir_all(&ts_header_dir)?;
            let parser_h = ts_header_dir.join("parser.h");
            if !parser_h.is_file() {
                fs::write(&parser_h, tree_sitter::PARSER_HEADER)?;
            }
        } else {
            return Err(anyhow!(
                "parser.c and grammar.json not found in {} (grammar may require Node.js generation)",
                src_dir.display()
            ));
        }
    }

    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let scanner_c = src_dir.join("scanner.c");
    let scanner_cc = ["scanner.cc", "scanner.cpp"]
        .into_iter()
        .map(|f| src_dir.join(f))
        .find(|p| p.is_file());

    if let Some(cpp_scanner) = scanner_cc {
        compile_with_cpp_scanner(lang, src_dir, &parser_c, &cpp_scanner, output_path)
    } else {
        let scanner_opt = scanner_c.is_file().then_some(scanner_c.as_path());
        compile_c_shared_lib(lang, src_dir, &parser_c, scanner_opt, output_path)
    }
}

fn new_cc_build(src_dir: &Path, cpp: bool) -> cc::Build {
    let mut cfg = cc::Build::new();
    cfg.cargo_metadata(false)
        .cargo_warnings(false)
        .target(BUILD_TARGET)
        .host(BUILD_HOST)
        .cpp(cpp)
        .opt_level(2)
        .extra_warnings(false)
        .include(src_dir);
    if cpp {
        cfg.std("c++14");
    } else {
        cfg.std("c11");
    }
    cfg
}

fn run_compiler(lang: &str, mut cmd: Command) -> Result<()> {
    let output = cmd
        .output()
        .with_context(|| format!("failed to execute C/C++ compiler for {lang}: {cmd:?}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(anyhow!(
            "failed to compile {lang} parser.\nStdout: {}\nStderr: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        ))
    }
}

fn compile_c_shared_lib(
    lang: &str,
    src_dir: &Path,
    parser_c: &Path,
    scanner_c: Option<&Path>,
    output_path: &Path,
) -> Result<()> {
    let mut cfg = new_cc_build(src_dir, false);
    cfg.file(parser_c);
    if let Some(sc) = scanner_c {
        cfg.file(sc);
    }
    let compiler = cfg.get_compiler();
    let mut cmd = Command::new(compiler.path());
    cmd.args(compiler.args());
    for (k, v) in compiler.get_envs() {
        cmd.env(k, v);
    }
    if compiler.is_like_msvc() {
        let out = format!("-out:{}", output_path.to_string_lossy());
        cmd.arg("-LD")
            .arg("-utf-8")
            .args(cfg.get_files())
            .arg("-link")
            .arg(out);
    } else {
        cmd.arg("-Werror=implicit-function-declaration");
        if cfg!(any(target_os = "macos", target_os = "ios")) {
            cmd.arg("-dynamiclib").arg("-UTREE_SITTER_REUSE_ALLOCATOR");
        } else {
            cmd.arg("-shared");
            if !cfg!(windows) {
                cmd.arg("-fPIC");
            }
        }
        cmd.args(cfg.get_files()).arg("-o").arg(output_path);
    }
    run_compiler(lang, cmd)
}

fn compile_with_cpp_scanner(
    lang: &str,
    src_dir: &Path,
    parser_c: &Path,
    scanner_cpp: &Path,
    output_path: &Path,
) -> Result<()> {
    let obj_ext = if cfg!(windows) { "obj" } else { "o" };
    let parser_obj = src_dir.join(format!("parser.{obj_ext}"));
    let scanner_obj = src_dir.join(format!("scanner.{obj_ext}"));

    // 1. Compile parser.c as C11
    let c_cfg = new_cc_build(src_dir, false);
    let c_compiler = c_cfg.get_compiler();
    let mut c_cmd = Command::new(c_compiler.path());
    c_cmd.args(c_compiler.args());
    for (k, v) in c_compiler.get_envs() {
        c_cmd.env(k, v);
    }
    if c_compiler.is_like_msvc() {
        c_cmd
            .arg("-utf-8")
            .arg("-c")
            .arg(parser_c)
            .arg(format!("-Fo:{}", parser_obj.to_string_lossy()));
    } else {
        if !cfg!(windows) {
            c_cmd.arg("-fPIC");
        }
        c_cmd.arg("-c").arg(parser_c).arg("-o").arg(&parser_obj);
    }
    run_compiler(lang, c_cmd)?;

    // 2. Compile scanner.cc/.cpp as C++14 and link shared library
    let cpp_cfg = new_cc_build(src_dir, true);
    let cpp_compiler = cpp_cfg.get_compiler();
    let mut cpp_cmd = Command::new(cpp_compiler.path());
    cpp_cmd.args(cpp_compiler.args());
    for (k, v) in cpp_compiler.get_envs() {
        cpp_cmd.env(k, v);
    }
    if cpp_compiler.is_like_msvc() {
        cpp_cmd
            .arg("-utf-8")
            .arg("-c")
            .arg(scanner_cpp)
            .arg(format!("-Fo:{}", scanner_obj.to_string_lossy()));
        run_compiler(lang, cpp_cmd)?;

        let mut link_cmd = Command::new(cpp_compiler.path());
        for (k, v) in cpp_compiler.get_envs() {
            link_cmd.env(k, v);
        }
        link_cmd
            .arg("-LD")
            .arg(&parser_obj)
            .arg(&scanner_obj)
            .arg("-link")
            .arg(format!("-out:{}", output_path.to_string_lossy()));
        run_compiler(lang, link_cmd)
    } else {
        if !cfg!(windows) {
            cpp_cmd.arg("-fPIC");
        }
        cpp_cmd
            .arg("-c")
            .arg(scanner_cpp)
            .arg("-o")
            .arg(&scanner_obj);
        run_compiler(lang, cpp_cmd)?;

        let mut link_cmd = Command::new(cpp_compiler.path());
        for (k, v) in cpp_compiler.get_envs() {
            link_cmd.env(k, v);
        }
        if cfg!(any(target_os = "macos", target_os = "ios")) {
            link_cmd.arg("-dynamiclib");
        } else {
            link_cmd.arg("-shared");
        }
        link_cmd
            .arg(&parser_obj)
            .arg(&scanner_obj)
            .arg("-o")
            .arg(output_path);
        run_compiler(lang, link_cmd)
    }
}

/// Parses `; inherits: a,b,(c)` from the first line of a Tree-sitter query file.
pub fn parse_query_inherits(src: &str) -> Vec<String> {
    let Some(first_line) = src.lines().next() else {
        return Vec::new();
    };
    let trimmed = first_line.trim();
    let Some(rest) = trimmed.strip_prefix("; inherits:") else {
        return Vec::new();
    };
    rest.split(',')
        .map(|s| s.trim().trim_matches(|c| c == '(' || c == ')'))
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

/// Downloads all `.scm` query files for `lang` from `queries_repo` into `query_dir/<lang>/`,
/// recursively fetching any `; inherits:` parent languages.
pub fn download_queries_for_language(
    lang: &str,
    query_dir: &Path,
    queries_repo: &str,
    queries_branch: &str,
) -> Result<usize> {
    let mut visited = HashSet::new();
    download_queries_recursive(lang, query_dir, queries_repo, queries_branch, &mut visited)
}

fn download_queries_recursive(
    lang: &str,
    query_dir: &Path,
    queries_repo: &str,
    queries_branch: &str,
    visited: &mut HashSet<String>,
) -> Result<usize> {
    if !visited.insert(lang.to_string()) {
        return Ok(0);
    }

    let lang_dir = query_dir.join(lang);
    let mut count = 0usize;
    let mut inherited_langs = Vec::new();

    for file in QUERY_FILES {
        let url = format!(
            "https://raw.githubusercontent.com/{queries_repo}/{queries_branch}/runtime/queries/{lang}/{file}"
        );
        let mut fetched = http_get_bytes(&url)?;
        if fetched.is_none() && *file == "textobjects.scm" {
            let main_url = format!(
                "https://raw.githubusercontent.com/nvim-treesitter/nvim-treesitter-textobjects/main/runtime/queries/{lang}/textobjects.scm"
            );
            fetched = http_get_bytes(&main_url)?;
            if fetched.is_none() {
                let legacy_url = format!(
                    "https://raw.githubusercontent.com/nvim-treesitter/nvim-treesitter-textobjects/master/queries/{lang}/textobjects.scm"
                );
                fetched = http_get_bytes(&legacy_url)?;
            }
        }
        if let Some(bytes) = fetched {
            fs::create_dir_all(&lang_dir)?;
            fs::write(lang_dir.join(file), &bytes)?;
            count += 1;
            if let Ok(text) = std::str::from_utf8(&bytes) {
                for parent in parse_query_inherits(text) {
                    if !inherited_langs.contains(&parent) {
                        inherited_langs.push(parent);
                    }
                }
            }
        }
    }

    for parent in inherited_langs {
        count +=
            download_queries_recursive(&parent, query_dir, queries_repo, queries_branch, visited)?;
    }

    Ok(count)
}

/// Downloads, compiles, and installs a Tree-sitter parser and its queries.
pub fn install_language<F>(
    spec: &ParserSpec,
    parser_dir: &Path,
    query_dir: &Path,
    cache_dir: &Path,
    queries_repo: &str,
    queries_branch: &str,
    mut on_event: F,
) -> Result<(PathBuf, usize)>
where
    F: FnMut(InstallEvent),
{
    let lang = spec.name.clone();
    let emit_stage = |on_event: &mut F, stage: &str| {
        on_event(InstallEvent::Progress {
            lang: lang.clone(),
            stage: stage.to_string(),
        });
    };

    emit_stage(&mut on_event, "Downloading parser source...");
    let urls = archive_urls_for(spec)?;
    let build_dir = cache_dir.join("build").join(&spec.name);
    let repo_dir = download_and_extract_tarball(&urls, &build_dir)
        .with_context(|| format!("failed to download parser source for {}", spec.name))?;

    let src_dir = match &spec.location {
        Some(loc) if !loc.is_empty() => repo_dir.join(loc).join("src"),
        _ => repo_dir.join("src"),
    };

    emit_stage(&mut on_event, "Compiling parser...");
    let output_path = parser_dir.join(format!("{}.{}", spec.name, parser_lib_extension()));
    compile_parser_from_source(&spec.name, &src_dir, &output_path)?;

    // Clean up extracted source tree after successful compilation.
    let _ = fs::remove_dir_all(&build_dir);

    emit_stage(&mut on_event, "Downloading queries...");
    let query_files =
        download_queries_for_language(&spec.name, query_dir, queries_repo, queries_branch)?;

    on_event(InstallEvent::Completed {
        lang: spec.name.clone(),
        parser_path: output_path.clone(),
        query_files,
    });
    Ok((output_path, query_files))
}

/// Removes an installed parser shared library and its downloaded queries directory.
pub fn uninstall_language(lang: &str, parser_dir: &Path, query_dir: &Path) -> Result<bool> {
    let mut removed = false;
    for ext in ["dll", "so", "dylib"] {
        let p = parser_dir.join(format!("{lang}.{ext}"));
        if p.is_file() {
            fs::remove_file(&p)?;
            removed = true;
        }
    }
    let qdir = query_dir.join(lang);
    if qdir.is_dir() {
        fs::remove_dir_all(&qdir)?;
        removed = true;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nvim_treesitter_parsers_lua() {
        let sample = r#"
return {
  rust = {
    install_info = {
      url = 'https://github.com/tree-sitter/tree-sitter-rust',
      revision = 'abc123',
    },
    maintainers = { '@someone' },
  },
  tsx = {
    install_info = {
      url = "https://github.com/tree-sitter/tree-sitter-typescript",
      location = "tsx",
      revision = "def456",
      generate = true,
    },
  },
  ['c_sharp'] = {
    install_info = {
      url = 'https://github.com/tree-sitter/tree-sitter-c-sharp',
      branch = 'master',
    },
  },
}
"#;
        let specs = parse_parsers_lua(sample);
        assert_eq!(specs.len(), 3);
        assert_eq!(specs[0].name, "c_sharp");
        assert_eq!(specs[0].branch.as_deref(), Some("master"));
        assert_eq!(specs[1].name, "rust");
        assert_eq!(
            specs[1].url,
            "https://github.com/tree-sitter/tree-sitter-rust"
        );
        assert_eq!(specs[1].revision.as_deref(), Some("abc123"));
        assert!(!specs[1].generate);
        assert_eq!(specs[2].name, "tsx");
        assert_eq!(specs[2].location.as_deref(), Some("tsx"));
        assert!(specs[2].generate);
    }

    #[test]
    fn builds_archive_urls_for_github_and_gitlab() {
        let gh = ParserSpec {
            name: "rust".into(),
            url: "https://github.com/tree-sitter/tree-sitter-rust.git".into(),
            revision: Some("deadbeef".into()),
            branch: None,
            location: None,
            generate: false,
        };
        assert_eq!(
            archive_urls_for(&gh).unwrap(),
            vec!["https://github.com/tree-sitter/tree-sitter-rust/archive/deadbeef.tar.gz"]
        );

        let gl = ParserSpec {
            name: "foo".into(),
            url: "https://gitlab.com/org/tree-sitter-foo".into(),
            revision: Some("v1".into()),
            branch: None,
            location: None,
            generate: false,
        };
        assert_eq!(
            archive_urls_for(&gl).unwrap(),
            vec!["https://gitlab.com/org/tree-sitter-foo/-/archive/v1/tree-sitter-foo-v1.tar.gz"]
        );
    }

    #[test]
    fn parses_query_inherits_header() {
        assert_eq!(
            parse_query_inherits("; inherits: ecma, jsx, (typescript)\n(identifier) @variable\n"),
            vec!["ecma", "jsx", "typescript"]
        );
        assert!(parse_query_inherits("(identifier) @variable\n").is_empty());
    }

    #[test]
    #[ignore = "requires internet access and a C compiler"]
    fn live_install_and_highlight_json_parser() {
        let root = std::env::temp_dir().join("vee-ts-live-test");
        let _ = fs::remove_dir_all(&root);
        let parser_dir = root.join("parsers");
        let query_dir = root.join("queries");
        let cache_dir = root.join("cache");

        let catalog =
            fetch_and_cache_catalog(&cache_dir, DEFAULT_QUERIES_REPO, DEFAULT_QUERIES_BRANCH)
                .expect("catalog fetch should succeed");
        assert!(catalog.len() > 100, "expected >100 languages in catalog");
        let json_spec = catalog
            .iter()
            .find(|s| s.name == "json")
            .expect("json parser should exist in catalog");

        let mut stages = Vec::new();
        let (parser_path, query_files) = install_language(
            json_spec,
            &parser_dir,
            &query_dir,
            &cache_dir,
            DEFAULT_QUERIES_REPO,
            DEFAULT_QUERIES_BRANCH,
            |ev| {
                if let InstallEvent::Progress { stage, .. } = ev {
                    stages.push(stage);
                }
            },
        )
        .expect("json install should succeed");

        assert!(parser_path.is_file());
        assert!(query_files >= 1);
        assert!(query_dir.join("json/highlights.scm").is_file());

        let reg = crate::SyntaxRegistry::with_config(crate::SyntaxConfig {
            ensure_installed: vec!["json".into()],
            parser_dirs: vec![parser_dir.clone()],
            query_dirs: vec![query_dir.clone()],
        });
        let spans = reg.highlight_str("json", "{\"hello\": [1, true, null]}");
        assert!(
            !spans.is_empty(),
            "expected non-empty highlights from freshly installed json parser"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
