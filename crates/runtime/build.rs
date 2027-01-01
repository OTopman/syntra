use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn compile_c_archive(out_dir: &Path, src: &str, stem: &str, target: &str) {
    println!("cargo:rerun-if-changed={src}");
    let is_msvc = target.contains("windows") && target.contains("msvc");
    if is_msvc {
        let obj_path = out_dir.join(format!("{stem}.obj"));
        let lib_path = out_dir.join(format!("{stem}.lib"));
        let target_features = env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
        let crt_flag = if target_features.split(',').any(|f| f == "crt-static") {
            "/MT"
        } else {
            "/MD"
        };

        let status = Command::new("cl.exe")
            .arg("/nologo")
            .arg("/c")
            .arg("/O2")
            .arg(crt_flag)
            .arg("/D_CRT_SECURE_NO_WARNINGS")
            .arg("/W3")
            .arg(format!("/Fo:{}", obj_path.display()))
            .arg(src)
            .status()
            .expect("invoke MSVC cl.exe");
        assert!(status.success(), "compiling {src} with cl.exe failed");

        let lib_status = Command::new("lib.exe")
            .arg("/nologo")
            .arg(format!("/OUT:{}", lib_path.display()))
            .arg(&obj_path)
            .status()
            .expect("invoke MSVC lib.exe");
        assert!(lib_status.success(), "archiving {stem} with lib.exe failed");
    } else {
        let obj_path = out_dir.join(format!("{stem}.o"));
        let lib_path = out_dir.join(format!("lib{stem}.a"));
        let cc = env::var("CC").unwrap_or_else(|_| "cc".to_string());
        let ar_bin = env::var("AR").unwrap_or_else(|_| "ar".to_string());

        let mut cmd = Command::new(&cc);
        cmd.arg("-c").arg("-O2");
        if target.contains("apple-darwin") {
            if target.starts_with("x86_64-") {
                cmd.arg("-arch").arg("x86_64");
            } else if target.starts_with("aarch64-") {
                cmd.arg("-arch").arg("arm64");
            }
        }
        if !target.contains("windows") {
            cmd.arg("-fPIC");
        }
        let status = cmd
            .arg("-Wall")
            .arg("-Wextra")
            .arg(src)
            .arg("-o")
            .arg(&obj_path)
            .status()
            .expect("invoke system C compiler");
        assert!(status.success(), "compiling {src} failed");

        let ar = Command::new(&ar_bin)
            .arg("rcs")
            .arg(&lib_path)
            .arg(&obj_path)
            .status()
            .expect("archive native static library");
        assert!(ar.success(), "archiving {stem} failed");
    }

    println!("cargo:rustc-link-lib=static={stem}");
}

fn main() {
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR set by cargo"));
    let target = env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-link-search=native={}", out_dir.display());

    compile_c_archive(&out_dir, "native/syntra_tls.c", "syntra_tls", &target);
    compile_c_archive(&out_dir, "native/syntra_jit.c", "syntra_jit", &target);
    compile_c_archive(&out_dir, "native/syntra_ffi.c", "syntra_ffi", &target);
    compile_c_archive(&out_dir, "native/syntra_db.c", "syntra_db", &target);
    compile_c_archive(&out_dir, "native/syntra_crypto.c", "syntra_crypto", &target);
    compile_c_archive(&out_dir, "native/syntra_io.c", "syntra_io", &target);

    if target.contains("linux") {
        println!("cargo:rustc-link-lib=dl");
    } else if target.contains("windows") {
        println!("cargo:rustc-link-lib=ws2_32");
        println!("cargo:rustc-link-lib=crypt32");
    }
}
