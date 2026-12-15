#!/bin/sh
# Format (or check formatting of) Rust (.rs) and TOML (.toml) files.
# Usage:
#   scripts/format.sh [--all]               Format all tracked .rs and .toml files
#   scripts/format.sh --check [--all | ...] Check formatting without modifying files
#   scripts/format.sh <file1> <file2> ...   Format only the specified .rs/.toml files
#   scripts/format.sh --install-hook        Configure git core.hooksPath to .githooks

set -eu

NL='
'

resolve_tool() {
    tool="$1"

    if found="$(command -v "$tool" 2>/dev/null)"; then
        printf '%s\n' "$found"
        return 0
    fi

    # Unix Neovim Mason bin
    if [ -n "${HOME:-}" ] && [ -x "$HOME/.local/share/nvim/mason/bin/$tool" ]; then
        printf '%s\n' "$HOME/.local/share/nvim/mason/bin/$tool"
        return 0
    fi

    # Windows Neovim Mason (prefer native .exe over .cmd wrapper in MSYS2/Git Bash)
    if [ -n "${LOCALAPPDATA:-}" ]; then
        for candidate in \
            "$LOCALAPPDATA/nvim-data/mason/packages/$tool/$tool.exe" \
            "$LOCALAPPDATA/nvim-data/mason/bin/$tool.exe" \
            "$LOCALAPPDATA/nvim-data/mason/bin/$tool"
        do
            if [ -x "$candidate" ]; then
                printf '%s\n' "$candidate"
                return 0
            fi
        done
    fi

    return 1
}

check_mode=0
all_mode=0
install_hook=0
files=""

while [ "$#" -gt 0 ]; do
    case "$1" in
        --check)
            check_mode=1
            ;;
        --all)
            all_mode=1
            ;;
        --install-hook)
            install_hook=1
            ;;
        -h|--help)
            sed -n '2,7p' "$0" | sed 's/^# \{0,1\}//'
            exit 0
            ;;
        --)
            shift
            while [ "$#" -gt 0 ]; do
                files="${files}${1}${NL}"
                shift
            done
            break
            ;;
        -*)
            printf 'format.sh: unknown option: %s\n' "$1" >&2
            exit 2
            ;;
        *)
            files="${files}${1}${NL}"
            ;;
    esac
    shift
done

if [ "$install_hook" -eq 1 ]; then
    git config core.hooksPath .githooks
    printf 'Configured git core.hooksPath = .githooks\n'
    exit 0
fi

if [ "$all_mode" -eq 1 ] || [ -z "$files" ]; then
    files="$(git ls-files -- '*.rs' '*.toml')${NL}"
fi

rs_files=""
toml_files=""

old_ifs="$IFS"
set -f
IFS="$NL"
for f in $files; do
    [ -n "$f" ] || continue
    [ -f "$f" ] || continue
    case "$f" in
        *.rs)
            rs_files="${rs_files}${f}${NL}"
            ;;
        *.toml)
            toml_files="${toml_files}${f}${NL}"
            ;;
    esac
done
IFS="$old_ifs"
set +f

status=0

if [ -n "$rs_files" ]; then
    if ! rustfmt_bin="$(resolve_tool rustfmt)"; then
        printf 'format.sh: error: `rustfmt` not found on PATH or Mason.\n' >&2
        printf 'Install with: rustup component add rustfmt\n' >&2
        printf '(Bypass hook with: git commit --no-verify)\n' >&2
        exit 1
    fi

    old_ifs="$IFS"
    set -f
    IFS="$NL"
    # shellcheck disable=SC2086
    set -- $rs_files
    IFS="$old_ifs"
    set +f

    if [ "$check_mode" -eq 1 ]; then
        "$rustfmt_bin" --edition 2024 --check "$@" || status=1
    else
        "$rustfmt_bin" --edition 2024 "$@" || status=1
    fi
fi

if [ -n "$toml_files" ]; then
    if ! taplo_bin="$(resolve_tool taplo)"; then
        printf 'format.sh: error: `taplo` not found on PATH or Mason.\n' >&2
        printf 'Install with: cargo install taplo-cli  (or :MasonInstall taplo in Neovim)\n' >&2
        printf '(Bypass hook with: git commit --no-verify)\n' >&2
        exit 1
    fi

    old_ifs="$IFS"
    set -f
    IFS="$NL"
    # shellcheck disable=SC2086
    set -- $toml_files
    IFS="$old_ifs"
    set +f

    if [ "$check_mode" -eq 1 ]; then
        RUST_LOG="${RUST_LOG:-warn}" "$taplo_bin" fmt --check "$@" || status=1
    else
        RUST_LOG="${RUST_LOG:-warn}" "$taplo_bin" fmt "$@" || status=1
    fi
fi

exit "$status"
