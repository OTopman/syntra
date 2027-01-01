// Self-hosted native codegen (`stdlib/codegen.syn`) targets x86-64 System V and AArch64 assembly.
#![cfg(all(unix, any(target_arch = "x86_64", target_arch = "aarch64")))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock must be after the Unix epoch")
        .as_nanos();
    let temp_dir = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), nonce));
    fs::create_dir_all(&temp_dir).expect("create unique self-hosting test directory");
    temp_dir
}

fn build_syn_self(temp_dir: &Path) -> PathBuf {
    let syn_self_src = repo_root().join("src/syn_self.syn");
    assert!(syn_self_src.exists(), "src/syn_self.syn must exist");
    let syn_self_bin = temp_dir.join("syn_self_bin");
    let build_out = Command::new(syn_bin())
        .arg("build")
        .arg(&syn_self_src)
        .arg("-o")
        .arg(&syn_self_bin)
        .current_dir(temp_dir)
        .output()
        .expect("Failed to invoke bootstrap compiler on syn_self.syn");
    assert!(
        build_out.status.success(),
        "Failed to build syn_self compiler:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build_out.stdout),
        String::from_utf8_lossy(&build_out.stderr)
    );
    assert!(syn_self_bin.exists(), "syn_self binary must be created");
    syn_self_bin
}

#[test]
#[allow(clippy::zombie_processes)]
fn test_self_hosting_loop_variable_codegen_and_execution() {
    let temp_dir = unique_temp_dir("syntra_self_host");
    let syn_self_bin = build_syn_self(&temp_dir);

    let cf_src = repo_root().join("examples/control_flow_test.syn");
    let sentinel = temp_dir.join("shell_injection_marker");
    let output_arg = "cf_via_self'; touch shell_injection_marker; #";
    let cf_bin = temp_dir.join(output_arg);

    let self_compile_status = Command::new(&syn_self_bin)
        .arg(&cf_src)
        .arg("--emit-asm")
        .arg("-o")
        .arg(output_arg)
        .current_dir(&temp_dir)
        .status()
        .expect("Failed to invoke syn_self binary on control_flow_test.syn");
    assert!(
        self_compile_status.success(),
        "syn_self failed to compile control_flow_test.syn"
    );
    assert!(cf_bin.exists(), "cf_via_self executable must exist");
    let cf_asm = PathBuf::from(format!("{}.s", cf_bin.display()));
    assert!(cf_asm.exists(), "self-hosted assembly must exist");
    assert!(
        !sentinel.exists(),
        "self-hosted output path was interpreted as shell syntax"
    );

    let asm_content = fs::read_to_string(&cf_asm).expect("Read emitted assembly");
    #[cfg(target_arch = "x86_64")]
    assert!(
        asm_content.contains("mov qword ptr [rbp - 8], rax"),
        "Emitted x86-64 assembly must write updated variable back to [rbp - 8]"
    );
    #[cfg(target_arch = "aarch64")]
    assert!(
        asm_content.contains("stp x29, x30, [sp, #-16]!")
            && asm_content.contains("stur x9, [x29, #-8]"),
        "Emitted AArch64 assembly must establish frame and write updated variable back to [x29, #-8]"
    );

    let start = Instant::now();
    let mut child = Command::new(&cf_bin)
        .spawn()
        .expect("Failed to spawn cf_via_self");

    let timeout = Duration::from_secs(5);
    let mut exit_status = None;
    while start.elapsed() < timeout {
        if let Ok(Some(_)) = child.try_wait() {
            exit_status = child.wait().ok();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    if exit_status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
        panic!("FATAL: cf_via_self hung in infinite loop (FIND-008 regression)");
    }

    let code = exit_status.unwrap().code();
    assert_eq!(
        code,
        Some(5),
        "cf_via_self must terminate with exit code 5 (15 -> loop to 10 -> loop to 5)"
    );

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_self_hosting_div_rem_strings_classes_ctors_and_stack_args_parity() {
    let temp_dir = unique_temp_dir("syntra_self_host_parity");
    let syn_self_bin = build_syn_self(&temp_dir);

    // 1. Positive end-to-end parity: div, rem, const.str, println, classes, constructors,
    //    field initializers, setfield/getfield at multiple offsets, methods, and >6 stack args.
    let prog_src = r#"
class Counter {
    public int value;
    public int step = 3;
    public string label;

    new(int startVal, string label) {
        this.value = startVal;
        this.label = label;
    }

    func bump(int times): int {
        int i = 0;
        while (i < times) {
            this.value = this.value + this.step;
            i = i + 1;
        }
        return this.value;
    }

    func getLabel(): string {
        return this.label;
    }
}

class DefaultPair {
    public int left;
    public int right;
}

func weightedSum9(int a, int b, int c, int d, int e, int f, int g, int h, int k): int {
    return a + b + c + d + e + f + (g * 2) + (h * 3) + (k * 4);
}

func main(): int {
    int q = 85 / 7;
    int r = 85 % 7;
    int nq = -29 / 6;
    int nr = -29 % 6;
    println("self-host-banner");
    println(q);
    println(r);
    println(nq);
    println(nr);
    println(true);
    println(false);

    Counter c = new Counter(10, "ctr-alpha");
    int bumped = c.bump(4);
    c.step = 5;
    int bumped2 = c.bump(2);
    println(c.getLabel());
    println(bumped);
    println(bumped2);

    DefaultPair dp = new DefaultPair();
    dp.left = 14;
    dp.right = 28;
    println(dp.left + dp.right);

    int many = weightedSum9(1, 2, 3, 4, 5, 6, 7, 8, 9);
    println(many);

    if (q != 12 || r != 1 || bumped != 22 || bumped2 != 32 || many != 95) {
        return 99;
    }
    return 42;
}
"#;
    let src_path = temp_dir.join("rich_self.syn");
    let out_bin = temp_dir.join("rich_self_bin");
    fs::write(&src_path, prog_src).unwrap();

    let compile_out = Command::new(&syn_self_bin)
        .arg(&src_path)
        .arg("-o")
        .arg(&out_bin)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert!(
        compile_out.status.success(),
        "syn_self failed on rich_self.syn:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&compile_out.stdout),
        String::from_utf8_lossy(&compile_out.stderr)
    );
    assert!(out_bin.exists(), "rich_self_bin must exist");

    let self_run = Command::new(&out_bin)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    let interp_run = Command::new(syn_bin())
        .arg("run")
        .arg(&src_path)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert!(
        interp_run.status.success(),
        "syn run failed on self006_parity.syn:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&interp_run.stdout),
        String::from_utf8_lossy(&interp_run.stderr)
    );
    assert_eq!(self_run.status.code(), Some(42));

    let self_stdout = String::from_utf8_lossy(&self_run.stdout).into_owned();
    let interp_stdout = String::from_utf8_lossy(&interp_run.stdout).into_owned();
    let stripped_interp = interp_stdout
        .strip_suffix("\n[Program exited with code: 42]\n")
        .unwrap_or(&interp_stdout);
    assert_eq!(self_stdout, stripped_interp);

    // 2. Division by zero in self-hosted output aborts cleanly with exit code 1 (no SIGFPE)
    let div_zero_src = "func hideZero(int x): int { return x - x; }\nfunc main(): int { int z = hideZero(5); return 10 / z; }\n";
    let dz_path = temp_dir.join("div_zero.syn");
    let dz_bin = temp_dir.join("div_zero_bin");
    fs::write(&dz_path, div_zero_src).unwrap();
    let dz_build = Command::new(&syn_self_bin)
        .arg(&dz_path)
        .arg("-o")
        .arg(&dz_bin)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert!(dz_build.status.success());
    let dz_run = Command::new(&dz_bin)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert_eq!(dz_run.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&dz_run.stdout).contains("Division by zero"));

    // 3. Unknown SIR opcode in NativeCodegen fails closed instead of silently omitting instructions
    let codegen_guard_src = format!(
        r#"
import "{}/stdlib/codegen.syn";

func main(): int {{
    SirModule m = new SirModule("bad_sir");
    SirFunction f = new SirFunction("main", Type.Int());
    SirBlock b = new SirBlock(0);
    SirValue v = new SirValue(0, Type.Int());
    Span sp = new Span(0, 0, 1, 1);
    b.addInstruction(new SirInstruction(v, "unsupported.custom.op", "1", "", "", sp));
    b.setTerminator(new SirTerminator("ret", "v0", 0, 0));
    f.addBlock(b);
    m.addFunction(f);

    NativeCodegen cg = new NativeCodegen(m);
    string out = cg.generateModule();
    if (cg.hasErrors()) {{
        return 0;
    }}
    return 1;
}}
"#,
        repo_root().display()
    );
    let cg_path = temp_dir.join("cg_unknown_op.syn");
    fs::write(&cg_path, codegen_guard_src).unwrap();
    let cg_run = Command::new(syn_bin())
        .arg("run")
        .arg(&cg_path)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert!(cg_run.status.success());
    assert!(String::from_utf8_lossy(&cg_run.stdout).contains("[Program exited with code: 0]"));

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_self_hosting_diagnostics_imports_containment_and_checker_rejections() {
    let temp_dir = unique_temp_dir("syntra_self_host_neg");
    let syn_self_bin = build_syn_self(&temp_dir);

    // 1. SELF-001 & SELF-004: Syntax errors, lexer errors, unresolved functions, and bad method/ctor calls
    //    must exit nonzero and produce NO .s or executable output.
    let invalid_programs = [
        (
            "malformed_delimiter",
            "func main(): int { int x = (1 + 2; return x; }\n",
        ),
        (
            "unknown_lexer_char",
            "func main(): int { int x = 1 @ 2; return x; }\n",
        ),
        (
            "unterminated_string",
            "func main(): int { string s = \"unterminated; return 0; }\n",
        ),
        (
            "unterminated_comment",
            "/* comment never ends\nfunc main(): int { return 0; }\n",
        ),
        (
            "unresolved_global_call",
            "func main(): int { return missingGlobalFn(1, 2); }\n",
        ),
        (
            "unknown_class_method",
            "class Item { public int x; }\nfunc main(): int { Item it = new Item(); return it.noSuchMethod(); }\n",
        ),
        (
            "method_arity_mismatch",
            "class Calc { func add(int a, int b): int { return a + b; } }\nfunc main(): int { Calc c = new Calc(); return c.add(10); }\n",
        ),
        (
            "method_arg_type_mismatch",
            "class Calc { func inc(int a): int { return a + 1; } }\nfunc main(): int { Calc c = new Calc(); return c.inc(\"not_an_int\"); }\n",
        ),
        (
            "ctor_arity_mismatch",
            "class Boxed { new(int a) {} }\nfunc main(): int { Boxed b = new Boxed(1, 2); return 0; }\n",
        ),
    ];

    for (name, bad_src) in invalid_programs {
        let src_file = temp_dir.join(format!("neg_{name}.syn"));
        let out_bin = temp_dir.join(format!("neg_{name}_bin"));
        let out_asm = temp_dir.join(format!("neg_{name}_bin.s"));
        fs::write(&src_file, bad_src).unwrap();

        let out = Command::new(&syn_self_bin)
            .arg(&src_file)
            .arg("-o")
            .arg(&out_bin)
            .current_dir(&temp_dir)
            .output()
            .unwrap();
        assert!(
            !out.status.success(),
            "syn_self should reject invalid case '{name}', stdout:\n{}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(
            !out_bin.exists(),
            "syn_self must not produce binary for invalid case '{name}'"
        );
        assert!(
            !out_asm.exists(),
            "syn_self must not produce assembly for invalid case '{name}'"
        );
    }

    // 2. SELF-005 (Positive): Dot-segment aliases, symlink aliases, and mutual cycles deduplicate canonically
    let pkg_dir = temp_dir.join("pkg");
    let sub_dir = pkg_dir.join("sub");
    fs::create_dir_all(&sub_dir).unwrap();

    fs::write(
        pkg_dir.join("shared.syn"),
        "func sharedVal(): int { return 21; }\n",
    )
    .unwrap();
    fs::write(
        sub_dir.join("cycle_b.syn"),
        "import \"../cycle_a.syn\";\nimport \".././shared.syn\";\nfunc fromB(): int { return sharedVal() + 10; }\n",
    )
    .unwrap();
    fs::write(
        pkg_dir.join("cycle_a.syn"),
        "import \"./sub/cycle_b.syn\";\nfunc fromA(): int { return fromB() + 11; }\n",
    )
    .unwrap();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(pkg_dir.join("shared.syn"), pkg_dir.join("alias_shared.syn"))
            .unwrap();
    }
    #[cfg(not(unix))]
    {
        fs::copy(pkg_dir.join("shared.syn"), pkg_dir.join("alias_shared.syn")).unwrap();
    }

    let alias_main = pkg_dir.join("main.syn");
    fs::write(
        &alias_main,
        "import \"./shared.syn\";\nimport \"./sub/../shared.syn\";\nimport \"./alias_shared.syn\";\nimport \"./cycle_a.syn\";\nfunc main(): int { return fromA(); }\n",
    )
    .unwrap();
    let alias_bin = temp_dir.join("alias_cycle_bin");
    let alias_out = Command::new(&syn_self_bin)
        .arg(&alias_main)
        .arg("-o")
        .arg(&alias_bin)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert!(
        alias_out.status.success(),
        "canonical alias/cycle program should compile:\n{}",
        String::from_utf8_lossy(&alias_out.stdout)
    );
    let alias_run = Command::new(&alias_bin)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert_eq!(alias_run.status.code(), Some(42));

    // 3. SELF-005 (Negative): Missing nested import must fail closed
    let broken_dir = temp_dir.join("broken_nested");
    fs::create_dir_all(&broken_dir).unwrap();
    fs::write(
        broken_dir.join("mid.syn"),
        "import \"./does_not_exist.syn\";\nfunc midVal(): int { return 1; }\n",
    )
    .unwrap();
    let broken_main = broken_dir.join("main.syn");
    fs::write(
        &broken_main,
        "import \"./mid.syn\";\nfunc main(): int { return midVal(); }\n",
    )
    .unwrap();
    let broken_bin = temp_dir.join("broken_nested_bin");
    let broken_out = Command::new(&syn_self_bin)
        .arg(&broken_main)
        .arg("-o")
        .arg(&broken_bin)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert!(
        !broken_out.status.success(),
        "missing nested import must fail compilation"
    );
    assert!(!broken_bin.exists());

    // 4. SELF-005 (Negative): '..' traversal and symlink escaping rootProjectDir must fail closed
    fs::write(
        temp_dir.join("outside_secret.syn"),
        "func secret(): int { return 7; }\n",
    )
    .unwrap();
    let confined_dir = temp_dir.join("confined_app");
    fs::create_dir_all(&confined_dir).unwrap();
    let traversal_main = confined_dir.join("escape_dots.syn");
    fs::write(
        &traversal_main,
        "import \"../outside_secret.syn\";\nfunc main(): int { return secret(); }\n",
    )
    .unwrap();
    let traversal_bin = temp_dir.join("traversal_bin");
    let traversal_out = Command::new(&syn_self_bin)
        .arg(&traversal_main)
        .arg("-o")
        .arg(&traversal_bin)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert!(
        !traversal_out.status.success(),
        "parent traversal escaping project root must fail closed"
    );
    assert!(!traversal_bin.exists());

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            temp_dir.join("outside_secret.syn"),
            confined_dir.join("escape_link.syn"),
        )
        .unwrap();
        let symlink_escape_main = confined_dir.join("escape_sym.syn");
        fs::write(
            &symlink_escape_main,
            "import \"./escape_link.syn\";\nfunc main(): int { return secret(); }\n",
        )
        .unwrap();
        let sym_bin = temp_dir.join("sym_escape_bin");
        let sym_out = Command::new(&syn_self_bin)
            .arg(&symlink_escape_main)
            .arg("-o")
            .arg(&sym_bin)
            .current_dir(&temp_dir)
            .output()
            .unwrap();
        assert!(
            !sym_out.status.success(),
            "symlink escaping project root must fail closed"
        );
        assert!(!sym_bin.exists());
    }

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_self_hosting_aliasing_scoping_short_circuit_and_arm64_asm() {
    let temp_dir = unique_temp_dir("syntra_self_host_s1");
    let syn_self_bin = build_syn_self(&temp_dir);

    let parity_src = r#"
func hideZero(int x): int {
    return x - x;
}

func weightedSum10(int a, int b, int c, int d, int e, int f, int g, int h, int k, int m): int {
    return a + b + c + d + e + f + (g * 2) + (h * 3) + (k * 4) + (m * 5);
}

func main(): int {
    // 1. SELF-006 non-aliasing: copy binding must not alias original variable slot
    int x = 10;
    int y = x;
    y = 99;
    println(x);
    println(y);
    if (x != 10 || y != 99) {
        return 11;
    }

    // 2. SELF-006 block lexical scoping & shadowing
    int shadowed = 7;
    if (true) {
        int shadowed = 55;
        println(shadowed);
        if (shadowed != 55) {
            return 12;
        }
    }
    println(shadowed);
    if (shadowed != 7) {
        return 13;
    }

    // 3. SELF-006 short-circuit && and || must not evaluate RHS when determined by LHS
    bool scAnd = false && ((10 / hideZero(5)) == 1);
    bool scOr = true || ((10 / hideZero(5)) == 1);
    bool scChainAnd = true && false && ((10 / hideZero(5)) == 1);
    bool scChainOr = false || true || ((10 / hideZero(5)) == 1);
    bool bothTrue = (x == 10) && (y == 99);
    bool oneTrue = (x == 11) || (y == 99);
    println(scAnd);
    println(scOr);
    println(scChainAnd);
    println(scChainOr);
    println(bothTrue);
    println(oneTrue);
    if (scAnd != false || scOr != true || scChainAnd != false || scChainOr != true) {
        return 14;
    }
    if (bothTrue != true || oneTrue != true) {
        return 15;
    }

    int sum10 = weightedSum10(1, 2, 3, 4, 5, 6, 7, 8, 9, 10);
    int negDiv = (-29) / 6;
    int negRem = (-29) % 6;
    println(sum10);
    println(negDiv);
    println(negRem);
    println("line1\n\t\"escaped\"\\end");
    return 0;
}
"#;
    let src_path = temp_dir.join("self006_parity.syn");
    let native_bin = temp_dir.join("self006_bin");
    fs::write(&src_path, parity_src).unwrap();

    let build_out = Command::new(&syn_self_bin)
        .arg(&src_path)
        .arg("-o")
        .arg(&native_bin)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "syn_self failed on self006_parity.syn:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build_out.stdout),
        String::from_utf8_lossy(&build_out.stderr)
    );

    let self_run = Command::new(&native_bin)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert_eq!(self_run.status.code(), Some(0));

    let interp_run = Command::new(syn_bin())
        .arg("run")
        .arg(&src_path)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert!(
        interp_run.status.success(),
        "syn run failed on self006_parity.syn:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&interp_run.stdout),
        String::from_utf8_lossy(&interp_run.stderr)
    );

    let self_stdout = String::from_utf8_lossy(&self_run.stdout).into_owned();
    let interp_stdout = String::from_utf8_lossy(&interp_run.stdout).into_owned();
    let stripped_interp = interp_stdout
        .strip_suffix("\n[Program exited with code: 0]\n")
        .unwrap_or(&interp_stdout);
    assert_eq!(self_stdout, stripped_interp);

    // 4. Emit AArch64 assembly explicitly via --arch aarch64 -S and validate syntax
    let arm64_asm = temp_dir.join("self006_arm64.s");
    let arm64_out = Command::new(&syn_self_bin)
        .arg(&src_path)
        .arg("-S")
        .arg("--arch")
        .arg("aarch64")
        .arg("-o")
        .arg(&arm64_asm)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert!(
        arm64_out.status.success(),
        "syn_self --arch aarch64 -S failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&arm64_out.stdout),
        String::from_utf8_lossy(&arm64_out.stderr)
    );
    let arm64_text = fs::read_to_string(&arm64_asm).unwrap();
    assert!(arm64_text.contains("stp x29, x30, [sp, #-16]!"));
    assert!(arm64_text.contains("sdiv x9, x10, x11"));
    assert!(arm64_text.contains("msub x9, x9, x11, x10"));
    assert!(arm64_text.contains("bl _printf") || arm64_text.contains("bl printf"));
    assert!(!arm64_text.contains(".intel_syntax noprefix"));

    #[cfg(target_os = "macos")]
    {
        let arm64_obj = temp_dir.join("self006_arm64.o");
        let clang_arm64 = Command::new("clang")
            .arg("-arch")
            .arg("arm64")
            .arg("-c")
            .arg(&arm64_asm)
            .arg("-o")
            .arg(&arm64_obj)
            .current_dir(&temp_dir)
            .output()
            .unwrap();
        assert!(
            clang_arm64.status.success(),
            "clang -arch arm64 -c failed to assemble emitted AArch64 code:\n{}\n--- ASM ---\n{}",
            String::from_utf8_lossy(&clang_arm64.stderr),
            arm64_text
        );
        assert!(arm64_obj.exists());
    }

    // 5. SELF-007: control bytes in string literals are octal-escaped inside .asciz
    let escape_test_src = format!(
        r#"
import "{}/stdlib/codegen.syn";

func main(): int {{
    NativeCodegen cg = new NativeCodegen(new SirModule("esc"));
    string escaped = cg.escapeAsciz("A" + String.fromCharCode(7) + String.fromCharCode(27) + String.fromCharCode(127) + "Z");
    if (escaped == "A\\007\\033\\177Z") {{
        return 0;
    }}
    return 1;
}}
"#,
        repo_root().display()
    );
    let esc_path = temp_dir.join("self007_esc.syn");
    fs::write(&esc_path, escape_test_src).unwrap();
    let esc_run = Command::new(syn_bin())
        .arg("run")
        .arg(&esc_path)
        .current_dir(&temp_dir)
        .output()
        .unwrap();
    assert!(esc_run.status.success());
    assert!(String::from_utf8_lossy(&esc_run.stdout).contains("[Program exited with code: 0]"));

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_self_hosting_stage2_and_stage3_bootstrap_convergence() {
    let temp_dir = unique_temp_dir("syntra_bootstrap_conv");
    let stage1_bin = build_syn_self(&temp_dir);
    let root = repo_root();

    let stage2_bin = temp_dir.join("syn_self_stage2");
    let stage2_asm_path = PathBuf::from(format!("{}.s", stage2_bin.display()));
    let stage2_out = Command::new(&stage1_bin)
        .arg("src/syn_self.syn")
        .arg("--emit-asm")
        .arg("--rt")
        .arg("crates/runtime/native/syntra_rt.c")
        .arg("-o")
        .arg(&stage2_bin)
        .current_dir(&root)
        .output()
        .expect("Failed to invoke Stage-1 syn_self on src/syn_self.syn");
    assert!(
        stage2_out.status.success(),
        "Stage-1 syn_self failed building Stage-2:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&stage2_out.stdout),
        String::from_utf8_lossy(&stage2_out.stderr)
    );
    assert!(stage2_bin.exists(), "Stage-2 compiler binary must exist");
    assert!(stage2_asm_path.exists(), "Stage-2 assembly must exist");

    let stage3_bin = temp_dir.join("syn_self_stage3");
    let stage3_asm_path = PathBuf::from(format!("{}.s", stage3_bin.display()));
    let stage3_out = Command::new(&stage2_bin)
        .arg("src/syn_self.syn")
        .arg("--emit-asm")
        .arg("--rt")
        .arg("crates/runtime/native/syntra_rt.c")
        .arg("-o")
        .arg(&stage3_bin)
        .current_dir(&root)
        .output()
        .expect("Failed to invoke Stage-2 syn_self on src/syn_self.syn");
    assert!(
        stage3_out.status.success(),
        "Stage-2 syn_self failed building Stage-3:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&stage3_out.stdout),
        String::from_utf8_lossy(&stage3_out.stderr)
    );
    assert!(stage3_bin.exists(), "Stage-3 compiler binary must exist");
    assert!(stage3_asm_path.exists(), "Stage-3 assembly must exist");

    // Fixed-point check: Stage-2 and Stage-3 must emit identical assembly for src/syn_self.syn.
    let stage2_asm = fs::read_to_string(&stage2_asm_path).unwrap();
    let stage3_asm = fs::read_to_string(&stage3_asm_path).unwrap();
    assert_eq!(
        stage2_asm.len(),
        stage3_asm.len(),
        "Stage-2 and Stage-3 assembly lengths must match"
    );
    assert_eq!(
        stage2_asm, stage3_asm,
        "Stage-2 and Stage-3 must converge byte-for-byte on src/syn_self.syn"
    );

    // Stage-3 compiled compiler must produce working native executables.
    let cf_stage3_bin = temp_dir.join("cf_via_stage3");
    let cf_out = Command::new(&stage3_bin)
        .arg("examples/control_flow_test.syn")
        .arg("-o")
        .arg(&cf_stage3_bin)
        .current_dir(&root)
        .output()
        .expect("Failed to invoke Stage-3 compiler");
    assert!(
        cf_out.status.success(),
        "Stage-3 failed on examples/control_flow_test.syn:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&cf_out.stdout),
        String::from_utf8_lossy(&cf_out.stderr)
    );
    let cf_run = Command::new(&cf_stage3_bin).output().unwrap();
    assert_eq!(
        cf_run.status.code(),
        Some(5),
        "Stage-3 compiled control_flow_test.syn must exit with 5"
    );

    #[cfg(target_os = "macos")]
    {
        let stage2_arm64_s = temp_dir.join("stage2_full_arm64.s");
        let arm64_gen = Command::new(&stage2_bin)
            .arg("src/syn_self.syn")
            .arg("-S")
            .arg("--arch")
            .arg("aarch64")
            .arg("-o")
            .arg(&stage2_arm64_s)
            .current_dir(&root)
            .output()
            .expect("Failed to invoke Stage-2 --arch aarch64 -S");
        assert!(
            arm64_gen.status.success(),
            "Stage-2 --arch aarch64 -S failed on src/syn_self.syn:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&arm64_gen.stdout),
            String::from_utf8_lossy(&arm64_gen.stderr)
        );
        let stage2_arm64_o = temp_dir.join("stage2_full_arm64.o");
        let clang_arm64 = Command::new("clang")
            .arg("-arch")
            .arg("arm64")
            .arg("-c")
            .arg(&stage2_arm64_s)
            .arg("-o")
            .arg(&stage2_arm64_o)
            .output()
            .unwrap();
        assert!(
            clang_arm64.status.success(),
            "clang -arch arm64 -c failed to assemble full Stage-2 syn_self ARM64 output:\n{}",
            String::from_utf8_lossy(&clang_arm64.stderr)
        );
        assert!(stage2_arm64_o.exists());
    }

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_self_hosting_for_map_and_try_catch_parity() {
    let temp_dir = unique_temp_dir("syntra_self_host_sprint4");
    let root = repo_root();
    let syn_self_bin = build_syn_self(&temp_dir);

    let test_src = temp_dir.join("sprint4_parity.syn");
    fs::write(
        &test_src,
        r#"
func riskyOp(bool shouldFail): int {
    if (shouldFail) {
        throw new Error("boom_from_riskyOp");
    }
    return 11;
}

func main(): int {
    int sum = 0;
    for (int i = 1; i <= 5; i = i + 1) {
        sum = sum + i;
    }
    if (sum != 15) {
        return 1;
    }

    Map<string, int> counts = new Map<string, int>();
    counts.set("alpha", 10);
    counts.set("beta", 20);
    counts.set("gamma", 30);
    if (counts.len() != 3 || counts.has("beta") == false) {
        return 2;
    }
    if (counts.get("alpha") + counts.get("gamma") != 40) {
        return 3;
    }
    counts.delete("beta");
    if (counts.len() != 2 || counts.has("beta")) {
        return 4;
    }
    string[] keys = counts.keys();
    if (keys.length() != 2) {
        return 5;
    }

    Map<string, string> labels = new Map<string, string>();
    labels.set("greeting", "hello_syntra");
    if (labels.get("greeting") != "hello_syntra") {
        return 6;
    }

    string caught = "";
    int okRes = 0;
    try {
        okRes = riskyOp(false);
        riskyOp(true);
        okRes = 999;
    } catch (err) {
        caught = err.message;
    }
    if (okRes != 11 || caught != "boom_from_riskyOp") {
        return 7;
    }

    return 0;
}
"#,
    )
    .expect("write sprint4 parity test source");

    // 1. Interpreter parity via syn test
    let interp_out = Command::new(syn_bin())
        .arg("test")
        .arg(&test_src)
        .current_dir(&root)
        .output()
        .expect("run syn test interpreter");
    assert!(
        interp_out.status.success(),
        "interpreter parity failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&interp_out.stdout),
        String::from_utf8_lossy(&interp_out.stderr)
    );

    // 2. Cranelift parity via syn test --native
    let cranelift_out = Command::new(syn_bin())
        .arg("test")
        .arg("--native")
        .arg(&test_src)
        .current_dir(&root)
        .output()
        .expect("run syn test --native");
    assert!(
        cranelift_out.status.success(),
        "Cranelift native parity failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&cranelift_out.stdout),
        String::from_utf8_lossy(&cranelift_out.stderr)
    );

    // 3. Self-hosted native parity via syn_self_bin
    let self_bin = temp_dir.join("sprint4_parity_self");
    let self_compile = Command::new(&syn_self_bin)
        .arg(&test_src)
        .arg("-o")
        .arg(&self_bin)
        .current_dir(&root)
        .output()
        .expect("compile sprint4 parity via syn_self");
    assert!(
        self_compile.status.success(),
        "syn_self failed to compile sprint4_parity.syn:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&self_compile.stdout),
        String::from_utf8_lossy(&self_compile.stderr)
    );
    let self_run = Command::new(&self_bin)
        .output()
        .expect("execute sprint4_parity_self");
    assert_eq!(
        self_run.status.code(),
        Some(0),
        "sprint4_parity_self exited with {:?}",
        self_run.status.code()
    );

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_self_hosting_float_arithmetic_and_comparisons_parity() {
    let root = repo_root();
    let temp_dir = unique_temp_dir("sprint6_float_parity");
    let syn_self_bin = build_syn_self(&temp_dir);

    let float_src = r#"
func scaleAndShift(float x, float factor, float offset): float {
    float neg = -x;
    return (neg * factor) + offset;
}

func main(): int {
    float a = 3.5;
    float b = 1.25;
    float sum = a + b;
    float diff = a - b;
    float prod = a * b;
    float quot = a / 2.0;
    float added = 2.0 + 1.5;
    float helper = scaleAndShift(2.5, 4.0, 12.0);

    println(sum);
    println(diff);
    println(prod);
    println(quot);
    println("added=" + added);
    println("helper=" + helper);

    println(a > b);
    println(b < a);
    println(sum == 4.75);
    println(diff != 2.0);
    println(quot <= 1.75);
    println(helper >= 2.0);

    if (sum != 4.75 || diff != 2.25 || prod != 4.375 || quot != 1.75 || added != 3.5) {
        return 1;
    }
    if (helper != 2.0) {
        return 2;
    }
    return 0;
}
"#;
    let src_path = temp_dir.join("float_parity.syn");
    fs::write(&src_path, float_src).expect("write float_parity.syn");

    // 1. Interpreter via syn run
    let interp_out = Command::new(syn_bin())
        .arg("run")
        .arg(&src_path)
        .current_dir(&temp_dir)
        .output()
        .expect("run syn run interpreter");
    assert!(
        interp_out.status.success(),
        "interpreter float parity failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&interp_out.stdout),
        String::from_utf8_lossy(&interp_out.stderr)
    );
    let interp_stdout_raw = String::from_utf8_lossy(&interp_out.stdout).into_owned();
    let interp_stdout = interp_stdout_raw
        .strip_suffix("\n[Program exited with code: 0]\n")
        .unwrap_or(&interp_stdout_raw)
        .to_string();

    // 2. Cranelift native via syn build
    let cranelift_bin = temp_dir.join("float_parity_cranelift");
    let cranelift_build = Command::new(syn_bin())
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&cranelift_bin)
        .current_dir(&temp_dir)
        .output()
        .expect("syn build float_parity");
    assert!(
        cranelift_build.status.success(),
        "syn build float_parity failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&cranelift_build.stdout),
        String::from_utf8_lossy(&cranelift_build.stderr)
    );
    let cranelift_run = Command::new(&cranelift_bin)
        .output()
        .expect("execute float_parity_cranelift");
    assert_eq!(cranelift_run.status.code(), Some(0));
    let cranelift_stdout = String::from_utf8_lossy(&cranelift_run.stdout).into_owned();

    // 3. Self-hosted native via syn_self_bin
    let self_bin = temp_dir.join("float_parity_self");
    let self_build = Command::new(&syn_self_bin)
        .arg(&src_path)
        .arg("-o")
        .arg(&self_bin)
        .current_dir(&root)
        .output()
        .expect("syn_self build float_parity");
    assert!(
        self_build.status.success(),
        "syn_self failed on float_parity.syn:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&self_build.stdout),
        String::from_utf8_lossy(&self_build.stderr)
    );
    let self_run = Command::new(&self_bin)
        .output()
        .expect("execute float_parity_self");
    assert_eq!(
        self_run.status.code(),
        Some(0),
        "float_parity_self exited with {:?}",
        self_run.status.code()
    );
    let self_stdout = String::from_utf8_lossy(&self_run.stdout).into_owned();

    assert_eq!(self_stdout, interp_stdout);
    assert_eq!(self_stdout, cranelift_stdout);

    // 4. Verify AArch64 float codegen emits expected NEON instructions
    let arm64_asm = temp_dir.join("float_parity_arm64.s");
    let arm64_out = Command::new(&syn_self_bin)
        .arg(&src_path)
        .arg("-S")
        .arg("--arch")
        .arg("aarch64")
        .arg("-o")
        .arg(&arm64_asm)
        .current_dir(&root)
        .output()
        .expect("syn_self --arch aarch64 -S float_parity");
    assert!(
        arm64_out.status.success(),
        "syn_self --arch aarch64 -S failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&arm64_out.stdout),
        String::from_utf8_lossy(&arm64_out.stderr)
    );
    let arm64_text = fs::read_to_string(&arm64_asm).unwrap();
    assert!(arm64_text.contains("fadd d0, d0, d1"));
    assert!(arm64_text.contains("fmul d0, d0, d1"));
    assert!(arm64_text.contains("fcmp d0, d1"));

    let _ = fs::remove_dir_all(&temp_dir);
}

#[test]
fn test_self_hosting_llvm_release_mode_and_string_builder() {
    let temp_dir = unique_temp_dir("phase2_llvm_sb");
    let root = repo_root();
    let syn_self_bin = build_syn_self(&temp_dir);

    let src = format!(
        r#"
import "{}/stdlib/string_builder.syn";

func sumRange(int n): int {{
    int s = 0;
    int i = 1;
    while (i <= n) {{
        s = s + i;
        i = i + 1;
    }}
    return s;
}}

func main(): int {{
    StringBuilder sb = new StringBuilder();
    sb.append("sum=").appendInt(sumRange(100)).append(",ok=").appendBool(true);
    string built = sb.toString();
    if (built != "sum=5050,ok=true") {{
        return 1;
    }}
    if (sb.length() != 16) {{
        return 2;
    }}
    sb.clear();
    sb.appendSlice("hello-syntra-world", 6, 12);
    if (sb.toString() != "syntra") {{
        return 3;
    }}
    println(built);
    return 0;
}}
"#,
        root.display()
    );
    let src_path = temp_dir.join("sb_llvm_test.syn");
    fs::write(&src_path, src).unwrap();

    // 1. Run via syn build --release (Rust UB-free LLVM IR backend)
    let rust_llvm_bin = temp_dir.join("sb_rust_llvm");
    let rust_build = Command::new(syn_bin())
        .arg("build")
        .arg("--release")
        .arg(&src_path)
        .arg("-o")
        .arg(&rust_llvm_bin)
        .current_dir(&temp_dir)
        .output()
        .expect("invoke syn build --release");
    assert!(
        rust_build.status.success(),
        "syn build --release failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&rust_build.stdout),
        String::from_utf8_lossy(&rust_build.stderr)
    );
    let rust_run = Command::new(&rust_llvm_bin)
        .output()
        .expect("run sb_rust_llvm");
    assert_eq!(rust_run.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&rust_run.stdout).trim(),
        "sum=5050,ok=true"
    );

    // 2. Run via syn_self --release (Self-hosted UB-free LLVM IR backend)
    let self_llvm_bin = temp_dir.join("sb_self_llvm");
    let self_build = Command::new(&syn_self_bin)
        .arg(&src_path)
        .arg("--release")
        .arg("--emit-ir")
        .arg("--rt")
        .arg("crates/runtime/native/syntra_rt.c")
        .arg("-o")
        .arg(&self_llvm_bin)
        .current_dir(&root)
        .output()
        .expect("invoke syn_self --release");
    assert!(
        self_build.status.success(),
        "syn_self --release failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&self_build.stdout),
        String::from_utf8_lossy(&self_build.stderr)
    );
    let self_ll_path = temp_dir.join("sb_self_llvm.ll");
    let self_ll_text = fs::read_to_string(&self_ll_path).expect("read emitted self-hosted LLVM IR");
    assert!(
        !self_ll_text.contains(" nsw ")
            && !self_ll_text.contains(" nuw ")
            && !self_ll_text.contains(" inbounds "),
        "Self-hosted LLVM IR must remain UB-free (no nsw/nuw/inbounds)"
    );
    let self_run = Command::new(&self_llvm_bin)
        .output()
        .expect("run sb_self_llvm");
    assert_eq!(self_run.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&self_run.stdout).trim(),
        "sum=5050,ok=true"
    );

    let _ = fs::remove_dir_all(&temp_dir);
}
