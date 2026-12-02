# Syntra Language Extension for VS Code (`syntra-lang`)

Official lightweight VS Code extension for the **Syntra** programming language.

## Features

- **Full Syntax Highlighting**: TextMate grammar for keywords (`fn`, `class`, `Task`, `Channel`, `ThreadPool`, `select`), strings with string interpolation (`\{expr}`), doc-comments (`///`), and types.
- **Interactive Language Server Protocol (LSP)**: Direct zero-dependency connection to `syn lsp`:
  - **Live Diagnostics**: Real-time syntax and type error squiggles as you type.
  - **Autocomplete & IntelliSense**: Keywords, built-in standard library classes, methods, and functions.
  - **Hover Documentation**: Detailed type signatures and markdown doc-comments on hover.
  - **Go to Definition**: Jump directly to functions, classes, and variable declarations (`F12`).
  - **Document Outline / Symbols**: File outline of classes, functions, and methods (`Ctrl+Shift+O` / `Cmd+Shift+O`).

---

## Installation

### Method 1: Automated Script (Fastest & Recommended)
Run the automated installation script from the project root:

```bash
./install_extension.sh
```

Then in VS Code, press `Cmd+Shift+P` (or `Ctrl+Shift+P`) and run **`Developer: Reload Window`**.

---

### Method 2: Manual Copy

Set `SYNTRA_ROOT` to your Syntra checkout, then copy the extension folder:

```bash
# macOS / Linux
SYNTRA_ROOT="/path/to/syntra"
mkdir -p ~/.vscode/extensions/syntra-lang
cp -R "$SYNTRA_ROOT/editors/vscode/syntra-lang/." ~/.vscode/extensions/syntra-lang/

# Windows (Command Prompt)
set SYNTRA_ROOT=C:\path\to\syntra
xcopy /E /I "%SYNTRA_ROOT%\editors\vscode\syntra-lang" "%USERPROFILE%\.vscode\extensions\syntra-lang"
```

Then restart or reload VS Code:
1. Press `Cmd+Shift+P` (macOS) or `Ctrl+Shift+P` (Windows/Linux).
2. Select **`Developer: Reload Window`**.

---

### Method 3: Symlink

If you prefer symlinking for live development:

```bash
SYNTRA_ROOT="$(git rev-parse --show-toplevel)"
ln -sfn "$SYNTRA_ROOT/editors/vscode/syntra-lang" ~/.vscode/extensions/syntra-lang
```

---

## Configuration & Automatic Binary Detection

The extension automatically looks for the `syn` executable in:
1. `${workspaceFolder}/target/debug/syn` (automatic when working inside this repository!)
2. `${workspaceFolder}/target/release/syn`
3. `~/.cargo/bin/syn`
4. Standard system `PATH`

If you have installed `syn` in a custom directory, you can specify its path in your VS Code `settings.json`:

```json
{
  "syntra.lsp.path": "/path/to/syn",
  "syntra.lsp.enabled": true
}
```

Use `"syn"` to resolve the executable from `PATH`. When this repository is the active workspace, the extension automatically detects its local debug or release binary.
