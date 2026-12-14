# Self-Hosting Compiler (`syn-self`)

Syntra includes a self-hosting native compiler written in Syntra itself across:
* Driver: `src/syn_self.syn`
* Modules: `stdlib/syntax.syn`, `stdlib/checker.syn`, `stdlib/sir.syn`, `stdlib/codegen.syn`, `stdlib/llvm_codegen.syn`, and `stdlib/loader.syn`

## Bootstrap Verification Status

The workspace integration suite (`crates/cli/tests/test_self_hosting.rs`) continuously verifies:
1. **Stage 1:** The Rust `syn` compiler builds `src/syn_self.syn` into a native `syn_self` Stage-1 executable.
2. **Stage 2:** Stage-1 `syn_self` compiles `src/syn_self.syn` into Stage-2 assembly and executable.
3. **Stage 3 Convergence:** Stage-2 `syn_self` compiles `src/syn_self.syn` into Stage-3 assembly and confirms deterministic Stage-2 == Stage-3 bootstrap convergence.
4. **Feature & Backend Parity:** Self-hosted compilation covers scoping, short-circuiting, floats, divisions/remainders, strings, classes/constructors, loops, maps, `try`/`catch`, `arm64`/`x86_64` assembly emission, and `--release` LLVM IR mode.

## Production Guidance

While Stage-1 → Stage-2 → Stage-3 bootstrap convergence is verified in CI, the **Rust `syn` toolchain (`crates/cli`) remains the primary, officially supported production compiler** because it integrates the full Cranelift + LLVM ThinLTO backends, complete standard library/FFI/database/crypto lowering, LSP/DAP servers, and pure-Rust verified package manager.
