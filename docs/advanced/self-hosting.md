# Self-Hosting Compiler

The repository contains experimental Syntra source for compiler components in `src/syn_self.syn` and `stdlib/`. The current audit has not verified that these components compile Syntra itself or produce a usable standalone compiler. The supported compiler path remains the Rust toolchain.

The source tree includes lexer, parser, checker, SIR-lowering, and assembly-like code-generation components. Their end-to-end coverage, generated-code correctness, and bootstrap reproducibility remain open acceptance work. Do not treat the presence of these components as evidence of a completed self-hosting bootstrap.

See the [remediation roadmap](../../audit_output/independent_review_2026-11-25/10-remediation-roadmap.md) for the open compiler and self-hosting acceptance requirements.
