use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn temp_test_dir(label: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "syntra_sprint6_{label}_{}_{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn cli_build_with_debug_info_flag_emits_dwarf_and_runs() {
    let dir = temp_test_dir("dwarf_cli");
    let src_path = dir.join("app.syn");
    let bin_path = dir.join(format!("app_bin{}", std::env::consts::EXE_SUFFIX));

    fs::write(
        &src_path,
        r#"
func compute(int x): int {
    int doubled = x * 2;
    return doubled;
}

func main(): int {
    int ans = compute(21);
    println(ans);
    return 0;
}
"#,
    )
    .expect("write app.syn");

    let build_out = Command::new(syn_bin())
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&bin_path)
        .arg("-g")
        .arg("--debug-map")
        .current_dir(&dir)
        .output()
        .expect("run syn build -g");
    assert!(
        build_out.status.success(),
        "syn build -g failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build_out.stdout),
        String::from_utf8_lossy(&build_out.stderr)
    );

    let sidecar_path = PathBuf::from(format!("{}.syndbg.json", bin_path.display()));
    assert!(
        sidecar_path.exists(),
        "expected sidecar debug map at {}",
        sidecar_path.display()
    );
    let sidecar_text = fs::read_to_string(&sidecar_path).expect("read sidecar");
    assert!(sidecar_text.contains("\"compute\""));
    assert!(sidecar_text.contains("\"main\""));

    let run_out = Command::new(&bin_path).output().expect("execute app_bin");
    assert_eq!(run_out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "42");

    #[cfg(target_os = "linux")]
    {
        let bin_bytes = fs::read(&bin_path).expect("read ELF binary");
        assert!(
            bin_bytes
                .windows(b".debug_info".len())
                .any(|w| w == b".debug_info"),
            "expected .debug_info section in ELF binary built with -g"
        );
        assert!(
            bin_bytes
                .windows(b".debug_line".len())
                .any(|w| w == b".debug_line"),
            "expected .debug_line section in ELF binary built with -g"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn stdlib_compress_checksums_roundtrip_and_bomb_protection() {
    let dir = temp_test_dir("compress");
    let root = repo_root();
    let src_path = dir.join("compress_test.syn");

    fs::write(
        &src_path,
        r#"
import compress;

func main(): int {
    // 1. Standard IEEE 802.3 CRC-32 test vectors
    int crcEmpty = Crc32.computeString("");
    if (Crc32.toHex(crcEmpty) != "00000000") {
        println("crcEmpty=" + Crc32.toHex(crcEmpty));
        return 1;
    }
    int crcVec = Crc32.computeString("123456789");
    if (Crc32.toHex(crcVec) != "cbf43926") {
        println("crcVec=" + Crc32.toHex(crcVec));
        return 2;
    }

    // 2. RFC 1950 Adler-32 test vector ("Wikipedia" -> 0x11e60398)
    int adler = Adler32.computeString("Wikipedia");
    if (Adler32.toHex(adler) != "11e60398") {
        println("adler=" + Adler32.toHex(adler));
        return 3;
    }

    // 3. LZ77 ("SLZ1") lossless roundtrip with repetition & multi-byte UTF-8
    string payload = "";
    int rep = 0;
    while (rep < 16) {
        payload = payload + "Syntra-SLZ1-stream-compression-vector-";
        rep = rep + 1;
    }
    payload = payload + "Ω≈ç√";

    int[] rawBytes = CompressUtf8.encodeString(payload);
    int[] compressed = LzCodec.compressString(payload);
    if (compressed.length() >= rawBytes.length()) {
        println("expected compression ratio < 1.0");
        return 4;
    }

    string restored = LzCodec.decompressString(compressed, rawBytes.length());
    if (restored != payload) {
        println("roundtrip mismatch");
        return 5;
    }

    // Empty roundtrip
    int[] emptyComp = LzCodec.compressString("");
    string emptyRestored = LzCodec.decompressString(emptyComp, 0);
    if (emptyRestored != "") {
        return 6;
    }

    // 4. Decompression bomb protection (maxOutputBytes < declared uncompressed size)
    bool bombBlocked = false;
    try {
        string bad = LzCodec.decompressString(compressed, 8);
    } catch (err) {
        bombBlocked = true;
    }
    if (bombBlocked == false) {
        println("bomb check failed");
        return 7;
    }

    // 5. CRC-32 trailer tamper detection
    int[] tampered = [];
    int idx = 0;
    while (idx < compressed.length()) {
        tampered.push(compressed[idx]);
        idx = idx + 1;
    }
    int lastIdx = tampered.length() - 1;
    tampered[lastIdx] = tampered[lastIdx] ^ 255;

    bool tamperBlocked = false;
    try {
        string badCrc = LzCodec.decompressString(tampered, rawBytes.length());
    } catch (err2) {
        tamperBlocked = true;
    }
    if (tamperBlocked == false) {
        println("tamper check failed");
        return 8;
    }

    return 0;
}
"#,
    )
    .expect("write compress_test.syn");

    let interp = Command::new(syn_bin())
        .arg("test")
        .arg(&src_path)
        .current_dir(&root)
        .output()
        .expect("run syn test compress_test.syn");
    assert!(
        interp.status.success(),
        "Interpreter stdlib/compress test failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let native = Command::new(syn_bin())
        .arg("test")
        .arg("--native")
        .arg(&src_path)
        .current_dir(&root)
        .output()
        .expect("run syn test --native compress_test.syn");
    assert!(
        native.status.success(),
        "Native stdlib/compress test failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&native.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}
