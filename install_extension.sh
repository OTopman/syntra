#!/usr/bin/env bash
set -euo pipefail

# Resolve repository root
DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
EXT_SRC="$DIR/editors/vscode/syntra-lang"
VSCODE_DEST="$HOME/.vscode/extensions/syntra-lang"
CURSOR_DEST="$HOME/.cursor/extensions/syntra-lang"

echo "=================================================="
echo "Installing Syntra VS Code / Cursor Extension..."
echo "=================================================="

# 1. Ensure syn binary is built
if [ ! -f "$DIR/target/release/syn" ] && [ ! -f "$DIR/target/debug/syn" ]; then
    echo "Building 'syn' binary..."
    cargo build --bin syn
else
    echo "Found built 'syn' binary."
fi

# 2. Compile TypeScript extension source
echo "Compiling TypeScript IntelliSense extension..."
(
    cd "$EXT_SRC"
    if [ ! -x "./node_modules/.bin/tsc" ]; then
        npm ci
    fi
    ./node_modules/.bin/tsc -p ./
)

install_into() {
    local dest="$1"
    rm -rf "$dest"
    mkdir -p "$dest"
    for item in package.json README.md CHANGELOG.md language-configuration.json toml-language-configuration.json out syntaxes snippets icons; do
        if [ -e "$EXT_SRC/$item" ]; then
            cp -R "$EXT_SRC/$item" "$dest/"
        fi
    done
    echo "Installed extension to: $dest"
}

install_into "$VSCODE_DEST"
if [ -d "$HOME/.cursor" ]; then
    install_into "$CURSOR_DEST"
fi

echo ""
echo "SUCCESS! Reload your editor window ('Developer: Reload Window') to activate."
echo "=================================================="
