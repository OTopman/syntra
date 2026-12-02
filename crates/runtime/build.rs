use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn compile_c_archive(out_dir: &Path, src: &str, obj_name: &str, lib_name: &str) {
    println!("cargo:rerun-if-changed={src}");
    let obj_path = out_dir.join(obj_name);
    let lib_path = out_dir.join(format!("lib{lib_name}.a"));

    let status = Command::new("cc")
        .arg("-c")
        .arg("-O2")
        .arg("-fPIC")
        .arg("-Wall")
        .arg("-Wextra")
        .arg(src)
        .arg("-o")
        .arg(&obj_path)
        .status()
        .expect("invoke system C compiler");
    assert!(status.success(), "compiling {src} failed");

    let ar = Command::new("ar")
        .arg("rcs")
        .arg(&lib_path)
        .arg(&obj_path)
        .status()
        .expect("archive native static library");
    assert!(ar.success(), "archiving {lib_name} failed");

    println!("cargo:rustc-link-lib=static={lib_name}");
}

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR set by cargo"));
    let target = env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-link-search=native={}", out_dir.display());

    compile_c_archive(
        &out_dir,
        "native/syntra_tls.c",
        "syntra_tls.o",
        "syntra_tls",
    );
    compile_c_archive(
        &out_dir,
        "native/syntra_jit.c",
        "syntra_jit.o",
        "syntra_jit",
    );

    if target.contains("linux") {
        println!("cargo:rustc-link-lib=dl");
    }
}
