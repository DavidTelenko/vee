use std::borrow::Cow;
use std::path::Path;

mod data {
    include!(concat!(env!("OUT_DIR"), "/language_data.rs"));
}

pub use data::TREESITTER_LANGUAGES;

/// Returns the sorted slice of all installable Tree-sitter language identifiers.
pub fn supported_languages() -> &'static [&'static str] {
    data::TREESITTER_LANGUAGES
}

#[inline]
fn lookup_pair(table: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    table
        .binary_search_by_key(&key, |&(k, _)| k)
        .ok()
        .map(|idx| table[idx].1)
}

#[inline]
fn lookup_language(name: &str) -> Option<&'static str> {
    data::TREESITTER_LANGUAGES
        .binary_search(&name)
        .ok()
        .map(|idx| data::TREESITTER_LANGUAGES[idx])
}

/// Detects the canonical Tree-sitter language identifier for a file path based on exact
/// filenames, filename prefix/compound-extension patterns, parent directory context, and
/// file extensions (case-sensitive first, then ASCII-lowercase fallback).
pub fn detect_language_from_path(path: &Path) -> Option<&'static str> {
    let file_name = path.file_name().and_then(|n| n.to_str());
    if let Some(name) = file_name {
        if let Some(lang) = lookup_pair(data::FILENAME_TO_LANGUAGE, name) {
            return Some(lang);
        }
        if name.bytes().any(|b| b.is_ascii_uppercase()) {
            let lower = name.to_ascii_lowercase();
            if let Some(lang) = lookup_pair(data::FILENAME_TO_LANGUAGE, &lower) {
                return Some(lang);
            }
        }
        if let Some(lang) = detect_from_filename_pattern(name) {
            return Some(lang);
        }
        if let Some(lang) = detect_from_path_context(path, name) {
            return Some(lang);
        }
    }

    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        if let Some(lang) = lookup_pair(data::EXTENSION_TO_LANGUAGE, ext) {
            return Some(lang);
        }
        if ext.bytes().any(|b| b.is_ascii_uppercase()) {
            let lower = ext.to_ascii_lowercase();
            if let Some(lang) = lookup_pair(data::EXTENSION_TO_LANGUAGE, &lower) {
                return Some(lang);
            }
        }
    }

    if let Some(name) = file_name
        && let Some(lang) = detect_from_filename_fallback(name)
    {
        return Some(lang);
    }
    None
}

fn detect_from_filename_pattern(name: &str) -> Option<&'static str> {
    // Prefix patterns (e.g. Caddyfile.prod, Dockerfile.dev, Makefile.am, requirements-dev.txt)
    if name.starts_with("Caddyfile.") {
        return Some("caddy");
    }
    if name.starts_with("Dockerfile.") || name.starts_with("Containerfile.") {
        return Some("dockerfile");
    }
    if name.starts_with("Makefile.") || name.starts_with("GNUmakefile.") {
        return Some("make");
    }
    if name.starts_with("Justfile.") || name.starts_with("justfile.") {
        return Some("just");
    }
    if name.starts_with("Earthfile.") {
        return Some("earthfile");
    }
    if (name.starts_with("requirements-") || name.starts_with("requirements_"))
        && name.ends_with(".txt")
    {
        return Some("requirements");
    }
    if name.starts_with("hypr") && name.ends_with(".conf") {
        return Some("hyprlang");
    }

    // Compound extensions (checked before single-extension lookup)
    let lower: Cow<'_, str> = if name.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(name.to_ascii_lowercase())
    } else {
        Cow::Borrowed(name)
    };
    if lower.ends_with(".blade.php") {
        return Some("blade");
    }
    if lower.ends_with(".component.html") || lower.ends_with(".ng.html") {
        return Some("angular");
    }
    if lower.ends_with(".html.heex") || lower.ends_with(".html.leex") {
        return Some("heex");
    }
    if lower.ends_with(".html.eex") {
        return Some("eex");
    }
    if lower.ends_with(".html.erb") || lower.ends_with(".js.erb") || lower.ends_with(".xml.erb") {
        return Some("embedded_template");
    }
    if lower.ends_with(".html.twig") {
        return Some("twig");
    }
    if lower.ends_with(".d.ts") || lower.ends_with(".d.mts") || lower.ends_with(".d.cts") {
        return Some("typescript");
    }
    if lower.ends_with(".cmake.in") {
        return Some("cmake");
    }
    if lower.ends_with(".zig.zon") {
        return Some("zig");
    }
    if lower.ends_with(".gjs") {
        return Some("glimmer_javascript");
    }
    if lower.ends_with(".gts") {
        return Some("glimmer_typescript");
    }
    None
}

fn detect_from_filename_fallback(name: &str) -> Option<&'static str> {
    let lower: Cow<'_, str> = if name.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(name.to_ascii_lowercase())
    } else {
        Cow::Borrowed(name)
    };
    if lower.starts_with(".env.")
        || lower.starts_with(".env-")
        || lower.starts_with(".env_")
        || lower.starts_with(".envrc.")
    {
        return Some("bash");
    }
    None
}

fn detect_from_path_context(path: &Path, name: &str) -> Option<&'static str> {
    if name == "config"
        && let Some(parent) = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
    {
        if parent == ".git" {
            return Some("git_config");
        }
        if parent == ".ssh" {
            return Some("ssh_config");
        }
    }
    if name.ends_with(".scm")
        && path
            .components()
            .any(|c| c.as_os_str().to_str() == Some("queries"))
    {
        return Some("query");
    }
    None
}

/// Normalizes a filetype, Markdown fenced-code tag, or Tree-sitter injection language
/// identifier into its canonical `nvim-treesitter` parser name (zero-allocation when
/// matching a known language or alias).
pub fn normalize_language_id(raw: &str) -> Cow<'_, str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Cow::Borrowed("");
    }
    if !trimmed.bytes().any(|b| b.is_ascii_uppercase()) {
        if let Some(canon) = lookup_pair(data::ALIAS_TO_LANGUAGE, trimmed) {
            return Cow::Borrowed(canon);
        }
        if let Some(canon) = lookup_language(trimmed) {
            return Cow::Borrowed(canon);
        }
        return Cow::Borrowed(trimmed);
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(canon) = lookup_pair(data::ALIAS_TO_LANGUAGE, &lower) {
        return Cow::Borrowed(canon);
    }
    if let Some(canon) = lookup_language(&lower) {
        return Cow::Borrowed(canon);
    }
    Cow::Owned(lower)
}

/// Returns `(line_prefix, optional_suffix)` comment tokens for a canonical language name.
pub fn comment_tokens_for_language(lang: &str) -> Option<(&'static str, &'static str)> {
    match lang {
        "rust" | "c" | "c3" | "cpp" | "c_sharp" | "go" | "javascript" | "typescript" | "tsx"
        | "java" | "kotlin" | "swift" | "dart" | "scala" | "gleam" | "odin" | "zig" | "typst"
        | "json" | "json5" | "hjson" | "jsonnet" | "php" | "v" | "d" | "hare" | "vala" | "glsl"
        | "hlsl" | "wgsl" | "wgsl_bevy" | "slang" | "cuda" | "ispc" | "solidity" | "sway"
        | "tact" | "ralph" | "circom" | "leo" | "rescript" | "proto" | "thrift" | "smithy"
        | "typespec" | "prisma" | "groovy" | "apex" | "arduino" | "bicep" | "cue" | "fidl"
        | "fsharp" | "idl" | "koto" | "kusto" | "objc" | "pioasm" | "pony" | "qmljs" | "slint"
        | "sourcepawn" | "squirrel" | "supercollider" | "systemverilog" | "templ" | "wit"
        | "wing" | "ziggy" | "ziggy_schema" | "ron" | "kdl" | "scss" | "styled" | "cairo"
        | "inko" => Some(("//", "")),
        "python" | "bash" | "zsh" | "fish" | "nu" | "yaml" | "toml" | "elixir" | "ruby"
        | "perl" | "r" | "julia" | "nim" | "caddy" | "dockerfile" | "make" | "cmake" | "just"
        | "nix" | "hcl" | "terraform" | "graphql" | "starlark" | "meson" | "ninja" | "awk"
        | "tcl" | "puppet" | "gitignore" | "gitattributes" | "git_config" | "git_rebase"
        | "gitcommit" | "editorconfig" | "ssh_config" | "tmux" | "kitty" | "nginx" | "hyprlang"
        | "requirements" | "pymanifest" | "snakemake" | "earthfile" | "bitbake" | "bpftrace"
        | "capnp" | "cylc" | "desktop" | "elvish" | "gdscript" | "gn" | "gnuplot" | "hocon"
        | "http" | "hurl" | "ini" | "jq" | "kcl" | "kconfig" | "muttrc" | "nickel" | "passwd"
        | "po" | "properties" | "prql" | "rbs" | "readline" | "rego" | "rifleconf" | "robot"
        | "robots_txt" | "roc" | "scfg" | "sparql" | "sproto" | "sxhkdrc" | "systemtap"
        | "textproto" | "turtle" | "vhs" | "vrl" | "zathurarc" | "udev" => Some(("#", "")),
        "lua" | "luau" | "teal" | "sql" | "haskell" | "elm" | "purescript" | "ada" | "agda"
        | "idris" | "vhdl" | "dhall" | "unison" | "tlaplus" | "gren" => Some(("--", "")),
        "clojure" | "commonlisp" | "scheme" | "racket" | "fennel" | "query" | "asm" | "nasm"
        | "llvm" | "yuck" | "janet_simple" | "bass" | "xcompose" => Some((";", "")),
        "erlang" | "latex" | "bibtex" | "matlab" | "prolog" | "problog" => Some(("%", "")),
        "vim" => Some(("\"", "")),
        "html" | "xml" | "svelte" | "vue" | "astro" | "angular" | "markdown" | "djot"
        | "superhtml" | "wxml" | "dtd" => Some(("<!--", "-->")),
        "css" | "rasi" | "linkerscript" | "tablegen" => Some(("/*", "*/")),
        "ocaml" | "ocaml_interface" | "pascal" => Some(("(*", "*)")),
        "blade" => Some(("{{--", "--}}")),
        "jinja" | "twig" | "tera" | "htmldjango" => Some(("{#", "#}")),
        "fortran" | "xresources" => Some(("!", "")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_tables_are_sorted_unique_and_valid() {
        for win in data::TREESITTER_LANGUAGES.windows(2) {
            assert!(
                win[0] < win[1],
                "TREESITTER_LANGUAGES not strictly sorted: {:?} >= {:?}",
                win[0],
                win[1]
            );
        }
        let check_pairs = |name: &str, table: &[(&str, &str)]| {
            for win in table.windows(2) {
                assert!(
                    win[0].0 < win[1].0,
                    "{name} not strictly sorted: {:?} >= {:?}",
                    win[0].0,
                    win[1].0
                );
            }
            for &(k, v) in table {
                assert!(
                    lookup_language(v).is_some(),
                    "{name} maps {k:?} to unknown parser {v:?}"
                );
            }
        };
        check_pairs("FILENAME_TO_LANGUAGE", data::FILENAME_TO_LANGUAGE);
        check_pairs("EXTENSION_TO_LANGUAGE", data::EXTENSION_TO_LANGUAGE);
        check_pairs("ALIAS_TO_LANGUAGE", data::ALIAS_TO_LANGUAGE);
        assert!(data::TREESITTER_LANGUAGES.len() >= 300);
    }

    #[test]
    fn detect_language_covers_extensions_filenames_and_compounds() {
        let cases = [
            // Core languages
            ("src/main.rs", Some("rust")),
            ("app.py", Some("python")),
            ("types.pyi", Some("python")),
            ("index.js", Some("javascript")),
            ("App.jsx", Some("javascript")),
            ("mod.ts", Some("typescript")),
            ("types.d.ts", Some("typescript")),
            ("App.tsx", Some("tsx")),
            ("config.jsonc", Some("json")),
            ("Cargo.toml", Some("toml")),
            ("Cargo.lock", Some("toml")),
            ("main.c", Some("c")),
            ("header.h", Some("c")),
            ("main.cpp", Some("cpp")),
            ("main.C", Some("cpp")),
            ("main.c3", Some("c3")),
            ("main.go", Some("go")),
            ("go.mod", Some("gomod")),
            ("go.sum", Some("gosum")),
            ("go.work", Some("gowork")),
            ("build.zig", Some("zig")),
            ("build.zig.zon", Some("zig")),
            // Newly supported languages
            ("Program.cs", Some("c_sharp")),
            ("Main.java", Some("java")),
            ("Main.kt", Some("kotlin")),
            ("build.gradle.kts", Some("kotlin")),
            ("App.swift", Some("swift")),
            ("main.dart", Some("dart")),
            ("server.rb", Some("ruby")),
            ("Gemfile", Some("ruby")),
            ("index.php", Some("php")),
            ("welcome.blade.php", Some("blade")),
            ("app.component.html", Some("angular")),
            ("page.html.heex", Some("heex")),
            ("page.html.eex", Some("eex")),
            ("page.html.erb", Some("embedded_template")),
            ("page.vue", Some("vue")),
            ("page.astro", Some("astro")),
            ("page.svelte", Some("svelte")),
            ("flake.nix", Some("nix")),
            ("main.tf", Some("terraform")),
            ("vars.tfvars", Some("terraform")),
            ("schema.prisma", Some("prisma")),
            ("service.proto", Some("proto")),
            ("query.graphql", Some("graphql")),
            ("style.scss", Some("scss")),
            ("shader.wgsl", Some("wgsl")),
            ("shader.glsl", Some("glsl")),
            ("shader.hlsl", Some("hlsl")),
            ("kernel.cu", Some("cuda")),
            ("Lib.hs", Some("haskell")),
            ("lib.ml", Some("ocaml")),
            ("lib.mli", Some("ocaml_interface")),
            ("core.clj", Some("clojure")),
            ("App.scala", Some("scala")),
            ("main.fs", Some("fsharp")),
            ("script.jl", Some("julia")),
            ("analysis.R", Some("r")),
            ("script.fish", Some("fish")),
            ("script.zsh", Some("zsh")),
            ("script.sh", Some("bash")),
            (".env", Some("bash")),
            (".ENV", Some("bash")),
            ("config/.env", Some("bash")),
            (".env.local", Some("bash")),
            (".env.example", Some("bash")),
            (".env.development", Some("bash")),
            (".env.production.local", Some("bash")),
            (".ENV.local", Some("bash")),
            (".env-example", Some("bash")),
            (".env_local", Some("bash")),
            ("prod.env", Some("bash")),
            ("app.ENV", Some("bash")),
            (".envrc", Some("bash")),
            (".envrc.local", Some("bash")),
            ("project.envrc", Some("bash")),
            (".env.json", Some("json")),
            (".env.yaml", Some("yaml")),
            (".env.toml", Some("toml")),
            (".env.d.ts", Some("typescript")),
            (".env.zsh", Some("zsh")),
            (".env.fish", Some("fish")),
            (".environment", None),
            ("script.ps1", Some("powershell")),
            ("config.kdl", Some("kdl")),
            ("config.ron", Some("ron")),
            ("doc.typ", Some("typst")),
            ("doc.tex", Some("latex")),
            ("refs.bib", Some("bibtex")),
            ("notes.dj", Some("djot")),
            ("api.hurl", Some("hurl")),
            ("world.wit", Some("wit")),
            ("ui.slint", Some("slint")),
            ("page.templ", Some("templ")),
            ("Contract.sol", Some("solidity")),
            // Exact filenames & prefixes
            ("Dockerfile", Some("dockerfile")),
            ("Dockerfile.prod", Some("dockerfile")),
            ("Containerfile", Some("dockerfile")),
            ("Makefile", Some("make")),
            ("Makefile.am", Some("make")),
            ("CMakeLists.txt", Some("cmake")),
            ("Justfile", Some("just")),
            ("justfile", Some("just")),
            ("Caddyfile", Some("caddy")),
            ("Caddyfile.local", Some("caddy")),
            ("Earthfile", Some("earthfile")),
            (".gitignore", Some("gitignore")),
            (".gitattributes", Some("gitattributes")),
            (".gitconfig", Some("git_config")),
            (".git/config", Some("git_config")),
            (".ssh/config", Some("ssh_config")),
            ("COMMIT_EDITMSG", Some("gitcommit")),
            ("git-rebase-todo", Some("git_rebase")),
            (".editorconfig", Some("editorconfig")),
            ("meson.build", Some("meson")),
            ("requirements.txt", Some("requirements")),
            ("requirements-dev.txt", Some("requirements")),
            ("robots.txt", Some("robots_txt")),
            ("todo.txt", Some("todotxt")),
            ("hyprland.conf", Some("hyprlang")),
            ("hypridle.conf", Some("hyprlang")),
            ("queries/rust/highlights.scm", Some("query")),
            ("src/foo.scm", Some("scheme")),
            ("README.unknown_ext_xyz", None),
        ];

        for (path, expected) in cases {
            assert_eq!(
                detect_language_from_path(Path::new(path)),
                expected,
                "path={path}"
            );
        }
    }

    #[test]
    fn normalize_language_id_resolves_aliases_and_preserves_custom() {
        assert_eq!(normalize_language_id("rs"), "rust");
        assert_eq!(normalize_language_id("RS"), "rust");
        assert_eq!(normalize_language_id("py"), "python");
        assert_eq!(normalize_language_id("typescriptreact"), "tsx");
        assert_eq!(normalize_language_id("javascriptreact"), "javascript");
        assert_eq!(normalize_language_id("csharp"), "c_sharp");
        assert_eq!(normalize_language_id("cs"), "c_sharp");
        assert_eq!(normalize_language_id("c++"), "cpp");
        assert_eq!(normalize_language_id("sh"), "bash");
        assert_eq!(normalize_language_id("env"), "bash");
        assert_eq!(normalize_language_id("dotenv"), "bash");
        assert_eq!(normalize_language_id("DOTENV"), "bash");
        assert_eq!(normalize_language_id("zsh"), "zsh");
        assert_eq!(normalize_language_id("golang"), "go");
        assert_eq!(normalize_language_id("tex"), "latex");
        assert_eq!(normalize_language_id("ps1"), "powershell");
        assert_eq!(normalize_language_id("docker"), "dockerfile");
        assert_eq!(normalize_language_id("gitconfig"), "git_config");
        assert_eq!(normalize_language_id("  MyCustomLang  "), "mycustomlang");
        assert_eq!(normalize_language_id(""), "");
    }

    #[test]
    fn comment_tokens_cover_diverse_languages() {
        assert_eq!(comment_tokens_for_language("rust"), Some(("//", "")));
        assert_eq!(comment_tokens_for_language("c_sharp"), Some(("//", "")));
        assert_eq!(comment_tokens_for_language("python"), Some(("#", "")));
        assert_eq!(comment_tokens_for_language("dockerfile"), Some(("#", "")));
        assert_eq!(comment_tokens_for_language("haskell"), Some(("--", "")));
        assert_eq!(comment_tokens_for_language("clojure"), Some((";", "")));
        assert_eq!(comment_tokens_for_language("erlang"), Some(("%", "")));
        assert_eq!(comment_tokens_for_language("ocaml"), Some(("(*", "*)")));
        assert_eq!(comment_tokens_for_language("vue"), Some(("<!--", "-->")));
        assert_eq!(comment_tokens_for_language("blade"), Some(("{{--", "--}}")));
        assert_eq!(comment_tokens_for_language("jinja"), Some(("{#", "#}")));
    }
}
