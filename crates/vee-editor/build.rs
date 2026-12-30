//! Build-time codegen for `nvim_lsp_registry.rs` directly from the vendored
//! `vendor/nvim-lspconfig/lsp/*.lua` server definitions (zero external build-dependencies).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

/// Generic runtime launchers that must only match when an argument hint is also present.
const GENERIC_LAUNCHERS: &[&str] = &[
    "dart",
    "dotnet",
    "java",
    "julia",
    "nc",
    "node",
    "npx",
    "perl",
    "powershell",
    "pwsh",
    "python",
    "python3",
    "r",
    "racket",
    "sh",
    "swipl",
];

/// Launcher `(bins, arg_hint)` rules for servers whose upstream `cmd` invokes a generic runtime.
const LAUNCHER_OVERRIDES: &[(&str, &[&str], Option<&str>)] = &[
    ("apex_ls", &["java"], Some("ApexLanguageServerLauncher")),
    ("dartls", &["dart"], Some("language-server")),
    ("flow", &["flow"], None),
    (
        "fsharp_language_server",
        &["dotnet"],
        Some("FSharpLanguageServer.dll"),
    ),
    ("hhvm", &["hh_client"], None),
    ("julials", &["julia"], Some("LanguageServer")),
    (
        "msbuild_project_tools_server",
        &["dotnet"],
        Some("MSBuildProjectTools.LanguageServer"),
    ),
    ("perlls", &["perl"], Some("Perl::LanguageServer")),
    (
        "powershell_es",
        &["pwsh", "powershell"],
        Some("PowerShellEditorServices"),
    ),
    ("prolog_ls", &["swipl"], Some("lsp_server")),
    ("r_language_server", &["r"], Some("languageserver")),
    ("racket_langserver", &["racket"], Some("racket-langserver")),
    ("turtle_ls", &["turtle-language-server"], None),
    (
        "tvm_ffi_navigator",
        &["python", "python3"],
        Some("ffi_navigator.langserver"),
    ),
    ("vespa_ls", &["java"], Some("vespa-language-server")),
];

/// Well-known standalone LSP binary aliases (e.g. Mason/distro wrapper executables) that do not
/// appear verbatim in `nvim-lspconfig`'s primary `cmd` table.
const EXTRA_BIN_ALIASES: &[(&str, &[&str])] = &[
    ("bicep", &["bicep-lsp"]),
    ("bsl_ls", &["bsl-language-server"]),
    ("c3_lsp", &["c3-lsp"]),
    ("elixirls", &["language_server.sh"]),
    ("gh_actions_ls", &["actions-languageserver"]),
    ("hls", &["haskell-language-server"]),
    ("julials", &["julia-lsp"]),
    ("prolog_ls", &["prolog-lsp"]),
    ("r_language_server", &["r-languageserver"]),
    ("raku_navigator", &["raku-navigator"]),
    (
        "roslyn_ls",
        &[
            "roslyn",
            "roslyn-language-server",
            "Microsoft.CodeAnalysis.LanguageServer",
        ],
    ),
    ("stylelint_lsp", &["stylelint-lsp"]),
    ("tsc", &["tsgo"]),
    ("vespa_ls", &["vespa-language-server"]),
    ("visualforce_ls", &["visualforce-language-server"]),
    ("vls", &["vls"]),
];

/// Expected binary collisions: deprecated aliases or servers intentionally sharing a multi-mode
/// binary (disambiguated by filetypes or identical specs).
const ALLOWED_BIN_COLLISIONS: &[&[&str]] = &[
    &["pony_language_server", "pony_lsp"],
    &["systemd_ls", "systemd_lsp"],
    &["tsc", "tsgo"],
    &["volar", "vue_ls"],
    &["vscoqtop", "vsrocq"],
    &["ziggy", "ziggy_schema"],
];

const SHARED_CONSTS_RS: &str = r#"
const NODE_LOCKS: &[&str] = &[
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "bun.lock",
];
const NODE_AND_DENO_LOCKS: &[&str] = &[
    "package-lock.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "bun.lock",
    "deno.lock",
];
const PACKAGE_JSONS: &[&str] = &["package.json", "package.json5"];
const DENO_ALL: &[&str] = &["deno.json", "deno.jsonc", "deno.lock"];
const DENO_CONFIGS: &[&str] = &["deno.json", "deno.jsonc"];
const DENO_LOCK: &[&str] = &["deno.lock"];
const WORKFLOW_DIRS: &[&str] = &[
    "/.github/workflows",
    "/.forgejo/workflows",
    "/.gitea/workflows",
];
const BIOME_CONFIGS: &[&str] = &["biome.json", "biome.jsonc", ".biome.json", ".biome.jsonc"];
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
const STYLELINT_CONFIGS: &[&str] = &[
    ".stylelintrc",
    ".stylelintrc.mjs",
    ".stylelintrc.cjs",
    ".stylelintrc.js",
    ".stylelintrc.json",
    ".stylelintrc.yaml",
    ".stylelintrc.yml",
    "stylelint.config.mjs",
    "stylelint.config.cjs",
    "stylelint.config.js",
    "stylelint.config.ts",
];
const TAILWIND_MARKERS: &[&str] = &[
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
    ".git",
];
const MESON_ROOT_MARKERS: &[StaticMarker] = &[
    StaticMarker::FileContent {
        files: &["meson.build"],
        check: FileContentCheck::FirstCodeLinePrefix("project("),
    },
    S(".git"),
];
const NODE_NON_DENO_MARKERS: &[StaticMarker] = &[G(NODE_LOCKS), G(&[".git"])];
const NODE_NON_DENO_EXCLUSION: RootExclusion = RootExclusion::CloserThanRoot {
    strict: DENO_LOCK,
    non_strict: DENO_CONFIGS,
};
"#;

#[derive(Clone)]
struct CustomRule {
    markers_rs: &'static str,
    path_gate_rs: &'static str,
    exclusion_rs: &'static str,
    in_root_gate_rs: &'static str,
    post_process_rs: &'static str,
    fallback_rs: &'static str,
    workspace_required: bool,
}

impl CustomRule {
    const fn base(markers_rs: &'static str, workspace_required: bool) -> Self {
        Self {
            markers_rs,
            path_gate_rs: "None",
            exclusion_rs: "None",
            in_root_gate_rs: "None",
            post_process_rs: "RootPostProcess::None",
            fallback_rs: "RootFallback::Workspace",
            workspace_required,
        }
    }
}

/// Declarative root rules for `nvim-lspconfig` servers whose Lua `root_dir` cannot be reduced to
/// a single flat `util.root_pattern(...)` or standard Node-non-Deno pattern.
fn custom_root_rule(name: &str) -> Option<CustomRule> {
    Some(match name {
        "biome" => CustomRule {
            in_root_gate_rs: r#"Some(InRootGate { names: BIOME_CONFIGS, content: &[(PACKAGE_JSONS, FileContentCheck::ContainsAny(&["biomejs"]))] })"#,
            ..CustomRule::base(
                r#"&[G(NODE_AND_DENO_LOCKS), G(BIOME_CONFIGS), G(&[".git"])]"#,
                true,
            )
        },
        "css_variables" => CustomRule::base("NODE_NON_DENO_MARKERS", false),
        "dbt" => CustomRule::base(
            r#"&[StaticMarker::Outermost { marker: "dbt_project.yml", content: None, max_levels: None }]"#,
            true,
        ),
        "denols" => CustomRule {
            exclusion_rs: "Some(RootExclusion::RequireCloserThan { strict: DENO_LOCK, non_strict: DENO_CONFIGS, competitors: NODE_LOCKS })",
            ..CustomRule::base(
                r#"&[G(&["deno.lock", "deno.json", "deno.jsonc"]), G(&[".git"])]"#,
                true,
            )
        },
        "elixirls" | "expert" => CustomRule::base(
            r#"&[StaticMarker::Outermost { marker: "mix.exs", content: None, max_levels: Some(2) }]"#,
            false,
        ),
        "elmls" => CustomRule {
            path_gate_rs: r#"Some(PathGate::FileSuffix(&[".elm", "/elm.json"]))"#,
            ..CustomRule::base(r#"&[S("elm.json")]"#, false)
        },
        "eslint" => CustomRule {
            exclusion_rs: "Some(RootExclusion::AnyAncestor(DENO_ALL))",
            in_root_gate_rs: r#"Some(InRootGate { names: ESLINT_CONFIGS, content: &[(PACKAGE_JSONS, FileContentCheck::ContainsAny(&["eslintConfig"]))] })"#,
            ..CustomRule::base("NODE_NON_DENO_MARKERS", true)
        },
        "fennel_ls" => CustomRule::base(r#"&[S("flsproject.fnl"), S(".git")]"#, false),
        "foam_ls" => CustomRule {
            fallback_rs: "RootFallback::FileDir",
            ..CustomRule::base(r#"&[S("system/controlDict"), S(".git")]"#, false)
        },
        "gh_actions_ls" => CustomRule {
            path_gate_rs: "Some(PathGate::ParentSuffix(WORKFLOW_DIRS))",
            fallback_rs: "RootFallback::FileDir",
            ..CustomRule::base("&[]", true)
        },
        "gopls" => CustomRule::base(r#"&[S("go.work"), S("go.mod"), S(".git")]"#, false),
        "laravel_lsp" => CustomRule::base(r#"&[S("artisan")]"#, true),
        "lean3ls" => CustomRule::base(
            r#"&[G(&["leanpkg.toml", "leanpkg.path"]), StaticMarker::PathSegment("/lean/library"), S(".git")]"#,
            false,
        ),
        "matlab_ls" => CustomRule::base(r#"&[S(".git")]"#, false),
        "mesonlsp" | "muon" | "vala_ls" => CustomRule::base("MESON_ROOT_MARKERS", false),
        "nushell" => CustomRule {
            fallback_rs: "RootFallback::FileDir",
            ..CustomRule::base(r#"&[S(".git")]"#, false)
        },
        "ols" => CustomRule::base(r#"&[S("ols.json"), S(".git"), S("*.odin")]"#, false),
        "oxfmt" => CustomRule::base(
            r#"&[StaticMarker::AnyOf { names: &[".oxfmtrc.json", ".oxfmtrc.jsonc", "oxfmt.config.ts"], content: &[(PACKAGE_JSONS, FileContentCheck::ContainsAny(&["oxfmt", "vite-plus"])), (&["vite.config.ts"], FileContentCheck::ContainsAll(&["vite-plus", "fmt:"])),] }]"#,
            true,
        ),
        "oxlint" => CustomRule::base(
            r#"&[StaticMarker::AnyOf { names: &[".oxlintrc.json", ".oxlintrc.jsonc", "oxlint.config.ts"], content: &[(PACKAGE_JSONS, FileContentCheck::ContainsAny(&["oxlint", "vite-plus"])), (&["vite.config.ts"], FileContentCheck::ContainsAll(&["vite-plus", "lint:"])),] }]"#,
            true,
        ),
        "phan" | "phptools" | "smarty_ls" => CustomRule {
            post_process_rs: "RootPostProcess::PreferWorkspaceIfDescendant",
            ..CustomRule::base(r#"&[S("composer.json"), S(".git")]"#, true)
        },
        "r_language_server" | "rnix" => CustomRule {
            fallback_rs: "RootFallback::HomeDir",
            ..CustomRule::base(r#"&[S(".git")]"#, false)
        },
        "roslyn_ls" => CustomRule::base(r#"&[G(&["*.sln", "*.slnx"]), G(&["*.csproj"])]"#, true),
        "rust_analyzer" => CustomRule::base(
            r#"&[StaticMarker::Outermost { marker: "Cargo.toml", content: Some(FileContentCheck::TomlSection("workspace")), max_levels: None }, S("Cargo.toml"), S("rust-project.json"), S(".git")]"#,
            false,
        ),
        "rust_glancer" => CustomRule {
            fallback_rs: "RootFallback::FileDir",
            ..CustomRule::base(
                r#"&[StaticMarker::Outermost { marker: "Cargo.toml", content: Some(FileContentCheck::TomlSection("workspace")), max_levels: None }, S("Cargo.toml")]"#,
                false,
            )
        },
        "stylelint_lsp" => CustomRule {
            exclusion_rs: "Some(RootExclusion::AnyAncestor(DENO_ALL))",
            in_root_gate_rs: r#"Some(InRootGate { names: STYLELINT_CONFIGS, content: &[(PACKAGE_JSONS, FileContentCheck::ContainsAny(&["stylelintConfig"]))] })"#,
            ..CustomRule::base("NODE_NON_DENO_MARKERS", true)
        },
        "svelte" => CustomRule::base(r#"&[G(NODE_AND_DENO_LOCKS), G(&[".git"])]"#, false),
        "tailwindcss" => CustomRule::base(
            r#"&[StaticMarker::AnyOf { names: TAILWIND_MARKERS, content: &[(PACKAGE_JSONS, FileContentCheck::ContainsAny(&["tailwindcss"])), (&["mix.lock", "Gemfile.lock"], FileContentCheck::ContainsAny(&["tailwind"])),] }]"#,
            true,
        ),
        "termux_language_server" => CustomRule {
            post_process_rs: r#"RootPostProcess::ExpandToMarker(".git")"#,
            ..CustomRule::base(
                r#"&[S("build.sh"), S("*.subpackage.sh"), S("PKGBUILD"), S("makepkg.conf"), S("*.install"), S("make.conf"), S("color.map"), S("*.ebuild"), S("*.eclass")]"#,
                true,
            )
        },
        "vectorcode_server" => CustomRule::base(r#"&[S(".vectorcode"), S(".git")]"#, false),
        "zizmor" => CustomRule {
            path_gate_rs: r#"Some(PathGate::ParentOrPathSuffix { parent_suffixes: WORKFLOW_DIRS, path_suffixes: &["/.github/dependabot.yml", "/.github/dependabot.yaml", "/action.yml", "/action.yaml"] })"#,
            fallback_rs: "RootFallback::FileDir",
            ..CustomRule::base(
                r#"&[S(".github/zizmor.yml"), S(".github/zizmor.yaml"), S("zizmor.yml"), S("zizmor.yaml"), S(".github/"), S(".git")]"#,
                false,
            )
        },
        _ => return None,
    })
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum MarkerItem {
    Single(String),
    Group(Vec<String>),
}

#[derive(Clone)]
struct ServerSpec {
    name: String,
    bins: Vec<String>,
    launcher: Option<(Vec<String>, String)>,
    filetypes: Vec<String>,
    markers_rs: String,
    path_gate_rs: String,
    exclusion_rs: String,
    in_root_gate_rs: String,
    post_process_rs: String,
    fallback_rs: String,
    workspace_required: bool,
}

fn main() {
    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR set by cargo"));
    let lsp_dir = manifest_dir.join("../../vendor/nvim-lspconfig/lsp");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", lsp_dir.display());

    if !lsp_dir.is_dir() {
        panic!(
            "Vendored nvim-lspconfig directory not found at `{}`. \
             Run `git submodule update --init --recursive`.",
            lsp_dir.display()
        );
    }

    let mut lua_files: Vec<PathBuf> = fs::read_dir(&lsp_dir)
        .expect("read vendor/nvim-lspconfig/lsp")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("lua"))
        .collect();
    lua_files.sort();

    assert!(
        !lua_files.is_empty(),
        "No .lua files found in `{}`. Run `git submodule update --init --recursive`.",
        lsp_dir.display()
    );

    let mut aliases: BTreeMap<String, String> = BTreeMap::new();
    let mut specs: BTreeMap<String, ServerSpec> = BTreeMap::new();
    let mut unhandled_root_dir: Vec<String> = Vec::new();

    for path in &lua_files {
        println!("cargo:rerun-if-changed={}", path.display());
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("valid utf-8 lua filename")
            .to_string();
        let raw =
            fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let clean = strip_lua_comments(&raw);

        if let Some(target) = detect_deprecated_alias(&clean) {
            aliases.insert(name, target);
            continue;
        }

        let ret_tbl = extract_return_table(&clean);
        let local_tables = extract_local_string_tables(&clean);
        let filetypes = extract_filetypes(&clean, ret_tbl.as_deref());
        let (mut bins, launcher) = extract_bins_and_launcher(&name, &clean, ret_tbl.as_deref());

        if let Some((_, extra)) = EXTRA_BIN_ALIASES.iter().find(|(k, _)| *k == name) {
            for &b in *extra {
                bins.push(b.to_string());
            }
        }
        bins = dedup_ci_preserve(bins);

        let root_dir_fn = extract_root_dir_fn(&clean);

        if let Some(rule) = custom_root_rule(&name) {
            specs.insert(
                name.clone(),
                ServerSpec {
                    name,
                    bins,
                    launcher,
                    filetypes,
                    markers_rs: rule.markers_rs.to_string(),
                    path_gate_rs: rule.path_gate_rs.to_string(),
                    exclusion_rs: rule.exclusion_rs.to_string(),
                    in_root_gate_rs: rule.in_root_gate_rs.to_string(),
                    post_process_rs: rule.post_process_rs.to_string(),
                    fallback_rs: rule.fallback_rs.to_string(),
                    workspace_required: rule.workspace_required,
                },
            );
        } else if let Some(fn_body) = root_dir_fn {
            if is_standard_node_non_deno_root_dir(&fn_body) {
                specs.insert(
                    name.clone(),
                    ServerSpec {
                        name,
                        bins,
                        launcher,
                        filetypes,
                        markers_rs: "NODE_NON_DENO_MARKERS".to_string(),
                        path_gate_rs: "None".to_string(),
                        exclusion_rs: "Some(NODE_NON_DENO_EXCLUSION)".to_string(),
                        in_root_gate_rs: "None".to_string(),
                        post_process_rs: "RootPostProcess::None".to_string(),
                        fallback_rs: "RootFallback::Workspace".to_string(),
                        workspace_required: false,
                    },
                );
            } else if let Some(markers) = try_parse_simple_root_pattern(&fn_body, &local_tables) {
                specs.insert(
                    name.clone(),
                    ServerSpec {
                        name,
                        bins,
                        launcher,
                        filetypes,
                        markers_rs: format_markers_rs(&markers),
                        path_gate_rs: "None".to_string(),
                        exclusion_rs: "None".to_string(),
                        in_root_gate_rs: "None".to_string(),
                        post_process_rs: "RootPostProcess::None".to_string(),
                        fallback_rs: "RootFallback::Workspace".to_string(),
                        workspace_required: extract_workspace_required(ret_tbl.as_deref()),
                    },
                );
            } else {
                unhandled_root_dir.push(name);
            }
        } else {
            let markers = parse_static_root_markers(&clean, ret_tbl.as_deref(), &local_tables);
            specs.insert(
                name.clone(),
                ServerSpec {
                    name,
                    bins,
                    launcher,
                    filetypes,
                    markers_rs: format_markers_rs(&markers),
                    path_gate_rs: "None".to_string(),
                    exclusion_rs: "None".to_string(),
                    in_root_gate_rs: "None".to_string(),
                    post_process_rs: "RootPostProcess::None".to_string(),
                    fallback_rs: "RootFallback::Workspace".to_string(),
                    workspace_required: extract_workspace_required(ret_tbl.as_deref()),
                },
            );
        }
    }

    assert!(
        unhandled_root_dir.is_empty(),
        "Unhandled custom `root_dir = function` in vendor/nvim-lspconfig/lsp/: {:?}",
        unhandled_root_dir
    );

    // Resolve deprecated aliases by inheriting target spec
    for (alias, target) in &aliases {
        let mut inherited = specs
            .get(target)
            .unwrap_or_else(|| panic!("Alias `{alias}` points to unknown server `{target}`"))
            .clone();
        inherited.name = alias.clone();
        specs.insert(alias.clone(), inherited);
    }

    // Audit binary collisions across standalone `bins`
    let mut bin_owners: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for spec in specs.values() {
        for b in &spec.bins {
            bin_owners
                .entry(b.to_ascii_lowercase())
                .or_default()
                .push(spec.name.clone());
        }
    }
    let mut unexpected_collisions = Vec::new();
    for (bin, owners) in &bin_owners {
        if owners.len() > 1 && !is_allowed_collision(owners) {
            unexpected_collisions.push((bin.clone(), owners.clone()));
        }
    }
    assert!(
        unexpected_collisions.is_empty(),
        "Unexpected binary collisions in vendor/nvim-lspconfig: {:?}",
        unexpected_collisions
    );

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR set by cargo"));
    let out_path = out_dir.join("nvim_lsp_registry.rs");
    let generated = emit_registry_rs(&specs);
    fs::write(&out_path, generated).unwrap_or_else(|e| panic!("write {}: {e}", out_path.display()));
}

fn is_allowed_collision(owners: &[String]) -> bool {
    let owner_set: BTreeSet<&str> = owners.iter().map(String::as_str).collect();
    ALLOWED_BIN_COLLISIONS.iter().any(|allowed| {
        let allowed_set: BTreeSet<&str> = allowed.iter().copied().collect();
        owner_set == allowed_set
    })
}

fn emit_registry_rs(specs: &BTreeMap<String, ServerSpec>) -> String {
    let mut out = String::with_capacity(64 * 1024);
    let _ = writeln!(
        out,
        "// @generated at build time by crates/vee-editor/build.rs from vendor/nvim-lspconfig/lsp/*.lua ({} servers).",
        specs.len()
    );
    out.push_str(
        r#"
use super::lsp_roots::{
    BuiltinLspRootSpec, FileContentCheck, InRootGate, PathGate, RootExclusion, RootFallback,
    RootPostProcess, StaticMarker,
};
use StaticMarker::{G, S};
"#,
    );
    out.push_str(SHARED_CONSTS_RS);
    out.push_str(
        r#"
const fn simple(
    name: &'static str,
    bins: &'static [&'static str],
    filetypes: &'static [&'static str],
    markers: &'static [StaticMarker],
    workspace_required: bool,
) -> BuiltinLspRootSpec {
    BuiltinLspRootSpec {
        name,
        bins,
        launcher: None,
        filetypes,
        markers,
        path_gate: None,
        exclusion: None,
        in_root_gate: None,
        post_process: RootPostProcess::None,
        fallback: RootFallback::Workspace,
        workspace_required,
    }
}

pub const BUILTIN_LSP_ROOTS: &[BuiltinLspRootSpec] = &[
"#,
    );

    for s in specs.values() {
        let is_simple = s.launcher.is_none()
            && s.path_gate_rs == "None"
            && s.exclusion_rs == "None"
            && s.in_root_gate_rs == "None"
            && s.post_process_rs == "RootPostProcess::None"
            && s.fallback_rs == "RootFallback::Workspace";
        let bins_rs = format_str_slice(&s.bins);
        let fts_rs = format_str_slice(&s.filetypes);
        if is_simple {
            let _ = writeln!(
                out,
                "    simple({:?}, {bins_rs}, {fts_rs}, {}, {}),",
                s.name, s.markers_rs, s.workspace_required
            );
        } else {
            let launcher_rs = match &s.launcher {
                Some((lbins, hint)) => format!("Some(({}, {:?}))", format_str_slice(lbins), hint),
                None => "None".to_string(),
            };
            let _ = writeln!(
                out,
                "    BuiltinLspRootSpec {{ name: {:?}, bins: {bins_rs}, launcher: {launcher_rs}, filetypes: {fts_rs}, markers: {}, path_gate: {}, exclusion: {}, in_root_gate: {}, post_process: {}, fallback: {}, workspace_required: {} }},",
                s.name,
                s.markers_rs,
                s.path_gate_rs,
                s.exclusion_rs,
                s.in_root_gate_rs,
                s.post_process_rs,
                s.fallback_rs,
                s.workspace_required
            );
        }
    }

    out.push_str("];\n");
    out
}

fn format_str_slice(items: &[String]) -> String {
    if items.is_empty() {
        return "&[]".to_string();
    }
    let mut out = String::from("&[");
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        let _ = write!(out, "{item:?}");
    }
    out.push(']');
    out
}

fn format_markers_rs(items: &[MarkerItem]) -> String {
    if items.is_empty() {
        return "&[]".to_string();
    }
    let mut out = String::from("&[");
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        match item {
            MarkerItem::Single(s) => {
                let _ = write!(out, "S({s:?})");
            }
            MarkerItem::Group(gs) => {
                let _ = write!(out, "G({})", format_str_slice(gs));
            }
        }
    }
    out.push(']');
    out
}

/// Strips Lua `--` line comments and `--[[ ... ]]` block comments while preserving string literals.
fn strip_lua_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut in_quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' && i + 1 < bytes.len() {
                let end = next_char_boundary(src, i + 1);
                out.push_str(&src[i..end]);
                i = end;
                continue;
            }
            let end = next_char_boundary(src, i);
            out.push_str(&src[i..end]);
            if b == q {
                in_quote = None;
            }
            i = end;
        } else if b == b'\'' || b == b'"' {
            in_quote = Some(b);
            out.push(b as char);
            i += 1;
        } else if b == b'-' && i + 1 < bytes.len() && bytes[i + 1] == b'-' {
            if src[i..].starts_with("--[[") {
                if let Some(rel_end) = src[i + 4..].find("]]") {
                    i = i + 4 + rel_end + 2;
                } else {
                    break;
                }
            } else if let Some(rel_nl) = src[i..].find('\n') {
                i += rel_nl;
            } else {
                break;
            }
        } else {
            let end = next_char_boundary(src, i);
            out.push_str(&src[i..end]);
            i = end;
        }
    }
    out
}

fn next_char_boundary(s: &str, idx: usize) -> usize {
    let mut end = idx + 1;
    while end < s.len() && !s.is_char_boundary(end) {
        end += 1;
    }
    end
}

fn extract_balanced_braces(src: &str, open_idx: usize) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    if bytes.get(open_idx) != Some(&b'{') {
        return None;
    }
    let mut depth = 0usize;
    let mut in_quote: Option<u8> = None;
    let mut i = open_idx;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
        } else if b == b'\'' || b == b'"' {
            in_quote = Some(b);
        } else if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some((src[open_idx..=i].to_string(), i + 1));
            }
        }
        i += 1;
    }
    None
}

fn parse_lua_string_at(src: &str, start: usize) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    let quote = *bytes.get(start)?;
    if quote != b'\'' && quote != b'"' {
        return None;
    }
    let mut out = String::new();
    let mut i = start + 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            let end = next_char_boundary(src, i + 1);
            out.push_str(&src[i + 1..end]);
            i = end;
            continue;
        }
        if b == quote {
            return Some((out, i + 1));
        }
        let end = next_char_boundary(src, i);
        out.push_str(&src[i..end]);
        i = end;
    }
    None
}

fn parse_lua_string_list(table_src: &str) -> Vec<String> {
    let bytes = table_src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if (bytes[i] == b'\'' || bytes[i] == b'"')
            && let Some((s, next)) = parse_lua_string_at(table_src, i)
        {
            out.push(s);
            i = next;
            continue;
        }
        i += 1;
    }
    out
}

fn detect_deprecated_alias(clean: &str) -> Option<String> {
    for line in clean.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("return")
            && rest.starts_with(char::is_whitespace)
            && rest.contains("vim.tbl_extend")
            && let Some(idx) = rest.find("vim.lsp.config.")
        {
            let after = &rest[idx + "vim.lsp.config.".len()..];
            let target: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !target.is_empty() {
                return Some(target);
            }
        }
    }
    None
}

fn extract_return_table(clean: &str) -> Option<String> {
    let mut last_open: Option<usize> = None;
    let mut offset = 0usize;
    for line in clean.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("return") {
            let trimmed = rest.trim_start();
            if trimmed.starts_with('{') {
                let brace_pos = offset + (line.len() - trimmed.len());
                last_open = Some(brace_pos);
            }
        }
        offset += line.len();
    }
    let open_idx = last_open?;
    extract_balanced_braces(clean, open_idx).map(|(tbl, _)| tbl)
}

fn extract_local_string_tables(clean: &str) -> BTreeMap<String, Vec<String>> {
    let mut tables = BTreeMap::new();
    let mut search_from = 0usize;
    while let Some(rel) = clean[search_from..].find("local ") {
        let pos = search_from + rel;
        search_from = pos + 6;
        // Ensure word boundary before `local`
        if pos > 0 {
            let prev = clean.as_bytes()[pos - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' {
                continue;
            }
        }
        let rest = clean[pos + 6..].trim_start();
        let ident: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if ident.is_empty() {
            continue;
        }
        let after_ident = rest[ident.len()..].trim_start();
        let Some(after_eq) = after_ident.strip_prefix('=') else {
            continue;
        };
        let after_eq_trimmed = after_eq.trim_start();
        if !after_eq_trimmed.starts_with('{') {
            continue;
        }
        let brace_offset = clean.len() - after_eq_trimmed.len();
        let Some((tbl, _)) = extract_balanced_braces(clean, brace_offset) else {
            continue;
        };
        let inner = &tbl[1..tbl.len() - 1];
        if inner.contains('{') || inner.contains('=') {
            continue;
        }
        let vals = dedup_preserve(parse_lua_string_list(&tbl));
        if !vals.is_empty() {
            tables.insert(ident, vals);
        }
    }
    tables
}

fn find_field_rhs<'a>(scope: &'a str, field: &str) -> Option<(usize, &'a str)> {
    let mut offset = 0usize;
    for line in scope.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if let Some(after_field) = trimmed.strip_prefix(field) {
            let after_ws = after_field.trim_start();
            if let Some(after_eq) = after_ws.strip_prefix('=')
                && !after_eq.starts_with('=')
            {
                let rhs = after_eq.trim_start();
                let rhs_offset = offset + (line.len() - rhs.len());
                return Some((rhs_offset, rhs.trim()));
            }
        }
        offset += line.len();
    }
    None
}

fn extract_filetypes(clean: &str, ret_tbl: Option<&str>) -> Vec<String> {
    let scope = ret_tbl.unwrap_or(clean);
    let Some((rhs_offset, rhs)) = find_field_rhs(scope, "filetypes") else {
        return Vec::new();
    };
    if !rhs.starts_with('{') {
        return Vec::new();
    }
    let Some((tbl, _)) = extract_balanced_braces(scope, rhs_offset) else {
        return Vec::new();
    };
    dedup_preserve(parse_lua_string_list(&tbl))
}

fn extract_workspace_required(ret_tbl: Option<&str>) -> bool {
    let Some(scope) = ret_tbl else {
        return false;
    };
    find_field_rhs(scope, "workspace_required")
        .is_some_and(|(_, rhs)| rhs.trim_end_matches(',').trim() == "true")
}

fn normalize_candidate_bin(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.contains(' ') {
        return None;
    }
    let base = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed)
        .to_string();
    let lower = base.to_ascii_lowercase();
    let stripped = [".exe", ".cmd", ".bat", ".ps1"]
        .iter()
        .find_map(|ext| {
            if lower.ends_with(ext) {
                Some(base[..base.len() - ext.len()].to_string())
            } else {
                None
            }
        })
        .unwrap_or(base);
    if stripped.is_empty()
        || GENERIC_LAUNCHERS
            .iter()
            .any(|g| g.eq_ignore_ascii_case(&stripped))
    {
        return None;
    }
    Some(stripped)
}

fn extract_bins_and_launcher(
    name: &str,
    clean: &str,
    ret_tbl: Option<&str>,
) -> (Vec<String>, Option<(Vec<String>, String)>) {
    if let Some((_, lbins, hint)) = LAUNCHER_OVERRIDES.iter().find(|(k, _, _)| *k == name) {
        let lbins_owned: Vec<String> = lbins.iter().map(|s| (*s).to_string()).collect();
        return match hint {
            Some(h) => (Vec::new(), Some((lbins_owned, (*h).to_string()))),
            None => (lbins_owned, None),
        };
    }

    let mut bins = Vec::new();
    let scope = ret_tbl.unwrap_or(clean);

    let mut consider = |raw: &str| {
        if let Some(b) = normalize_candidate_bin(raw) {
            bins.push(b);
        }
    };

    if let Some((rhs_offset, rhs)) = find_field_rhs(scope, "cmd") {
        if rhs.starts_with('{') {
            if let Some((tbl, _)) = extract_balanced_braces(scope, rhs_offset) {
                let inner = tbl[1..tbl.len() - 1].trim_start();
                if inner.starts_with("vim.fn.executable") {
                    // Ternary: `vim.fn.executable('A') == 1 and 'A' or 'B'`
                    let strs = parse_lua_string_list(inner);
                    for s in strs.into_iter().take(3) {
                        consider(&s);
                    }
                } else if inner.starts_with('\'') || inner.starts_with('"') {
                    if let Some((first, _)) = parse_lua_string_at(inner, 0) {
                        consider(&first);
                    }
                } else {
                    let var: String = inner
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                        .collect();
                    if !var.is_empty()
                        && let Some(val) = find_local_string_var(clean, &var)
                    {
                        consider(&val);
                    }
                }
            }
        } else if rhs.starts_with("function") {
            let fn_body = &scope[rhs_offset..];
            if let Some(bin) = extract_bin_from_cmd_function(fn_body) {
                consider(&bin);
            }
        } else {
            let var: String = rhs
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !var.is_empty()
                && let Some(first) = find_local_cmd_first_string(clean, &var)
                    .or_else(|| find_local_cmd_first_string(clean, "cmd"))
                    .or_else(|| find_local_string_var(clean, "bin_name"))
            {
                consider(&first);
            }
        }
    }

    (dedup_ci_preserve(bins), None)
}

fn find_local_string_var(src: &str, var_name: &str) -> Option<String> {
    let needle = format!("local {var_name}");
    let mut search_from = 0usize;
    while let Some(rel) = src[search_from..].find(&needle) {
        let pos = search_from + rel;
        search_from = pos + needle.len();
        let rest = src[pos + needle.len()..].trim_start();
        let Some(after_eq) = rest.strip_prefix('=') else {
            continue;
        };
        let rhs = after_eq.trim_start();
        if let Some((s, _)) = parse_lua_string_at(rhs, 0) {
            return Some(s);
        }
    }
    None
}

fn find_local_cmd_first_string(src: &str, var_name: &str) -> Option<String> {
    let needle = format!("local {var_name}");
    let mut search_from = 0usize;
    while let Some(rel) = src[search_from..].find(&needle) {
        let pos = search_from + rel;
        search_from = pos + needle.len();
        let rest = src[pos + needle.len()..].trim_start();
        let Some(after_eq) = rest.strip_prefix('=') else {
            continue;
        };
        let rhs = after_eq.trim_start();
        if rhs.starts_with('{') {
            let brace_pos = src.len() - rhs.len();
            if let Some((tbl, _)) = extract_balanced_braces(src, brace_pos) {
                let inner = tbl[1..tbl.len() - 1].trim_start();
                if let Some((s, _)) = parse_lua_string_at(inner, 0) {
                    return Some(s);
                }
            }
        } else if let Some((s, _)) = parse_lua_string_at(rhs, 0) {
            return Some(s);
        }
    }
    None
}

fn extract_bin_from_cmd_function(fn_body: &str) -> Option<String> {
    for var in ["cmd", "config_cmd", "local_cmd"] {
        if let Some(s) = find_local_cmd_first_string(fn_body, var) {
            return Some(s);
        }
    }
    if let Some(idx) = fn_body.find("rpc.start") {
        let after = &fn_body[idx + "rpc.start".len()..];
        if let Some(open_brace) = after.find('{') {
            let inner = after[open_brace + 1..].trim_start();
            if let Some((s, _)) = parse_lua_string_at(inner, 0) {
                return Some(s);
            }
        }
    }
    if let Some(idx) = fn_body.find("bin_cache[") {
        let after = &fn_body[idx..];
        if let Some(or_idx) = after.find(" or ") {
            let rhs = after[or_idx + 4..].trim_start();
            if let Some((s, _)) = parse_lua_string_at(rhs, 0) {
                return Some(s);
            }
        }
    }
    None
}

fn extract_root_dir_fn(clean: &str) -> Option<String> {
    let lines: Vec<&str> = clean.lines().collect();
    let start_idx = lines.iter().position(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with("root_dir")
            && trimmed["root_dir".len()..]
                .trim_start()
                .strip_prefix('=')
                .is_some_and(|r| r.trim_start().starts_with("function"))
    })?;
    let indent = lines[start_idx].len() - lines[start_idx].trim_start().len();
    let mut fn_lines = vec![lines[start_idx]];
    for &line in &lines[start_idx + 1..] {
        fn_lines.push(line);
        let line_indent = line.len() - line.trim_start().len();
        let trimmed = line.trim();
        if line_indent == indent && (trimmed == "end" || trimmed == "end,") {
            break;
        }
    }
    Some(fn_lines.join("\n"))
}

fn is_standard_node_non_deno_root_dir(fn_body: &str) -> bool {
    fn_body.contains("package-lock.json")
        && fn_body.contains("deno_root")
        && fn_body.contains("deno_lock_root")
        && !fn_body.contains("insert_package_json")
        && !fn_body.contains("root_markers_with_field")
}

fn try_parse_simple_root_pattern(
    fn_body: &str,
    local_tables: &BTreeMap<String, Vec<String>>,
) -> Option<Vec<MarkerItem>> {
    // Reject bodies containing branching or custom helpers
    for kw in [
        "if ",
        "for ",
        "while ",
        "vim.system",
        "insert_package_json",
        "root_markers_with_field",
    ] {
        if fn_body.contains(kw) {
            return None;
        }
    }
    if !fn_body.contains("util.root_pattern") {
        return None;
    }

    let mut markers = Vec::new();
    let mut search_from = 0usize;
    while let Some(rel) = fn_body[search_from..].find("util.root_pattern") {
        let pos = search_from + rel + "util.root_pattern".len();
        let rest = fn_body[pos..].trim_start();
        let rest_offset = fn_body.len() - rest.len();
        if rest.starts_with('(') {
            let (paren_inner, next_pos) = extract_balanced_parens(fn_body, rest_offset)?;
            search_from = next_pos;
            let trimmed = paren_inner.trim();
            if let Some(after_unpack) = trimmed.strip_prefix("unpack")
                && let Some(inner_start) = after_unpack.find('(')
                && let Some(inner_end) = after_unpack.rfind(')')
            {
                let var = after_unpack[inner_start + 1..inner_end].trim();
                if let Some(vals) = local_tables.get(var) {
                    for v in vals {
                        markers.push(MarkerItem::Single(v.clone()));
                    }
                }
            } else {
                for s in parse_lua_string_list(trimmed) {
                    markers.push(MarkerItem::Single(s));
                }
            }
        } else if rest.starts_with('\'') || rest.starts_with('"') {
            let (s, next_rel) = parse_lua_string_at(rest, 0)?;
            markers.push(MarkerItem::Single(s));
            search_from = rest_offset + next_rel;
        } else {
            search_from = pos;
        }
    }

    if fn_body.contains("'.git'") || fn_body.contains("\".git\"") {
        markers.push(MarkerItem::Single(".git".to_string()));
    }

    let deduped = dedup_markers(markers);
    (!deduped.is_empty()).then_some(deduped)
}

fn extract_balanced_parens(src: &str, open_idx: usize) -> Option<(String, usize)> {
    let bytes = src.as_bytes();
    if bytes.get(open_idx) != Some(&b'(') {
        return None;
    }
    let mut depth = 0usize;
    let mut in_quote: Option<u8> = None;
    let mut i = open_idx;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = in_quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                in_quote = None;
            }
        } else if b == b'\'' || b == b'"' {
            in_quote = Some(b);
        } else if b == b'(' {
            depth += 1;
        } else if b == b')' {
            depth -= 1;
            if depth == 0 {
                return Some((src[open_idx + 1..i].to_string(), i + 1));
            }
        }
        i += 1;
    }
    None
}

fn parse_static_root_markers(
    clean: &str,
    ret_tbl: Option<&str>,
    local_tables: &BTreeMap<String, Vec<String>>,
) -> Vec<MarkerItem> {
    let scope = ret_tbl.unwrap_or(clean);
    let Some((rhs_offset, rhs)) = find_field_rhs(scope, "root_markers") else {
        return Vec::new();
    };

    if rhs.contains("nvim-0.11.3") {
        let tail = &scope[rhs_offset..];
        let and_pos = tail
            .find(" and ")
            .unwrap_or_else(|| panic!("Could not parse nvim-0.11.3 root_markers: {rhs}"));
        let after_and = &tail[and_pos + 5..];
        let brace_rel = after_and
            .find('{')
            .unwrap_or_else(|| panic!("Missing `{{` in nvim-0.11.3 root_markers: {rhs}"));
        let brace_offset = rhs_offset + and_pos + 5 + brace_rel;
        let (tbl, _) = extract_balanced_braces(scope, brace_offset)
            .unwrap_or_else(|| panic!("Unbalanced root_markers table: {rhs}"));
        return parse_lua_nested_markers(&tbl, local_tables);
    }

    if rhs.starts_with('{') {
        let (tbl, _) = extract_balanced_braces(scope, rhs_offset)
            .unwrap_or_else(|| panic!("Unbalanced root_markers table: {rhs}"));
        return parse_lua_nested_markers(&tbl, local_tables);
    }

    let var = rhs.trim_end_matches(',').trim();
    if let Some(vals) = local_tables.get(var) {
        return vals.iter().cloned().map(MarkerItem::Single).collect();
    }

    panic!("Unrecognized root_markers expression: `{rhs}`");
}

fn parse_lua_nested_markers(
    table_src: &str,
    local_tables: &BTreeMap<String, Vec<String>>,
) -> Vec<MarkerItem> {
    let inner = &table_src[1..table_src.len() - 1];
    let bytes = inner.as_bytes();
    let mut items = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n' | b',') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let b = bytes[i];
        if b == b'{' {
            let (sub, next) =
                extract_balanced_braces(inner, i).expect("balanced nested marker group");
            let vals = dedup_preserve(parse_lua_string_list(&sub));
            if !vals.is_empty() {
                items.push(MarkerItem::Group(vals));
            }
            i = next;
        } else if b == b'\'' || b == b'"' {
            let (s, next) = parse_lua_string_at(inner, i).expect("valid lua string in markers");
            items.push(MarkerItem::Single(s));
            i = next;
        } else if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let ident = &inner[start..i];
            let vals = local_tables
                .get(ident)
                .unwrap_or_else(|| panic!("Unknown identifier `{ident}` in root_markers"));
            items.push(MarkerItem::Group(vals.clone()));
        } else {
            i += 1;
        }
    }

    dedup_markers(items)
}

fn dedup_preserve(seq: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for s in seq {
        if seen.insert(s.clone()) {
            out.push(s);
        }
    }
    out
}

fn dedup_ci_preserve(seq: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for s in seq {
        if seen.insert(s.to_ascii_lowercase()) {
            out.push(s);
        }
    }
    out
}

fn dedup_markers(items: Vec<MarkerItem>) -> Vec<MarkerItem> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for item in items {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}
