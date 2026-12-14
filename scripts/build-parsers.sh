#!/usr/bin/env bash
# Compile Tree-sitter parsers defined in runtime/nvim-treesitter/lua/nvim-treesitter/parsers.lua
# into shared libraries (<out_dir>/<lang>.so) for vee-syntax.
#
# Usage:
#   scripts/build-parsers.sh [lang1 lang2 ...]
#   OUT_DIR=~/.local/share/vee/parsers scripts/build-parsers.sh rust zig lua
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PARSERS_LUA="$REPO_ROOT/runtime/nvim-treesitter/lua/nvim-treesitter/parsers.lua"
OUT_DIR="${OUT_DIR:-${HOME}/.local/share/vee/parsers}"
BUILD_DIR="${BUILD_DIR:-/tmp/vee-ts-build}"
CC_BIN="${CC:-cc}"
CXX_BIN="${CXX:-c++}"

if [[ ! -f "$PARSERS_LUA" ]]; then
    echo "Error: $PARSERS_LUA not found. Run: git submodule update --init --recursive" >&2
    exit 1
fi

mkdir -p "$OUT_DIR" "$BUILD_DIR"

if [[ $# -gt 0 ]]; then
    LANGS=("$@")
else
    LANGS=(
        bash c c3 caddy comment cpp css diff go javascript jsdoc json lua
        markdown markdown_inline nu python regex rust sql toml tsx typescript
        typst vim vimdoc yaml zig
    )
fi

python3 - "$PARSERS_LUA" "$OUT_DIR" "$BUILD_DIR" "$CC_BIN" "$CXX_BIN" "${LANGS[@]}" << 'PYEOF'
import os, re, shutil, subprocess, sys

parsers_lua, out_dir, build_dir, cc_bin, cxx_bin = sys.argv[1:6]
langs = sys.argv[6:]

with open(parsers_lua, "r", encoding="utf-8") as f:
    lua_src = f.read()

def parse_entry(lang):
    m = re.search(rf"^\s*{re.escape(lang)}\s*=\s*\{{(.*?)^\s*\}},", lua_src, re.M | re.S)
    if not m:
        return None
    block = m.group(1)
    url = re.search(r"url\s*=\s*'([^']+)'", block)
    rev = re.search(r"revision\s*=\s*'([^']+)'", block)
    loc = re.search(r"location\s*=\s*'([^']+)'", block)
    if not url:
        return None
    return {
        "url": url.group(1),
        "revision": rev.group(1) if rev else None,
        "location": loc.group(1) if loc else None,
    }

ext = "dylib" if sys.platform == "darwin" else ("dll" if sys.platform in ("win32", "msys", "cygwin") else "so")
pic_flag = [] if sys.platform in ("win32", "msys", "cygwin") else ["-fPIC"]

for lang in langs:
    info = parse_entry(lang)
    if not info:
        print(f"[skip] {lang}: not found in parsers.lua", file=sys.stderr)
        continue
    repo_dir = os.path.join(build_dir, lang)
    if not os.path.isdir(repo_dir):
        subprocess.check_call(["git", "clone", "--depth", "1", info["url"], repo_dir], stdout=subprocess.DEVNULL)
    if info["revision"]:
        subprocess.call(["git", "-C", repo_dir, "fetch", "--depth", "1", "origin", info["revision"]], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.call(["git", "-C", repo_dir, "checkout", "-q", info["revision"]], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    src_dir = os.path.join(repo_dir, info["location"], "src") if info["location"] else os.path.join(repo_dir, "src")
    parser_c = os.path.join(src_dir, "parser.c")
    if not os.path.isfile(parser_c):
        print(f"[skip] {lang}: parser.c not found in {src_dir}", file=sys.stderr)
        continue

    out_so = os.path.join(out_dir, f"{lang}.{ext}")
    objs = []
    parser_obj = os.path.join(build_dir, f"{lang}_parser.o")
    subprocess.check_call([cc_bin, "-O2", *pic_flag, "-I", src_dir, "-c", parser_c, "-o", parser_obj])
    objs.append(parser_obj)

    scanner_c = os.path.join(src_dir, "scanner.c")
    scanner_cc = os.path.join(src_dir, "scanner.cc")
    linker = cc_bin
    if os.path.isfile(scanner_c):
        sobj = os.path.join(build_dir, f"{lang}_scanner.o")
        subprocess.check_call([cc_bin, "-O2", *pic_flag, "-I", src_dir, "-c", scanner_c, "-o", sobj])
        objs.append(sobj)
    elif os.path.isfile(scanner_cc):
        sobj = os.path.join(build_dir, f"{lang}_scanner.o")
        subprocess.check_call([cxx_bin, "-O2", *pic_flag, "-std=c++14", "-I", src_dir, "-c", scanner_cc, "-o", sobj])
        objs.append(sobj)
        linker = cxx_bin

    shared_flag = "-dynamiclib" if sys.platform == "darwin" else "-shared"
    subprocess.check_call([linker, shared_flag, "-o", out_so, *objs])
    print(f"[ok]   {lang} -> {out_so}")
PYEOF
