# Syntra Language Support for VS Code (`syntra-lang`)

Official VS Code and Cursor extension for the **Syntra** programming language (`v1.0.0`).

## Features

- **Syntax Highlighting**: TextMate grammars for `.syn` / `.sy` / `Package.syn` (including `$"...{expr}"` string interpolation, nested block comments `/* ... */`, doc comments `///`, and all v1.0.0 standard-library types), `schema.kestrel` / `*.kestrel` Kestrel ORM schemas (with snippets), and dedicated `syntra.toml` manifest highlighting.
- **Language Server Protocol (`syn lsp`)**:
  - Live debounced syntax, type, and memory-domain diagnostics with request cancellation (`$/cancelRequest`) and automatic file-watcher refresh on external `.syn`/`Package.syn` changes.
  - Full-workspace `.syn` indexing (open and unopened files), semantically scoped cross-file References & Rename (protecting read-only `vendor/` and `stdlib/` packages), and workspace-wide Symbol Search (`Cmd+T` / `Ctrl+T`).
  - Type-safe autocomplete (including workspace-package auto-imports), signature help, hover docs, Go to Definition (`F12`) with full implementation preview (`LocationLink`), Go to Type Definition, and Go to Implementation.
  - Full AST Semantic Tokens, Inlay Hints (inferred types and call-site parameter names), CodeLens (`Run`, `Debug`, `Run Test`, `Run Test (Native)`, and clickable reference counts), Call Hierarchy, Type Hierarchy, Smart Selection Range, Range Formatting, and Code Actions (auto-imports, `Implement missing interface methods`, `Generate missing match arms`, and `Organize Imports`).
  - Multi-root workspace support across LSP, Test Explorer, Tasks, and Commands.
- **Interactive Debugging (`syn debug --dap`)**: Breakpoints, call stacks, local variables, stepping, and expression evaluation directly in VS Code.
- **Built-in Commands & Quick Actions Menu**:
  - Run (`syn run`), Run Fast (`syn run --fast`), Run with SAR (`syn run --sar`)
  - Build Native (`syn build`), Build Release LLVM `-O3` (`syn build --release`), Build Debug (`syn build -g --debug-map`)
  - Test Explorer & commands (`syn test`, `syn test --native`)
  - Check (`syn check`), Format (`syn fmt`), Docs (`syn doc`), Install (`syn install`), and SECE Experiments (`syn experiment`)
- **Workspace Trust Security**: Syntax highlighting and offline editing work in untrusted workspaces; spawning local `syn` binaries (LSP, DAP, tasks, tests, and CLI commands) requires a trusted workspace.

---

## Installation

### Method 1: Install `.vsix` from GitHub Releases (Recommended)
Download `syntra-lang-1.0.0.vsix` from the Syntra GitHub Release page, then run:

```bash
code --install-extension syntra-lang-1.0.0.vsix
```

### Method 2: Automated Script from Source (macOS / Linux)
From the repository root:

```bash
./install_extension.sh
```

Then press `Cmd+Shift+P` (or `Ctrl+Shift+P`) and run **`Developer: Reload Window`**.

### Method 3: Manual Copy (Windows / macOS / Linux)
Compile the extension first (`cd editors/vscode/syntra-lang && npm ci && npm run compile`), then copy the extension files into your editor's extensions directory:

```powershell
# Windows (PowerShell)
$src = "C:\path\to\syntra\editors\vscode\syntra-lang"
$dst = "$env:USERPROFILE\.vscode\extensions\syntra-lang"
New-Item -ItemType Directory -Force $dst | Out-Null
Copy-Item -Recurse -Force "$src\package.json","$src\README.md","$src\language-configuration.json","$src\toml-language-configuration.json","$src\out","$src\syntaxes","$src\snippets","$src\icons" $dst
```

Then reload VS Code (**`Developer: Reload Window`**).

---

## Configuration & Automatic Binary Detection

In a trusted workspace, the extension automatically resolves `syn` in this order:
1. Configured `syntra.lsp.path` (application-scoped setting; supports `~` expansion)
2. `${workspaceFolder}/target/debug/syn` or `${workspaceFolder}/target/release/syn`
3. `~/.syntra/bin/syn` (standard Syntra installer location)
4. `~/.cargo/bin/syn`
5. `/opt/homebrew/bin/syn` or `/usr/local/bin/syn` (macOS / Unix)
6. System `PATH` (`syn` / `syn.exe`)

Custom configuration example (`settings.json`):

```json
{
  "syntra.lsp.path": "~/.syntra/bin/syn",
  "syntra.lsp.enabled": true,
  "syntra.inlayHints.enabled": true,
  "syntra.codeLens.enabled": true,
  "syntra.format.onSave": false
}
```
