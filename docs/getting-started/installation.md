# Installation Guide

This guide covers building and installing the Syntra compiler and runtime toolchain (`syn`) on your machine.

---

## 💻 System Requirements

The current workspace has been built and tested on macOS x86_64. Native Linux and Windows sandbox acceptance is still open, so this guide does not claim those targets are fully verified.

### Prerequisites

To compile the Syntra toolchain from source, ensure you have:
* **Rust & Cargo:** Install a current stable toolchain via [rustup.rs](https://rustup.rs):
  ```bash
  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  ```
* **Git:** Version 2.30+
* **C Compiler / Linker:** `clang` or `gcc` (macOS Xcode Command Line Tools: `xcode-select --install`)

---

## 🔨 Building the Toolchain from Source

1. Clone the Syntra repository:
   ```bash
   git clone https://github.com/syntra-lang/syntra.git
   cd syntra
   ```

2. Build the unified driver binary (`syn`):
   ```bash
   cargo build --release --bin syn
   ```

   The resulting executable will be placed in `target/release/syn`.

3. Verify the CLI starts:
   ```bash
   ./target/release/syn --help
   ```

---

## 🌐 Adding `syn` to Your System PATH

To invoke `syn` from any terminal session without specifying its absolute path, install it to your user binary directory:

### On macOS / Linux:
```bash
# Option A: Copy to Cargo bin directory (if ~/.cargo/bin is in your PATH)
cp target/release/syn ~/.cargo/bin/

# Option B: Symlink to /usr/local/bin (requires administrator privileges)
sudo ln -sf "$(pwd)/target/release/syn" /usr/local/bin/syn
```

Confirm that the binary is discoverable:
```bash
which syn
# Output: /Users/<user>/.cargo/bin/syn
syn --help
```

### On Windows:
```powershell
# Copy to Cargo bin folder
Copy-Item target\release\syn.exe "$env:USERPROFILE\.cargo\bin\syn.exe"
```

---

## 🧪 Validating Your Installation

Run the workspace test suite on your system:

```bash
cargo test --workspace
```

The workspace contains 12 crates. Test coverage and platform-specific acceptance continue to evolve; the current passing test count is reported by Cargo rather than hard-coded here.

Next, continue to the [**Quickstart Tutorial**](quickstart.md) to create your first Syntra project.
