# Installation Guide

This guide covers installing the Syntra `v1.0.0` compiler and runtime toolchain (`syn`) via prebuilt SHA-256 verified installers or from source.

---

## ⚡ Quick Install (SHA-256 Verified Prebuilt Archives)

### macOS & Linux (`x86_64` and `arm64`)
Compatible with POSIX `/bin/sh` (`dash`), `bash`, and `zsh`:

```sh
curl -fsSL https://raw.githubusercontent.com/OTopman/syntra/main/scripts/install.sh | sh
```

The installer verifies `SHA256SUMS.txt` before extracting, rejects archive traversal entries, installs `syn` (and `syntra-sandbox-supervisor` on Linux) atomically into `$HOME/.syntra/bin`, and installs the standard library into `$HOME/.syntra/share/syntra/stdlib`.

### Windows (`x86_64`)
```powershell
irm https://raw.githubusercontent.com/OTopman/syntra/main/scripts/install.ps1 | iex
```

---

## 💻 Platform Support Notes

* **macOS (`x86_64`, `arm64`) & Linux (`x86_64`, `arm64`):** Full native toolchain (`syn run`, `syn build`, `syn build --release`), verified OpenSSL TLS 1.2/1.3, SQLite3, PostgreSQL v3.0, constant-time cryptography, LSP, and DAP.
  * **Linux SECE Strict Sandbox:** Supported on hosts with delegated cgroup v2 and unprivileged user namespaces via the bundled `bin/syntra-sandbox-supervisor`.
  * **macOS SECE Sandbox:** Runs in best-effort `Guarded` mode (Strict mode fails closed).
* **Windows (`x86_64` MSVC):** Supported CLI/interpreter/package/crypto/LSP/DAP workflows; SECE sandbox runs in `Guarded` mode (Job Objects), and native verified TLS on Windows is not yet implemented (fails closed).

---

## 🔨 Building the Toolchain from Source

### Prerequisites
* **Rust & Cargo:** Stable toolchain (`1.75+`) via [rustup.rs](https://rustup.rs)
* **Git:** Version 2.30+
* **C Compiler / Linker:** `clang` (recommended for `--release` LLVM ThinLTO builds) or `gcc` on Unix; MSVC Build Tools on Windows

### Build Steps
1. Clone the repository:
   ```bash
   git clone https://github.com/OTopman/syntra.git
   cd syntra
   ```

2. Build the release `syn` binary (and `syntra-sandbox-supervisor` on Linux):
   ```bash
   cargo build --release --bin syn
   # On Linux, also build the Tier-1 strict sandbox supervisor:
   cargo build --release -p syntra_sandbox --bin syntra-sandbox-supervisor
   ```

3. Verify the CLI:
   ```bash
   ./target/release/syn --version
   # Output: syn 1.0.0
   ```

---

## 🌐 Adding `syn` to Your System PATH

### macOS / Linux
```bash
export PATH="$HOME/.syntra/bin:$PATH"
# Or if built from source:
cp target/release/syn ~/.cargo/bin/
```

### Windows (PowerShell — User PATH, avoids `setx` 1024-char truncation)
```powershell
$bin = "$HOME\.syntra\bin"
$u = [Environment]::GetEnvironmentVariable('Path', 'User')
if ($u -notlike "*$bin*") {
    [Environment]::SetEnvironmentVariable('Path', "$bin;$u", 'User')
}
```

---

## 🧪 Validating Your Installation

```bash
cargo test --workspace --all-targets -- --test-threads=1
python3 tests/run_soak_and_fuzz.py --fuzz-iters 50000
```

Next, continue to the [**Quickstart Tutorial**](quickstart.md) or [**Production Deployment Guide**](../PRODUCTION_GUIDE.md).
