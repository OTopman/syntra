fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Windows defaults to a 1 MB main-thread stack (vs. 8 MB on Unix);
        // reserve 32 MB so debug builds of the recursive interpreter/compiler
        // handle self-hosting workloads cleanly.
        match std::env::var("CARGO_CFG_TARGET_ENV").as_deref() {
            Ok("msvc") => println!("cargo:rustc-link-arg-bins=/STACK:33554432"),
            _ => println!("cargo:rustc-link-arg-bins=-Wl,--stack,33554432"),
        }
    }
}
