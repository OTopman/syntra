# Editor Setup (VS Code & Cursor)

Syntra ships a workspace-trust-gated TypeScript editor extension (`v1.0.0`) with full IntelliSense, live LSP diagnostics, interactive DAP debugging, Test Explorer, document formatting, and manifest validation for both `syntra.toml` and `Package.syn`.

---

## 📦 Automated Installation

From the root of the Syntra repository, run:

```bash
./install_extension.sh
```

This builds `syn` if needed, compiles the TypeScript extension via `tsc -p ./`, and installs only the runtime extension files into:
* **VS Code:** `~/.vscode/extensions/syntra-lang`
* **Cursor:** `~/.cursor/extensions/syntra-lang` (when `~/.cursor` is present)

### Reloading Your Editor
After running `./install_extension.sh`:
1. Open VS Code or Cursor in a **Trusted Workspace** (untrusted workspaces keep syntax highlighting active while blocking local `syn lsp` / `syn debug --dap` process execution).
2. Press `Cmd+Shift+P` (macOS) or `Ctrl+Shift+P` (Linux/Windows).
3. Run `Developer: Reload Window`.
4. Open any `.syn`, `syntra.toml`, or `Package.syn` file.

---

## ✨ Extension Features

### 1. Context-Aware IntelliSense & Scope-Aware Refactoring
* **Standard Library & Built-in Completions:** Typing `.` on `System`, `Math`, `File`, `Dir`, `Json`, `Crypto`, `Sqlite`, `TcpListener`, `TcpStream`, `WebSocket`, `Task`, `Channel`, `ThreadPool`, `Mutex`, `AtomicInt`, `Signal`, or `Dependency` surfaces full typed completions, hover docs, and signature help.
* **Collection & Instance Members:** Completions and hover documentation for arrays, maps, strings, `this.`, `super.`, class properties, methods, and namespaces.
* **Scope-Aware Rename & References:** Local variable renames (`F2`) and references stay scoped to the enclosing function, method, or constructor — including interpolated string expressions (`$"val={x}"`).

### 2. Package Manifest IntelliSense (`syntra.toml` & `Package.syn`)
* Real-time section validation, hover docs, and completions for `[package]`, `[build]` (including `link_libs`, `memory_domains`), `[security]` (`allow_ffi`), and `[dependencies]`.
* Full `Dependency.*` constructors and option completions inside `Package.syn`.

### 3. Integrated DAP Debugger & Test Explorer
* Press `F5` or run **Syntra: Debug Active File** to launch `syn debug --dap` with breakpoints, function breakpoints, stepping, stack inspection, variables, and expression evaluation.
* Built-in **Test Explorer** discovers `*_test.syn` / `test_*.syn` suites and runs individual tests via `syn test --filter`.

### 4. Interactive Status Bar & Formatting
* Status bar shows live LSP health (`Syntra (LSP: Ready)` / `Offline`) and opens the Quick Actions Menu (Run, Debug, Build Native, Build Debug, Test, Check, Format, Generate Docs, Install Packages, Restart LSP).

---

## ⚙️ Configuration Settings

```json
{
  "syntra.lsp.enabled": true,
  "syntra.lsp.path": "syn",
  "syntra.format.onSave": true,
  "syntra.sar.enabled": true,
  "syntra.intellisense.clientSideCompletions": true
}
```

Next, explore the [**Language Reference**](../language/index.md) or [**Production Deployment Guide**](../PRODUCTION_GUIDE.md).
