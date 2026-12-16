#!/usr/bin/env python3
"""Syncs Tree-sitter parser catalog, filetype aliases, extensions, and filenames
from nvim-treesitter and Neovim's runtime filetype.lua into
crates/vee-core/src/language_data.rs."""

from __future__ import annotations

import os
import re
import subprocess
import sys
from pathlib import Path

DEFAULT_NVIM_TS_DIR = Path(
    os.environ.get(
        "NVIM_TREESITTER_DIR",
        "/home/david/.local/share/nvim/lazy/nvim-treesitter",
    )
)
OUT_FILE = Path(__file__).resolve().parent.parent / "crates/vee-core/src/language_data.rs"

# Curated extension -> Tree-sitter parser overrides & additions for languages whose
# Neovim filetype.lua rules are dynamic functions or absent from Neovim defaults.
CURATED_EXTENSIONS: dict[str, str] = {
    # Core & previously supported vee languages (preserve existing behavior)
    "rs": "rust",
    "py": "python",
    "pyi": "python",
    "pyw": "python",
    "js": "javascript",
    "mjs": "javascript",
    "cjs": "javascript",
    "jsx": "javascript",
    "ts": "typescript",
    "mts": "typescript",
    "cts": "typescript",
    "tsx": "tsx",
    "json": "json",
    "jsonc": "json",
    "toml": "toml",
    "c": "c",
    "h": "c",
    "c3": "c3",
    "c3i": "c3",
    "c3t": "c3",
    "cpp": "cpp",
    "cc": "cpp",
    "cxx": "cpp",
    "hpp": "cpp",
    "hh": "cpp",
    "hxx": "cpp",
    "C": "cpp",
    "H": "cpp",
    "caddy": "caddy",
    "css": "css",
    "diff": "diff",
    "patch": "diff",
    "ex": "elixir",
    "exs": "elixir",
    "gleam": "gleam",
    "go": "go",
    "html": "html",
    "htm": "html",
    "xhtml": "html",
    "lua": "lua",
    "md": "markdown",
    "markdown": "markdown",
    "mdx": "markdown",
    "nu": "nu",
    "odin": "odin",
    "sh": "bash",
    "bash": "bash",
    "zsh": "zsh",
    "sql": "sql",
    "svelte": "svelte",
    "typ": "typst",
    "vim": "vim",
    "yaml": "yaml",
    "yml": "yaml",
    "zig": "zig",
    "zon": "zig",
    # Languages whose filetype.lua rules use dynamic functions or aren't in Neovim
    "agda": "agda",
    "lagda": "agda",
    "apex": "apex",
    "asm": "asm",
    "s": "asm",
    "S": "asm",
    "circom": "circom",
    "cylc": "cylc",
    "d": "d",
    "di": "d",
    "dj": "djot",
    "djot": "djot",
    "ebnf": "ebnf",
    "eds": "eds",
    "eex": "eex",
    "heex": "heex",
    "leex": "heex",
    "fsd": "facility",
    "fidl": "fidl",
    "gap": "gap",
    "gd": "gdscript",
    "gdshader": "gdshader",
    "gdshaderinc": "gdshader",
    "gotmpl": "gotmpl",
    "gren": "gren",
    "groq": "groq",
    "hbs": "glimmer",
    "handlebars": "glimmer",
    "hlsl": "hlsl",
    "hlsli": "hlsl",
    "fx": "hlsl",
    "hocon": "hocon",
    "idl": "idl",
    "ispc": "ispc",
    "kcl": "kcl",
    "koto": "koto",
    "kql": "kusto",
    "ll": "llvm",
    "m": "objc",
    "mm": "objc",
    "m68k": "m68k",
    "mly": "menhir",
    "mll": "ocamllex",
    "mli": "ocaml_interface",
    "ml": "ocaml",
    "pio": "pioasm",
    "pp": "puppet",
    "promql": "promql",
    "psv": "psv",
    "ral": "ralph",
    "re": "re2c",
    "scfg": "scfg",
    "slim": "slim",
    "soql": "soql",
    "sosl": "sosl",
    "sp": "sourcepawn",
    "sproto": "sproto",
    "strace": "strace",
    "shtml": "superhtml",
    "stp": "systemtap",
    "tact": "tact",
    "tex": "latex",
    "ltx": "latex",
    "sty": "latex",
    "ttl": "turtle",
    "twig": "twig",
    "typoscript": "typoscript",
    "v": "v",
    "vrl": "vrl",
    "wgsl": "wgsl",
    "w": "wing",
    "wxml": "wxml",
    "ziggy": "ziggy",
    "ziggy-schema": "ziggy_schema",
    "slang": "slang",
    "ron": "ron",
    "kdl": "kdl",
    "just": "just",
    "hurl": "hurl",
    "wit": "wit",
    "roc": "roc",
    "slint": "slint",
    "templ": "templ",
    "tera": "tera",
    "vto": "vento",
    "prisma": "prisma",
    "astro": "astro",
    "vue": "vue",
    "nix": "nix",
    "tf": "terraform",
    "tfvars": "terraform",
    "hcl": "hcl",
    "proto": "proto",
    "graphql": "graphql",
    "gql": "graphql",
    "pkl": "pkl",
    "ncl": "nickel",
    "prql": "prql",
    "rego": "rego",
    "res": "rescript",
    "resi": "rescript",
    "sol": "solidity",
    "sw": "sway",
    "tl": "teal",
    "tsp": "typespec",
    "yuck": "yuck",
    "bicep": "bicep",
    "cairo": "cairo",
    "cue": "cue",
    "dhall": "dhall",
    "fnl": "fennel",
    "fish": "fish",
    "fs": "fsharp",
    "fsi": "fsharp",
    "fsx": "fsharp",
    "cs": "c_sharp",
    "csx": "c_sharp",
    "kt": "kotlin",
    "kts": "kotlin",
    "rb": "ruby",
    "rbs": "rbs",
    "dart": "dart",
    "swift": "swift",
    "java": "java",
    "scala": "scala",
    "sbt": "scala",
    "clj": "clojure",
    "cljs": "clojure",
    "cljc": "clojure",
    "edn": "clojure",
    "hs": "haskell",
    "erl": "erlang",
    "hrl": "erlang",
    "elm": "elm",
    "purs": "purescript",
    "nim": "nim",
    "r": "r",
    "R": "r",
    "jl": "julia",
    "php": "php",
    "pl": "perl",
    "pm": "perl",
    "ps1": "powershell",
    "psm1": "powershell",
    "psd1": "powershell",
    "groovy": "groovy",
    "gradle": "groovy",
    "scss": "scss",
    "xml": "xml",
    "svg": "xml",
    "xsd": "xml",
    "xslt": "xml",
    "csv": "csv",
    "tsv": "tsv",
    "ini": "ini",
    "cmake": "cmake",
    "mk": "make",
    "mak": "make",
    "rst": "rst",
    "bib": "bibtex",
    "erb": "embedded_template",
    "rhtml": "embedded_template",
    "jinja": "jinja",
    "jinja2": "jinja",
    "j2": "jinja",
    "liquid": "liquid",
    "pug": "pug",
    "jade": "pug",
    "razor": "razor",
    "cshtml": "razor",
    "glsl": "glsl",
    "vert": "glsl",
    "frag": "glsl",
    "comp": "glsl",
    "geom": "glsl",
    "tesc": "glsl",
    "tese": "glsl",
    "cu": "cuda",
    "cuh": "cuda",
    "sv": "systemverilog",
    "svh": "systemverilog",
    "vhd": "vhdl",
    "vhdl": "vhdl",
    "f90": "fortran",
    "f95": "fortran",
    "f03": "fortran",
    "f08": "fortran",
    "f": "fortran",
    "for": "fortran",
    "pas": "pascal",
    "ada": "ada",
    "adb": "ada",
    "ads": "ada",
    "awk": "awk",
    "tcl": "tcl",
    "rkt": "racket",
    "scm": "scheme",
    "ss": "scheme",
    "lisp": "commonlisp",
    "lsp": "commonlisp",
    "janet": "janet_simple",
    "vala": "vala",
    "ha": "hare",
    "json5": "json5",
    "hjson": "hjson",
    "jsonnet": "jsonnet",
    "libsonnet": "jsonnet",
    "bzl": "starlark",
    "star": "starlark",
    "bazel": "starlark",
    "thrift": "thrift",
    "capnp": "capnp",
    "smithy": "smithy",
    "http": "http",
    "jq": "jq",
    "po": "po",
    "pot": "po",
    "pem": "pem",
    "dts": "devicetree",
    "dtsi": "devicetree",
    "mlir": "mlir",
    "td": "tablegen",
    "nasm": "nasm",
    "ld": "linkerscript",
    "lds": "linkerscript",
    "desktop": "desktop",
    "properties": "properties",
    "textproto": "textproto",
    "pbtxt": "textproto",
    "txtpb": "textproto",
    "tape": "vhs",
    "usd": "usd",
    "usda": "usd",
    "yang": "yang",
    "rq": "sparql",
    "sparql": "sparql",
    "dot": "dot",
    "gv": "dot",
    "mmd": "mermaid",
    "mermaid": "mermaid",
    "beancount": "beancount",
    "ledger": "ledger",
    "journal": "ledger",
    "cook": "cooklang",
    "luau": "luau",
    "smk": "snakemake",
    "gn": "gn",
    "gni": "gn",
    "ninja": "ninja",
    "ino": "arduino",
    "bt": "bpftrace",
    "brs": "brightscript",
    "bp": "bp",
    "bb": "bitbake",
    "bbappend": "bitbake",
    "bbclass": "bitbake",
    "idr": "idris",
    "lidr": "idris",
    "tla": "tlaplus",
    "pony": "pony",
    "inko": "inko",
    "leo": "leo",
    "fc": "func",
    "ungram": "ungrammar",
    "tal": "uxntal",
    "smali": "smali",
    "nut": "squirrel",
    "tig": "tiger",
    "rasi": "rasi",
    "ql": "ql",
    "qll": "ql",
    "rnw": "rnoweb",
    "robot": "robot",
    "lalrpop": "lalrpop",
    "liq": "liquidsoap",
    "nqc": "nqc",
    "pod": "pod",
    "sface": "surface",
    "hoon": "hoon",
    "kos": "kos",
    "cmm": "t32",
    "elvish": "elvish",
    "elv": "elvish",
    "bass": "bass",
    "corn": "corn",
    "cpon": "cpon",
    "dtd": "dtd",
    "elsa": "elsa",
    "dsp": "faust",
    "fir": "firrtl",
    "forth": "forth",
    "fth": "forth",
    "4th": "forth",
    "fsh": "fsh",
    "m3u": "hlsplaylist",
    "m3u8": "hlsplaylist",
    "u": "unison",
    "rules": "udev",
}

CURATED_FILENAMES: dict[str, str] = {
    "Caddyfile": "caddy",
    "Dockerfile": "dockerfile",
    "Containerfile": "dockerfile",
    "Earthfile": "earthfile",
    "Makefile": "make",
    "makefile": "make",
    "GNUmakefile": "make",
    "CMakeLists.txt": "cmake",
    "Justfile": "just",
    "justfile": "just",
    ".justfile": "just",
    "go.mod": "gomod",
    "go.sum": "gosum",
    "go.work": "gowork",
    "Cargo.lock": "toml",
    "Cargo.toml": "toml",
    "flake.lock": "json",
    ".gitignore": "gitignore",
    ".gitattributes": "gitattributes",
    ".gitconfig": "git_config",
    ".gitmodules": "git_config",
    "COMMIT_EDITMSG": "gitcommit",
    "MERGE_MSG": "gitcommit",
    "TAG_EDITMSG": "gitcommit",
    "git-rebase-todo": "git_rebase",
    ".editorconfig": "editorconfig",
    "Jenkinsfile": "groovy",
    "Vagrantfile": "ruby",
    "Gemfile": "ruby",
    "Rakefile": "ruby",
    "Podfile": "ruby",
    "Fastfile": "ruby",
    "Brewfile": "ruby",
    "BUILD": "starlark",
    "BUILD.bazel": "starlark",
    "WORKSPACE": "starlark",
    "WORKSPACE.bazel": "starlark",
    "MODULE.bazel": "starlark",
    "meson.build": "meson",
    "meson_options.txt": "meson",
    "meson.options": "meson",
    "requirements.txt": "requirements",
    "MANIFEST.in": "pymanifest",
    "robots.txt": "robots_txt",
    "todo.txt": "todotxt",
    "passwd": "passwd",
    "ssh_config": "ssh_config",
    "sshd_config": "ssh_config",
    ".bashrc": "bash",
    ".bash_profile": "bash",
    ".bash_logout": "bash",
    ".profile": "bash",
    ".zshrc": "zsh",
    ".zshenv": "zsh",
    ".zprofile": "zsh",
    ".zlogin": "zsh",
    ".zlogout": "zsh",
    ".tmux.conf": "tmux",
    "tmux.conf": "tmux",
    "kitty.conf": "kitty",
    "zathurarc": "zathurarc",
    "sxhkdrc": "sxhkdrc",
    "rifle.conf": "rifleconf",
    "muttrc": "muttrc",
    ".muttrc": "muttrc",
    "neomuttrc": "muttrc",
    "hyprland.conf": "hyprlang",
    "nginx.conf": "nginx",
    "Kconfig": "kconfig",
    "qmldir": "qmldir",
    "Snakefile": "snakemake",
    ".Xresources": "xresources",
    ".Xdefaults": "xresources",
    ".XCompose": "xcompose",
    ".inputrc": "readline",
    "inputrc": "readline",
    "Android.bp": "bp",
    "Chart.yaml": "yaml",
}

# Common language identifier / filetype / fenced-code / injection aliases -> Tree-sitter parser
CURATED_ALIASES: dict[str, str] = {
    "rs": "rust",
    "py": "python",
    "pyi": "python",
    "python3": "python",
    "gyp": "python",
    "js": "javascript",
    "mjs": "javascript",
    "cjs": "javascript",
    "jsx": "javascript",
    "javascriptreact": "javascript",
    "ecma": "javascript",
    "ecmascript": "javascript",
    "ts": "typescript",
    "mts": "typescript",
    "cts": "typescript",
    "typescriptreact": "tsx",
    "typescript.tsx": "tsx",
    "sh": "bash",
    "shell": "bash",
    "shellscript": "bash",
    "md": "markdown",
    "mdx": "markdown",
    "pandoc": "markdown",
    "yml": "yaml",
    "c++": "cpp",
    "cc": "cpp",
    "cxx": "cpp",
    "hpp": "cpp",
    "hh": "cpp",
    "hxx": "cpp",
    "cs": "c_sharp",
    "csharp": "c_sharp",
    "golang": "go",
    "rb": "ruby",
    "pl": "perl",
    "kt": "kotlin",
    "kts": "kotlin",
    "fs": "fsharp",
    "fsi": "fsharp",
    "fsx": "fsharp",
    "hs": "haskell",
    "ml": "ocaml",
    "mli": "ocaml_interface",
    "erl": "erlang",
    "ex": "elixir",
    "exs": "elixir",
    "clj": "clojure",
    "cljs": "clojure",
    "cljc": "clojure",
    "tf": "terraform",
    "tfvars": "terraform",
    "terraform-vars": "terraform",
    "docker": "dockerfile",
    "makefile": "make",
    "automake": "make",
    "nushell": "nu",
    "viml": "vim",
    "vimscript": "vim",
    "typ": "typst",
    "jsonc": "json",
    "patch": "diff",
    "gitdiff": "diff",
    "tex": "latex",
    "bib": "bibtex",
    "lisp": "commonlisp",
    "ps1": "powershell",
    "pwsh": "powershell",
    "vlang": "v",
    "gitconfig": "git_config",
    "gitrebase": "git_rebase",
    "sshconfig": "ssh_config",
    "pbtxt": "textproto",
    "verilog": "systemverilog",
    "dosini": "ini",
    "confini": "ini",
    "qml": "qmljs",
    "bzl": "starlark",
    "tla": "tlaplus",
    "tape": "vhs",
    "htmlangular": "angular",
    "handlebars": "glimmer",
    "hbs": "glimmer",
    "html.handlebars": "glimmer",
    "eruby": "embedded_template",
    "erb": "embedded_template",
    "eelixir": "eex",
    "gdresource": "godot_resource",
    "gdshaderinc": "gdshader",
    "idris2": "idris",
    "janet": "janet_simple",
    "ld": "linkerscript",
    "neomuttrc": "muttrc",
    "ocamlinterface": "ocaml_interface",
    "poefilter": "poe_filter",
    "jproperties": "properties",
    "sbt": "scala",
    "shaderslang": "slang",
    "sface": "surface",
    "expect": "tcl",
    "udevrules": "udev",
    "tal": "uxntal",
    "uxn": "uxntal",
    "xsd": "xml",
    "xslt": "xml",
    "svg": "xml",
    "xdefaults": "xresources",
    "dts": "devicetree",
    "cook": "cooklang",
    "dsp": "faust",
    "fsd": "facility",
    "asm68k": "m68k",
    "trace32": "t32",
    "clientscript": "runescript",
    "haskellpersistent": "haskell_persistent",
    "objective-c": "objc",
    "objectivec": "objc",
    "proto3": "proto",
    "protobuf": "proto",
    "gql": "graphql",
    "hcl2": "hcl",
    "rsx": "rust",
    "svelte5": "svelte",
    "htm": "html",
    "xhtml": "html",
    "jl": "julia",
    "purs": "purescript",
    "fnl": "fennel",
    "rkt": "racket",
    "zon": "zig",
    "sol": "solidity",
    "caddyfile": "caddy",
    "cmakelists": "cmake",
}


def load_nvim_filetype_lua() -> str:
    lua_cmd = (
        "local f = io.open(vim.env.VIMRUNTIME .. '/lua/vim/filetype.lua', 'r'); "
        "if f then io.write(f:read('*a')); f:close() end"
    )
    res = subprocess.run(
        ["nvim", "--headless", "-c", f"lua {lua_cmd}", "-c", "q"],
        capture_output=True,
        text=True,
        check=True,
    )
    # nvim --headless may write to stdout or stderr depending on io.write
    return res.stdout if len(res.stdout) > 1000 else res.stderr


def parse_installable_parsers(parsers_lua: Path) -> list[str]:
    src = parsers_lua.read_text(encoding="utf-8")
    blocks = re.split(
        r"(?=^  (?:[a-zA-Z0-9_-]+|\['[^']+'\])\s*=\s*\{)", src, flags=re.M
    )
    names: list[str] = []
    for b in blocks[1:]:
        m = re.match(r"^  ([a-zA-Z0-9_-]+|\['[^']+'\])\s*=\s*\{", b)
        if m and "install_info" in b:
            names.append(m.group(1).strip("[]'\""))
    return sorted(set(names))


def parse_nvim_ts_filetypes(filetypes_lua: Path, parser_set: set[str]) -> dict[str, str]:
    src = filetypes_lua.read_text(encoding="utf-8")
    ft_to_parser: dict[str, str] = {p: p for p in parser_set}
    for m in re.finditer(r"^\s*([a-zA-Z0-9_]+)\s*=\s*\{([^}]+)\}", src, re.M):
        lang = m.group(1)
        if lang not in parser_set:
            continue
        for ft in re.findall(r"'([^']+)'", m.group(2)):
            ft_to_parser[ft.lower()] = lang
    return ft_to_parser


def parse_nvim_runtime_tables(
    nft_src: str, ft_to_parser: dict[str, str]
) -> tuple[dict[str, str], dict[str, str]]:
    ext_m = re.search(r"local extension = \{(.*?)\n\}", nft_src, re.S)
    fn_m = re.search(r"local filename = \{(.*?)\n\}", nft_src, re.S)
    if not ext_m or not fn_m:
        raise RuntimeError("Could not locate extension/filename tables in filetype.lua")

    ext_map: dict[str, str] = {}
    for m in re.finditer(
        r"^\s*(?:\['([^']+)'\]|([a-zA-Z0-9_]+))\s*=\s*'([^']+)'", ext_m.group(1), re.M
    ):
        ext = m.group(1) or m.group(2)
        ft = m.group(3).lower()
        if ft in ft_to_parser:
            ext_map[ext] = ft_to_parser[ft]

    fn_map: dict[str, str] = {}
    for m in re.finditer(
        r"^\s*(?:\['([^']+)'\]|([a-zA-Z0-9_]+))\s*=\s*'([^']+)'", fn_m.group(1), re.M
    ):
        fn = m.group(1) or m.group(2)
        ft = m.group(3).lower()
        if ft in ft_to_parser:
            fn_map[fn] = ft_to_parser[ft]

    return ext_map, fn_map


def rust_str(s: str) -> str:
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"') + '"'


def emit_str_slice(name: str, items: list[str], vis: str = "pub(crate)") -> str:
    lines = [f"{vis} const {name}: &[&str] = &["]
    for item in items:
        lines.append(f"    {rust_str(item)},")
    lines.append("];")
    return "\n".join(lines)


def emit_pair_slice(name: str, items: list[tuple[str, str]]) -> str:
    lines = [f"pub(crate) const {name}: &[(&str, &str)] = &["]
    for k, v in items:
        lines.append(f"    ({rust_str(k)}, {rust_str(v)}),")
    lines.append("];")
    return "\n".join(lines)


def main() -> int:
    nvim_ts_dir = Path(sys.argv[1]) if len(sys.argv) > 1 else DEFAULT_NVIM_TS_DIR
    parsers = parse_installable_parsers(nvim_ts_dir / "lua/nvim-treesitter/parsers.lua")
    parser_set = set(parsers)

    ft_to_parser = parse_nvim_ts_filetypes(
        nvim_ts_dir / "plugin/filetypes.lua", parser_set
    )

    nft_src = load_nvim_filetype_lua()
    ext_map, fn_map = parse_nvim_runtime_tables(nft_src, ft_to_parser)

    # Overlay curated extensions, filenames, and aliases (curated takes priority)
    for k, v in CURATED_EXTENSIONS.items():
        assert v in parser_set, f"Curated extension {k!r} -> unknown parser {v!r}"
        ext_map[k] = v

    for k, v in CURATED_FILENAMES.items():
        assert v in parser_set, f"Curated filename {k!r} -> unknown parser {v!r}"
        fn_map[k] = v

    alias_map: dict[str, str] = {}
    for ft, lang in ft_to_parser.items():
        if ft != lang:
            alias_map[ft] = lang
    for k, v in CURATED_ALIASES.items():
        assert v in parser_set, f"Curated alias {k!r} -> unknown parser {v!r}"
        if k.lower() != v:
            alias_map[k.lower()] = v

    # Split case-sensitive vs lowercase extensions/filenames for fast exact-then-lower lookup
    ext_items = sorted(ext_map.items(), key=lambda kv: kv[0])
    fn_items = sorted(fn_map.items(), key=lambda kv: kv[0])
    alias_items = sorted(alias_map.items(), key=lambda kv: kv[0])

    out = [
        "// @generated by scripts/sync-languages.py from nvim-treesitter + Neovim filetype.lua — do not edit by hand.",
        "",
        emit_str_slice("TREESITTER_LANGUAGES", parsers, vis="pub"),
        "",
        emit_pair_slice("FILENAME_TO_LANGUAGE", fn_items),
        "",
        emit_pair_slice("EXTENSION_TO_LANGUAGE", ext_items),
        "",
        emit_pair_slice("ALIAS_TO_LANGUAGE", alias_items),
        "",
    ]
    OUT_FILE.write_text("\n".join(out), encoding="utf-8")

    covered = set(ext_map.values()) | set(fn_map.values())
    uncovered = sorted(parser_set - covered)
    print(
        f"Wrote {OUT_FILE}: {len(parsers)} parsers, {len(ext_items)} extensions, "
        f"{len(fn_items)} filenames, {len(alias_items)} aliases "
        f"({len(covered)}/{len(parsers)} parsers have path rules; "
        f"{len(uncovered)} injection-only/no-ext: {', '.join(uncovered)})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
