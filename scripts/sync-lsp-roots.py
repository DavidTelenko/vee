#!/usr/bin/env python3
"""Syncs all Neovim nvim-lspconfig server root specs into crates/vee-editor/src/config/nvim_lsp_registry.rs.

Reads every `lsp/*.lua` definition from `nvim-lspconfig` and optionally enriches binary
names from Mason's `registry.json`. Fails loudly if any `root_dir = function` server is
neither auto-parsed nor explicitly modeled, or if any binary collides unexpectedly.
"""

from __future__ import annotations

import json
import os
import re
import sys
from pathlib import Path
from typing import Any

DEFAULT_LSPCONFIG_DIR = Path(
    os.environ.get(
        "NVIM_LSPCONFIG_DIR",
        "/home/david/.local/share/nvim/lazy/nvim-lspconfig",
    )
)
DEFAULT_MASON_REGISTRY = Path(
    os.environ.get(
        "MASON_REGISTRY_JSON",
        "/home/david/.local/share/nvim/mason/registries/github/mason-org/mason-registry/registry.json",
    )
)
OUT_FILE = (
    Path(__file__).resolve().parent.parent
    / "crates/vee-editor/src/config/nvim_lsp_registry.rs"
)

# Generic runtime launchers that must only match when an arg_hint is also present.
GENERIC_LAUNCHERS = {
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
}

# Explicit (bins, arg_hint) for servers whose cmd uses a generic runtime launcher or
# dynamic cmd function where static extraction needs a launcher hint.
LAUNCHER_OVERRIDES: dict[str, tuple[list[str], str | None]] = {
    "apex_ls": (["java"], "ApexLanguageServerLauncher"),
    "dartls": (["dart"], "language-server"),
    "flow": (["flow"], None),
    "fsharp_language_server": (["dotnet"], "FSharpLanguageServer.dll"),
    "hhvm": (["hh_client"], None),
    "julials": (["julia"], "LanguageServer"),
    "msbuild_project_tools_server": (["dotnet"], "MSBuildProjectTools.LanguageServer"),
    "perlls": (["perl"], "Perl::LanguageServer"),
    "powershell_es": (["pwsh", "powershell"], "PowerShellEditorServices"),
    "prolog_ls": (["swipl"], "lsp_server"),
    "r_language_server": (["r"], "languageserver"),
    "racket_langserver": (["racket"], "racket-langserver"),
    "turtle_ls": (["turtle-language-server"], None),
    "tvm_ffi_navigator": (["python", "python3"], "ffi_navigator.langserver"),
    "vespa_ls": (["java"], "vespa-language-server"),
}

# Well-known upstream/distro executable aliases not always listed directly in nvim-lspconfig's
# primary `cmd` table (e.g. `c3-lsp` vs `c3lsp`, `haskell-language-server` vs wrapper).
EXTRA_BIN_ALIASES: dict[str, list[str]] = {
    "c3_lsp": ["c3-lsp"],
    "elixirls": ["language_server.sh"],
    "hls": ["haskell-language-server"],
    "roslyn_ls": ["roslyn", "Microsoft.CodeAnalysis.LanguageServer"],
    "tsc": ["tsgo"],
}

# Mason package bin entries to ignore (debuggers, CLIs, or colliding non-LSP helpers).
IGNORED_MASON_BINS = {
    "elixir-ls-debugger",
    "debugpy",
    "pyright",  # CLI typechecker; LSP binary is pyright-langserver
    "basedpyright",  # CLI typechecker; LSP binary is basedpyright-langserver
    "delve",
    "codelldb",
    "sg",  # ast-grep CLI alias; LSP binary is ast-grep
    "ocamlformat",
    "goimports",
    "stylua-bin",
}

# Expected binary collisions: deprecated aliases or servers sharing a multi-mode binary
# (disambiguated by filetypes or identical specs).
ALLOWED_BIN_COLLISIONS: set[frozenset[str]] = {
    frozenset({"pony_language_server", "pony_lsp"}),
    frozenset({"systemd_ls", "systemd_lsp"}),
    frozenset({"tsc", "tsgo"}),
    frozenset({"volar", "vue_ls"}),
    frozenset({"vscoqtop", "vsrocq"}),
    frozenset({"ziggy", "ziggy_schema"}),
}

# Reusable Rust const slices emitted at the top of nvim_lsp_registry.rs.
SHARED_CONSTS_RS = """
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
"""

# Declarative rules for servers in nvim-lspconfig whose `root_dir` cannot be reduced to a
# single flat `util.root_pattern(...)` call. Every entry uses pure server-agnostic primitives.
CUSTOM_ROOT_RULES: dict[str, dict[str, Any]] = {
    "biome": {
        "markers_rs": "&[G(NODE_AND_DENO_LOCKS), G(BIOME_CONFIGS), G(&[\".git\"])]",
        "in_root_gate_rs": (
            'Some(InRootGate { names: BIOME_CONFIGS, '
            'content: &[(PACKAGE_JSONS, FileContentCheck::ContainsAny(&["biomejs"]))] })'
        ),
        "workspace_required": True,
    },
    "css_variables": {
        "markers_rs": "NODE_NON_DENO_MARKERS",
        "workspace_required": False,
    },
    "dbt": {
        "markers_rs": (
            '&[StaticMarker::Outermost { marker: "dbt_project.yml", '
            "content: None, max_levels: None }]"
        ),
        "workspace_required": True,
    },
    "denols": {
        "markers_rs": '&[G(&["deno.lock", "deno.json", "deno.jsonc"]), G(&[".git"])]',
        "exclusion_rs": (
            "Some(RootExclusion::RequireCloserThan { "
            "strict: DENO_LOCK, non_strict: DENO_CONFIGS, competitors: NODE_LOCKS })"
        ),
        "workspace_required": True,
    },
    "elixirls": {
        "markers_rs": (
            '&[StaticMarker::Outermost { marker: "mix.exs", '
            "content: None, max_levels: Some(2) }]"
        ),
        "workspace_required": False,
    },
    "elmls": {
        "markers_rs": '&[S("elm.json")]',
        "path_gate_rs": 'Some(PathGate::FileSuffix(&[".elm", "/elm.json"]))',
        "workspace_required": False,
    },
    "eslint": {
        "markers_rs": "NODE_NON_DENO_MARKERS",
        "exclusion_rs": "Some(RootExclusion::AnyAncestor(DENO_ALL))",
        "in_root_gate_rs": (
            'Some(InRootGate { names: ESLINT_CONFIGS, '
            'content: &[(PACKAGE_JSONS, FileContentCheck::ContainsAny(&["eslintConfig"]))] })'
        ),
        "workspace_required": True,
    },
    "expert": {
        "markers_rs": (
            '&[StaticMarker::Outermost { marker: "mix.exs", '
            "content: None, max_levels: Some(2) }]"
        ),
        "workspace_required": False,
    },
    "fennel_ls": {
        "markers_rs": '&[S("flsproject.fnl"), S(".git")]',
        "workspace_required": False,
    },
    "foam_ls": {
        "markers_rs": '&[S("system/controlDict"), S(".git")]',
        "fallback_rs": "RootFallback::FileDir",
        "workspace_required": False,
    },
    "gh_actions_ls": {
        "markers_rs": "&[]",
        "path_gate_rs": "Some(PathGate::ParentSuffix(WORKFLOW_DIRS))",
        "fallback_rs": "RootFallback::FileDir",
        "workspace_required": True,
    },
    "gopls": {
        "markers_rs": '&[S("go.work"), S("go.mod"), S(".git")]',
        "workspace_required": False,
    },
    "laravel_lsp": {
        "markers_rs": '&[S("artisan")]',
        "workspace_required": True,
    },
    "lean3ls": {
        "markers_rs": (
            '&[G(&["leanpkg.toml", "leanpkg.path"]), '
            'StaticMarker::PathSegment("/lean/library"), S(".git")]'
        ),
        "workspace_required": False,
    },
    "matlab_ls": {
        "markers_rs": '&[S(".git")]',
        "workspace_required": False,
    },
    "mesonlsp": {
        "markers_rs": "MESON_ROOT_MARKERS",
        "workspace_required": False,
    },
    "muon": {
        "markers_rs": "MESON_ROOT_MARKERS",
        "workspace_required": False,
    },
    "nushell": {
        "markers_rs": '&[S(".git")]',
        "fallback_rs": "RootFallback::FileDir",
        "workspace_required": False,
    },
    "ols": {
        "markers_rs": '&[S("ols.json"), S(".git"), S("*.odin")]',
        "workspace_required": False,
    },
    "oxfmt": {
        "markers_rs": (
            '&[StaticMarker::AnyOf { '
            'names: &[".oxfmtrc.json", ".oxfmtrc.jsonc", "oxfmt.config.ts"], '
            'content: &['
            '(PACKAGE_JSONS, FileContentCheck::ContainsAny(&["oxfmt", "vite-plus"])), '
            '(&["vite.config.ts"], FileContentCheck::ContainsAll(&["vite-plus", "fmt:"])),'
            "] }]"
        ),
        "workspace_required": True,
    },
    "oxlint": {
        "markers_rs": (
            '&[StaticMarker::AnyOf { '
            'names: &[".oxlintrc.json", ".oxlintrc.jsonc", "oxlint.config.ts"], '
            'content: &['
            '(PACKAGE_JSONS, FileContentCheck::ContainsAny(&["oxlint", "vite-plus"])), '
            '(&["vite.config.ts"], FileContentCheck::ContainsAll(&["vite-plus", "lint:"])),'
            "] }]"
        ),
        "workspace_required": True,
    },
    "phan": {
        "markers_rs": '&[S("composer.json"), S(".git")]',
        "post_process_rs": "RootPostProcess::PreferWorkspaceIfDescendant",
        "workspace_required": True,
    },
    "phptools": {
        "markers_rs": '&[S("composer.json"), S(".git")]',
        "post_process_rs": "RootPostProcess::PreferWorkspaceIfDescendant",
        "workspace_required": True,
    },
    "r_language_server": {
        "markers_rs": '&[S(".git")]',
        "fallback_rs": "RootFallback::HomeDir",
        "workspace_required": False,
    },
    "rnix": {
        "markers_rs": '&[S(".git")]',
        "fallback_rs": "RootFallback::HomeDir",
        "workspace_required": False,
    },
    "roslyn_ls": {
        "markers_rs": '&[G(&["*.sln", "*.slnx"]), G(&["*.csproj"])]',
        "workspace_required": True,
    },
    "rust_analyzer": {
        "markers_rs": (
            '&[StaticMarker::Outermost { marker: "Cargo.toml", '
            'content: Some(FileContentCheck::TomlSection("workspace")), max_levels: None }, '
            'S("Cargo.toml"), S("rust-project.json"), S(".git")]'
        ),
        "workspace_required": False,
    },
    "rust_glancer": {
        "markers_rs": (
            '&[StaticMarker::Outermost { marker: "Cargo.toml", '
            'content: Some(FileContentCheck::TomlSection("workspace")), max_levels: None }, '
            'S("Cargo.toml")]'
        ),
        "fallback_rs": "RootFallback::FileDir",
        "workspace_required": False,
    },
    "smarty_ls": {
        "markers_rs": '&[S("composer.json"), S(".git")]',
        "post_process_rs": "RootPostProcess::PreferWorkspaceIfDescendant",
        "workspace_required": True,
    },
    "stylelint_lsp": {
        "markers_rs": "NODE_NON_DENO_MARKERS",
        "exclusion_rs": "Some(RootExclusion::AnyAncestor(DENO_ALL))",
        "in_root_gate_rs": (
            'Some(InRootGate { names: STYLELINT_CONFIGS, '
            'content: &[(PACKAGE_JSONS, FileContentCheck::ContainsAny(&["stylelintConfig"]))] })'
        ),
        "workspace_required": True,
    },
    "svelte": {
        "markers_rs": '&[G(NODE_AND_DENO_LOCKS), G(&[".git"])]',
        "workspace_required": False,
    },
    "tailwindcss": {
        "markers_rs": (
            "&[StaticMarker::AnyOf { names: TAILWIND_MARKERS, content: &["
            '(PACKAGE_JSONS, FileContentCheck::ContainsAny(&["tailwindcss"])), '
            '(&["mix.lock", "Gemfile.lock"], FileContentCheck::ContainsAny(&["tailwind"])),'
            "] }]"
        ),
        "workspace_required": True,
    },
    "termux_language_server": {
        "markers_rs": (
            '&[S("build.sh"), S("*.subpackage.sh"), S("PKGBUILD"), '
            'S("makepkg.conf"), S("*.install"), S("make.conf"), '
            'S("color.map"), S("*.ebuild"), S("*.eclass")]'
        ),
        "post_process_rs": 'RootPostProcess::ExpandToMarker(".git")',
        "workspace_required": True,
    },
    "ts_ls": {
        "markers_rs": "NODE_NON_DENO_MARKERS",
        "exclusion_rs": "Some(NODE_NON_DENO_EXCLUSION)",
        "workspace_required": False,
    },
    "tsc": {
        "markers_rs": "NODE_NON_DENO_MARKERS",
        "exclusion_rs": "Some(NODE_NON_DENO_EXCLUSION)",
        "workspace_required": False,
    },
    "vala_ls": {
        "markers_rs": "MESON_ROOT_MARKERS",
        "workspace_required": False,
    },
    "vectorcode_server": {
        "markers_rs": '&[S(".vectorcode"), S(".git")]',
        "workspace_required": False,
    },
    "vtsls": {
        "markers_rs": "NODE_NON_DENO_MARKERS",
        "exclusion_rs": "Some(NODE_NON_DENO_EXCLUSION)",
        "workspace_required": False,
    },
    "zizmor": {
        "markers_rs": (
            '&[S(".github/zizmor.yml"), S(".github/zizmor.yaml"), '
            'S("zizmor.yml"), S("zizmor.yaml"), S(".github/"), S(".git")]'
        ),
        "path_gate_rs": (
            "Some(PathGate::ParentOrPathSuffix { parent_suffixes: WORKFLOW_DIRS, "
            'path_suffixes: &["/.github/dependabot.yml", "/.github/dependabot.yaml", '
            '"/action.yml", "/action.yaml"] })'
        ),
        "fallback_rs": "RootFallback::FileDir",
        "workspace_required": False,
    },
}


def strip_lua_comments(src: str) -> str:
    """Strips Lua `--` line comments while preserving string literals."""
    out: list[str] = []
    i = 0
    n = len(src)
    in_quote: str | None = None
    while i < n:
        ch = src[i]
        if in_quote:
            out.append(ch)
            if ch == "\\" and i + 1 < n:
                out.append(src[i + 1])
                i += 2
                continue
            if ch == in_quote:
                in_quote = None
            i += 1
        elif ch in ("'", '"'):
            in_quote = ch
            out.append(ch)
            i += 1
        elif ch == "-" and i + 1 < n and src[i + 1] == "-":
            # Handle block comments --[[ ... ]]
            if src[i : i + 4] == "--[[":
                end = src.find("]]", i + 4)
                if end == -1:
                    break
                i = end + 2
            else:
                nl = src.find("\n", i)
                if nl == -1:
                    break
                i = nl
        else:
            out.append(ch)
            i += 1
    return "".join(out)


def extract_balanced_braces(src: str, open_idx: int) -> tuple[str, int]:
    """Returns the substring from `{` at `open_idx` through its matching `}`."""
    assert src[open_idx] == "{"
    depth = 0
    in_quote: str | None = None
    i = open_idx
    n = len(src)
    while i < n:
        ch = src[i]
        if in_quote:
            if ch == "\\" and i + 1 < n:
                i += 2
                continue
            if ch == in_quote:
                in_quote = None
        elif ch in ("'", '"'):
            in_quote = ch
        elif ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return src[open_idx : i + 1], i + 1
        i += 1
    raise ValueError("Unbalanced `{` in Lua source")


def parse_lua_string_list(table_src: str) -> list[str]:
    """Parses a flat Lua `{ 'a', 'b' }` table into Python strings."""
    return [m.group(2) for m in re.finditer(r"(['\"])((?:\\.|(?!\1).)*)\1", table_src)]


def parse_lua_nested_markers(
    table_src: str, local_tables: dict[str, list[str]]
) -> list[tuple[str, Any]]:
    """Parses a Lua root_markers table supporting nested groups & local variable refs.

    Returns a list of `('S', str)` or `('G', list[str])`.
    """
    inner = table_src.strip()
    assert inner.startswith("{") and inner.endswith("}")
    inner = inner[1:-1]

    items: list[tuple[str, Any]] = []
    i = 0
    n = len(inner)
    while i < n:
        while i < n and inner[i] in " \t\r\n,":
            i += 1
        if i >= n:
            break
        ch = inner[i]
        if ch == "{":
            sub, i = extract_balanced_braces(inner, i)
            vals = parse_lua_string_list(sub)
            if vals:
                items.append(("G", dedup_preserve(vals)))
        elif ch in ("'", '"'):
            quote = ch
            j = i + 1
            buf: list[str] = []
            while j < n:
                c = inner[j]
                if c == "\\" and j + 1 < n:
                    buf.append(inner[j + 1])
                    j += 2
                    continue
                if c == quote:
                    j += 1
                    break
                buf.append(c)
                j += 1
            items.append(("S", "".join(buf)))
            i = j
        elif ch.isalpha() or ch == "_":
            j = i
            while j < n and (inner[j].isalnum() or inner[j] == "_"):
                j += 1
            ident = inner[i:j]
            i = j
            if ident in local_tables:
                items.append(("G", dedup_preserve(local_tables[ident])))
            else:
                raise ValueError(f"Unknown identifier `{ident}` in root_markers table")
        else:
            i += 1
    return dedup_markers(items)


def dedup_preserve(seq: list[str]) -> list[str]:
    seen: set[str] = set()
    out: list[str] = []
    for item in seq:
        if item not in seen:
            seen.add(item)
            out.append(item)
    return out


def dedup_ci_preserve(seq: list[str]) -> list[str]:
    seen: set[str] = set()
    out: list[str] = []
    for item in seq:
        key = item.lower()
        if key not in seen:
            seen.add(key)
            out.append(item)
    return out


def dedup_markers(items: list[tuple[str, Any]]) -> list[tuple[str, Any]]:
    seen: set[Any] = set()
    out: list[tuple[str, Any]] = []
    for kind, val in items:
        key = (kind, tuple(val) if isinstance(val, list) else val)
        if key not in seen:
            seen.add(key)
            out.append((kind, val))
    return out


def extract_local_string_tables(clean: str) -> dict[str, list[str]]:
    """Extracts `local foo = { 'a', 'b' }` string-list tables from file scope."""
    tables: dict[str, list[str]] = {}
    for m in re.finditer(r"\blocal\s+(\w+)\s*=\s*\{", clean):
        var_name = m.group(1)
        brace_idx = m.end() - 1
        try:
            tbl_src, _ = extract_balanced_braces(clean, brace_idx)
        except ValueError:
            continue
        # Only treat as a pure string table if it has no nested braces or `=` key assignments
        inner = tbl_src[1:-1]
        if "{" in inner or "=" in inner:
            continue
        vals = parse_lua_string_list(tbl_src)
        if vals:
            tables[var_name] = dedup_preserve(vals)
    return tables


def extract_return_table(clean: str) -> str | None:
    """Extracts the top-level `return { ... }` table of an lsp/*.lua file."""
    # Find the last top-level `return {` (some files define helper functions returning tables first).
    matches = list(re.finditer(r"^return\s*\{", clean, re.M))
    if not matches:
        return None
    last = matches[-1]
    brace_idx = last.end() - 1
    tbl, _ = extract_balanced_braces(clean, brace_idx)
    return tbl


def extract_filetypes(clean: str, ret_tbl: str | None) -> list[str]:
    scope = ret_tbl or clean
    m = re.search(r"\bfiletypes\s*=\s*\{", scope)
    if not m:
        return []
    tbl, _ = extract_balanced_braces(scope, m.end() - 1)
    return dedup_preserve(parse_lua_string_list(tbl))


def extract_workspace_required(ret_tbl: str | None) -> bool:
    if not ret_tbl:
        return False
    return bool(re.search(r"\bworkspace_required\s*=\s*true\b", ret_tbl))


def extract_bins(name: str, clean: str, ret_tbl: str | None) -> tuple[list[str], str | None]:
    """Extracts executable basenames and optional arg_hint from an lsp/*.lua file."""
    if name in LAUNCHER_OVERRIDES:
        bins, hint = LAUNCHER_OVERRIDES[name]
        return list(bins), hint

    bins: list[str] = []
    scope = ret_tbl or clean

    def consider_bin(raw: str) -> None:
        raw = raw.strip()
        if not raw or raw.startswith("-") or " " in raw:
            return
        base = raw.replace("\\", "/").split("/")[-1]
        for ext in (".exe", ".cmd", ".bat", ".ps1"):
            if base.lower().endswith(ext):
                base = base[: -len(ext)]
        if not base or base.lower() in GENERIC_LAUNCHERS:
            return
        bins.append(base)

    # 1. `cmd = { 'bin', ... }` in return table
    m_cmd = re.search(r"^\s*cmd\s*=\s*(.+)", scope, re.M)
    if m_cmd:
        rhs = m_cmd.group(1).strip()
        if rhs.startswith("{"):
            tbl, _ = extract_balanced_braces(scope, m_cmd.start(1))
            inner = tbl[1:-1].strip()
            # Handle ternary `vim.fn.executable('A') == 1 and 'A' or 'B'`
            m_tern = re.match(
                r"vim\.fn\.executable\s*\(\s*['\"]([^'\"]+)['\"]\s*\)\s*==\s*1\s+and\s+['\"]([^'\"]+)['\"]\s+or\s+['\"]([^'\"]+)['\"]",
                inner,
            )
            if m_tern:
                consider_bin(m_tern.group(2))
                consider_bin(m_tern.group(3))
            else:
                m_first = re.match(r"(['\"])([^'\"]+)\1", inner)
                if m_first:
                    consider_bin(m_first.group(2))
                else:
                    # e.g. `cmd = { bin_name, ... }`
                    m_var = re.match(r"(\w+)", inner)
                    if m_var:
                        var = m_var.group(1)
                        m_def = re.search(
                            rf"\blocal\s+{re.escape(var)}\s*=\s*['\"]([^'\"]+)['\"]",
                            clean,
                        )
                        if m_def:
                            consider_bin(m_def.group(1))
        elif rhs.startswith("function"):
            # Inspect function body for `local cmd = 'bin'`, `local cmd = { 'bin', ... }`,
            # or `vim.lsp.rpc.start({ 'bin', ... })`
            fn_body = scope[m_cmd.start(1) :]
            for pat in (
                r"local\s+(?:config_)?cmd\s*=\s*['\"]([^'\"]+)['\"]",
                r"local\s+(?:config_)?cmd\s*=\s*\{\s*['\"]([^'\"]+)['\"]",
                r"rpc\.start\s*\(\s*\{\s*['\"]([^'\"]+)['\"]",
                r"bin_cache\[[^\]]+\]\s+or\s+['\"]([^'\"]+)['\"]",
            ):
                m_fn = re.search(pat, fn_body)
                if m_fn:
                    consider_bin(m_fn.group(1))
                    break
        else:
            # `cmd = cmd,` or `cmd = get_command(),`
            m_var = re.match(r"(\w+)", rhs)
            if m_var:
                var = m_var.group(1)
                for pat in (
                    rf"\blocal\s+{re.escape(var)}\s*=\s*\{{\s*['\"]([^'\"]+)['\"]",
                    r"\blocal\s+cmd\s*=\s*\{\s*['\"]([^'\"]+)['\"]",
                    r"\blocal\s+bin_name\s*=\s*['\"]([^'\"]+)['\"]",
                ):
                    m_def = re.search(pat, clean)
                    if m_def:
                        consider_bin(m_def.group(1))
                        break

    return dedup_ci_preserve(bins), None


def try_parse_simple_root_dir(
    clean: str, local_tables: dict[str, list[str]]
) -> list[tuple[str, Any]] | None:
    """Auto-parses simple `root_dir = function(...)` bodies calling `util.root_pattern(...)`
    and optional `vim.fs.find('.git', ...)` fallback into sequential `[S(...)]` markers.
    """
    m_fn = re.search(r"^\s*root_dir\s*=\s*function\b", clean, re.M)
    if not m_fn:
        return None
    # Extract until the matching end at same indentation
    lines = clean[m_fn.start() :].splitlines()
    indent = len(lines[0]) - len(lines[0].lstrip())
    fn_lines = [lines[0]]
    for line in lines[1:]:
        fn_lines.append(line)
        if re.match(rf"^{' ' * indent}end\s*,?\s*$", line):
            break
    fn_body = "\n".join(fn_lines)

    # Bail out on branching / custom logic
    if re.search(r"\b(if|for|while|vim\.system|insert_package_json|root_markers_with_field)\b", fn_body):
        return None

    # Must contain util.root_pattern(...)
    if "util.root_pattern" not in fn_body:
        return None

    markers: list[tuple[str, Any]] = []
    # Find all util.root_pattern calls in order (handles `root_pattern(unpack(var))`,
    # `root_pattern(...)`, and `root_pattern '...'`)
    for m_rp in re.finditer(
        r"util\.root_pattern\s*(?:\(\s*unpack\s*\(\s*(\w+)\s*\)\s*\)|\(([^)]*)\)|(['\"])([^'\"]+)\3)",
        fn_body,
    ):
        if m_rp.group(1) is not None:
            var = m_rp.group(1)
            if var in local_tables:
                for p in local_tables[var]:
                    markers.append(("S", p))
        elif m_rp.group(2) is not None:
            for p in parse_lua_string_list(m_rp.group(2)):
                markers.append(("S", p))
        else:
            markers.append(("S", m_rp.group(4)))

    # Check for trailing `.git` fallback via `vim.fs.find('.git', ...)` or `vim.fs.root(..., '.git')`
    if re.search(r"vim\.fs\.(?:find|root)\s*\([^)]*['\"]\.git['\"]", fn_body):
        markers.append(("S", ".git"))

    return dedup_markers(markers) if markers else None


def parse_static_root_markers(
    clean: str, ret_tbl: str | None, local_tables: dict[str, list[str]]
) -> list[tuple[str, Any]]:
    scope = ret_tbl or clean
    m = re.search(r"^\s*root_markers\s*=\s*(.+)", scope, re.M)
    if not m:
        return []
    rhs = m.group(1).strip()

    # Case 1: `vim.fn.has('nvim-0.11.3') == 1 and { ... } or ...`
    if "nvim-0.11.3" in rhs:
        m_and = re.search(r"\band\s*\{", scope[m.start(1) :])
        if not m_and:
            raise ValueError(f"Could not parse nvim-0.11.3 root_markers: {rhs}")
        brace_idx = m.start(1) + m_and.end() - 1
        tbl, _ = extract_balanced_braces(scope, brace_idx)
        return parse_lua_nested_markers(tbl, local_tables)

    # Case 2: direct `{ ... }`
    if rhs.startswith("{"):
        tbl, _ = extract_balanced_braces(scope, m.start(1))
        return parse_lua_nested_markers(tbl, local_tables)

    # Case 3: local variable reference `root_markers = root_files,`
    m_var = re.match(r"(\w+)\s*,?$", rhs)
    if m_var and m_var.group(1) in local_tables:
        return [("S", p) for p in local_tables[m_var.group(1)]]

    raise ValueError(f"Unrecognized root_markers expression: {rhs}")


def rust_str(s: str) -> str:
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def rust_str_slice(items: list[str]) -> str:
    if not items:
        return "&[]"
    return "&[" + ", ".join(rust_str(x) for x in items) + "]"


def format_markers_rs(markers: list[tuple[str, Any]]) -> str:
    if not markers:
        return "&[]"
    parts: list[str] = []
    for kind, val in markers:
        if kind == "S":
            parts.append(f"S({rust_str(val)})")
        elif kind == "G":
            parts.append(f"G({rust_str_slice(val)})")
        else:
            raise ValueError(f"Unknown marker kind: {kind}")
    return "&[" + ", ".join(parts) + "]"


def load_mason_bins(path: Path) -> dict[str, list[str]]:
    if not path.is_file():
        return {}
    data = json.loads(path.read_text(encoding="utf-8"))
    out: dict[str, list[str]] = {}
    for pkg in data:
        lsp_name = (pkg.get("neovim") or {}).get("lspconfig")
        if not lsp_name:
            continue
        bins = [
            b
            for b in (pkg.get("bin") or {}).keys()
            if b not in IGNORED_MASON_BINS and b.lower() not in GENERIC_LAUNCHERS
        ]
        if bins:
            out.setdefault(lsp_name, []).extend(bins)
    return out


def main() -> int:
    lsp_dir = (Path(sys.argv[1]) if len(sys.argv) > 1 else DEFAULT_LSPCONFIG_DIR) / "lsp"
    if not lsp_dir.is_dir():
        print(f"error: nvim-lspconfig lsp/ directory not found at {lsp_dir}", file=sys.stderr)
        return 1

    mason_bins = load_mason_bins(DEFAULT_MASON_REGISTRY)
    lua_files = sorted(lsp_dir.glob("*.lua"))
    all_server_names = {p.stem for p in lua_files}

    # Audit: ensure every key in CUSTOM_ROOT_RULES still exists in nvim-lspconfig
    stale = sorted(set(CUSTOM_ROOT_RULES.keys()) - all_server_names)
    if stale:
        print(f"error: stale CUSTOM_ROOT_RULES entries not in nvim-lspconfig: {stale}", file=sys.stderr)
        return 1

    aliases: dict[str, str] = {}
    specs: dict[str, dict[str, Any]] = {}
    unhandled_root_dir: list[str] = []

    for path in lua_files:
        name = path.stem
        raw = path.read_text(encoding="utf-8")
        clean = strip_lua_comments(raw)

        # Deprecated alias: `return vim.tbl_extend('force', vim.lsp.config.<target>, ...)`
        m_alias = re.search(
            r"return\s+vim\.tbl_extend\s*\(\s*['\"]force['\"]\s*,\s*vim\.lsp\.config\.(\w+)",
            clean,
        )
        if m_alias:
            aliases[name] = m_alias.group(1)
            continue

        ret_tbl = extract_return_table(clean)
        local_tables = extract_local_string_tables(clean)
        filetypes = extract_filetypes(clean, ret_tbl)
        bins, arg_hint = extract_bins(name, clean, ret_tbl)

        # Enrich with Mason binaries (skip for servers with launcher arg_hint unless Mason
        # ships a dedicated standalone LSP wrapper binary, which we keep as standalone bin
        # only if arg_hint is None; wait: for julials/r_language_server/etc., Mason ships
        # dedicated wrapper binaries like `julia-lsp` / `r-languageserver`! Keep arg_hint
        # ONLY for the generic launcher; handled cleanly by adding standalone bins if not generic.)
        if name in mason_bins and arg_hint is None:
            bins.extend(mason_bins[name])
        if name in EXTRA_BIN_ALIASES:
            bins.extend(EXTRA_BIN_ALIASES[name])
        bins = dedup_ci_preserve(bins)

        has_root_dir_fn = bool(re.search(r"^\s*root_dir\s*=\s*function\b", clean, re.M))

        if name in CUSTOM_ROOT_RULES:
            rule = CUSTOM_ROOT_RULES[name]
            specs[name] = {
                "name": name,
                "bins": bins,
                "arg_hint": arg_hint,
                "filetypes": filetypes,
                "markers_rs": rule["markers_rs"],
                "path_gate_rs": rule.get("path_gate_rs", "None"),
                "exclusion_rs": rule.get("exclusion_rs", "None"),
                "in_root_gate_rs": rule.get("in_root_gate_rs", "None"),
                "post_process_rs": rule.get("post_process_rs", "RootPostProcess::None"),
                "fallback_rs": rule.get("fallback_rs", "RootFallback::Workspace"),
                "workspace_required": rule["workspace_required"],
            }
        elif has_root_dir_fn:
            parsed = try_parse_simple_root_dir(clean, local_tables)
            if parsed is None:
                unhandled_root_dir.append(name)
                continue
            specs[name] = {
                "name": name,
                "bins": bins,
                "arg_hint": arg_hint,
                "filetypes": filetypes,
                "markers_rs": format_markers_rs(parsed),
                "path_gate_rs": "None",
                "exclusion_rs": "None",
                "in_root_gate_rs": "None",
                "post_process_rs": "RootPostProcess::None",
                "fallback_rs": "RootFallback::Workspace",
                "workspace_required": extract_workspace_required(ret_tbl),
            }
        else:
            markers = parse_static_root_markers(clean, ret_tbl, local_tables)
            specs[name] = {
                "name": name,
                "bins": bins,
                "arg_hint": arg_hint,
                "filetypes": filetypes,
                "markers_rs": format_markers_rs(markers),
                "path_gate_rs": "None",
                "exclusion_rs": "None",
                "in_root_gate_rs": "None",
                "post_process_rs": "RootPostProcess::None",
                "fallback_rs": "RootFallback::Workspace",
                "workspace_required": extract_workspace_required(ret_tbl),
            }

    if unhandled_root_dir:
        print(
            f"error: unhandled custom `root_dir` functions in nvim-lspconfig: {unhandled_root_dir}",
            file=sys.stderr,
        )
        return 1

    # Also support standalone Mason wrapper binaries for launcher-based servers
    # (e.g. `julia-lsp`, `r-languageserver`, `prolog-lsp`, `vespa-language-server`)
    # by adding them directly as non-launcher specs? Better: store `launcher_bins` vs `bins`
    # or include Mason standalone wrapper bins alongside launcher bins when `arg_hint` is
    # only enforced for generic launchers! Let's keep `arg_hint` only required when the
    # matched binary is a generic launcher, OR emit `arg_hint` directly and let Mason's
    # standalone wrappers match cleanly without an arg hint!
    # Wait: even cleaner: for servers with `arg_hint` that ALSO have a dedicated Mason bin,
    # record `mason_standalone_bins` — actually in `lookup_builtin_lsp_root`, if `binary`
    # matches `s.bins` and `s.arg_hint` is set: require `arg_hint` ONLY when `binary` is
    # one of the `launcher_bins`, OR separate `bins` (unambiguous executables) and
    # `launcher: Option<(&'static [&'static str], &'static str)>`!
    # Let's check which launcher servers also have Mason standalone bins:
    for name, spec in specs.items():
        if spec["arg_hint"] is not None:
            standalone = [
                b for b in mason_bins.get(name, []) if b.lower() not in GENERIC_LAUNCHERS
            ]
            spec["launcher"] = (spec["bins"], spec["arg_hint"])
            spec["bins"] = dedup_ci_preserve(standalone)
        else:
            spec["launcher"] = None

    # Resolve deprecated aliases by inheriting target spec
    for alias_name, target_name in sorted(aliases.items()):
        if target_name not in specs:
            print(
                f"error: alias `{alias_name}` points to unknown target `{target_name}`",
                file=sys.stderr,
            )
            return 1
        inherited = dict(specs[target_name])
        inherited["name"] = alias_name
        # Keep alias's own Mason bin if any
        extra = [
            b for b in mason_bins.get(alias_name, []) if b.lower() not in GENERIC_LAUNCHERS
        ]
        inherited["bins"] = dedup_ci_preserve(list(inherited["bins"]) + extra)
        specs[alias_name] = inherited

    # Audit binary collisions across standalone `bins`
    bin_owners: dict[str, list[str]] = {}
    for name in sorted(specs):
        for b in specs[name]["bins"]:
            bin_owners.setdefault(b.lower(), []).append(name)

    unexpected_collisions: list[tuple[str, list[str]]] = []
    for b, owners in sorted(bin_owners.items()):
        if len(owners) > 1 and frozenset(owners) not in ALLOWED_BIN_COLLISIONS:
            unexpected_collisions.append((b, owners))

    if unexpected_collisions:
        print("error: unexpected binary collisions detected:", file=sys.stderr)
        for b, owners in unexpected_collisions:
            print(f"  {b}: {owners}", file=sys.stderr)
        return 1

    # Emit Rust source
    lines: list[str] = [
        f"// @generated by scripts/sync-lsp-roots.py from nvim-lspconfig/lsp/*.lua ({len(specs)} servers) — do not edit by hand.",
        "",
        "use super::lsp_roots::{",
        "    BuiltinLspRootSpec, FileContentCheck, InRootGate, PathGate, RootExclusion, RootFallback,",
        "    RootPostProcess, StaticMarker,",
        "};",
        "use StaticMarker::{G, S};",
        SHARED_CONSTS_RS.rstrip(),
        "",
        "const fn simple(",
        "    name: &'static str,",
        "    bins: &'static [&'static str],",
        "    filetypes: &'static [&'static str],",
        "    markers: &'static [StaticMarker],",
        "    workspace_required: bool,",
        ") -> BuiltinLspRootSpec {",
        "    BuiltinLspRootSpec {",
        "        name,",
        "        bins,",
        "        launcher: None,",
        "        filetypes,",
        "        markers,",
        "        path_gate: None,",
        "        exclusion: None,",
        "        in_root_gate: None,",
        "        post_process: RootPostProcess::None,",
        "        fallback: RootFallback::Workspace,",
        "        workspace_required,",
        "    }",
        "}",
        "",
        "#[rustfmt::skip]",
        "pub const BUILTIN_LSP_ROOTS: &[BuiltinLspRootSpec] = &[",
    ]

    for name in sorted(specs):
        s = specs[name]
        is_simple = (
            s["launcher"] is None
            and s["path_gate_rs"] == "None"
            and s["exclusion_rs"] == "None"
            and s["in_root_gate_rs"] == "None"
            and s["post_process_rs"] == "RootPostProcess::None"
            and s["fallback_rs"] == "RootFallback::Workspace"
        )
        ws_rs = "true" if s["workspace_required"] else "false"
        if is_simple:
            lines.append(
                f"    simple({rust_str(name)}, {rust_str_slice(s['bins'])}, "
                f"{rust_str_slice(s['filetypes'])}, {s['markers_rs']}, {ws_rs}),"
            )
        else:
            launcher_rs = (
                "None"
                if s["launcher"] is None
                else f"Some(({rust_str_slice(s['launcher'][0])}, {rust_str(s['launcher'][1])}))"
            )
            lines.append(
                "    BuiltinLspRootSpec { "
                f"name: {rust_str(name)}, "
                f"bins: {rust_str_slice(s['bins'])}, "
                f"launcher: {launcher_rs}, "
                f"filetypes: {rust_str_slice(s['filetypes'])}, "
                f"markers: {s['markers_rs']}, "
                f"path_gate: {s['path_gate_rs']}, "
                f"exclusion: {s['exclusion_rs']}, "
                f"in_root_gate: {s['in_root_gate_rs']}, "
                f"post_process: {s['post_process_rs']}, "
                f"fallback: {s['fallback_rs']}, "
                f"workspace_required: {ws_rs} }},"
            )

    lines.append("];")
    lines.append("")

    OUT_FILE.write_text("\n".join(lines), encoding="utf-8")

    with_bins = sum(1 for s in specs.values() if s["bins"] or s["launcher"])
    with_custom = sum(1 for name in specs if name in CUSTOM_ROOT_RULES)
    print(
        f"Generated {OUT_FILE} ({len(specs)} servers: "
        f"{with_bins} with executable/launcher match, "
        f"{with_custom} custom rules, {len(aliases)} aliases)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
