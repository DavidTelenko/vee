#!/usr/bin/env bash
# Fetch latest Tree-sitter queries from nvim-treesitter/nvim-treesitter into runtime/queries/
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BASE_URL="https://raw.githubusercontent.com/nvim-treesitter/nvim-treesitter/main/runtime/queries"
LANGS=(rust python javascript typescript tsx json toml c bash ecma jsx)

for lang in "${LANGS[@]}"; do
    mkdir -p "$REPO_ROOT/runtime/queries/$lang"
    for query in highlights.scm indents.scm locals.scm; do
        url="$BASE_URL/$lang/$query"
        if curl -fsSL "$url" -o "$REPO_ROOT/runtime/queries/$lang/$query" 2>/dev/null; then
            echo "Fetched $lang/$query"
        fi
    done
done
echo "Done refreshing nvim-treesitter queries into runtime/queries/"
