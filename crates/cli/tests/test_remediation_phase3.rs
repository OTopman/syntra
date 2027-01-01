use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use syntra_analysis::{CallGraph, EffectAnalyzer, EscapeAnalyzer, EscapeState};
use syntra_frontend::{check, check_with_domains, ModuleLoader, PackageManifest, Type};
use syntra_opt::{DeadCodeEliminationPass, EscapePromotionPass, PgoOptimizationPass};
use syntra_sir::ir::{
    BasicBlock, BlockId, FfiCType, Instruction, MemoryDomain, Op, SirExternFunc, SirFunction,
    SirModule, SirParam, Terminator, ValueId,
};
use syntra_sir::SirVerifier;
use syntra_syntax::ast::BinaryOp;

static TEST_NONCE: AtomicU64 = AtomicU64::new(0);

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let seq = TEST_NONCE.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("{prefix}_{}_{}_{}", std::process::id(), ts, seq));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

/// Executes a Syntra program across all 3 execution engines:
/// 1. Rust Interpreter (`syn run`)
/// 2. Cranelift Native (`syn build`)
/// 3. LLVM Release Native (`syn build --release`)
///
/// Asserts exact stdout + exit code parity across all 3.
fn run_3way_parity(tmp: &Path, stem: &str, source: &str) -> (String, i32) {
    let syn = syn_bin();
    let src_path = tmp.join(format!("{stem}.syn"));
    let cranelift_bin = tmp.join(format!("{stem}_cl{}", std::env::consts::EXE_SUFFIX));
    let llvm_bin = tmp.join(format!("{stem}_llvm{}", std::env::consts::EXE_SUFFIX));
    fs::write(&src_path, source).expect("write source");

    let interp = Command::new(&syn)
        .arg("run")
        .arg(&src_path)
        .current_dir(tmp)
        .output()
        .expect("run interpreter");
    assert!(
        interp.status.success(),
        "syn run failed for {stem}:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let build_cl = Command::new(&syn)
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&cranelift_bin)
        .current_dir(tmp)
        .output()
        .expect("build cranelift");
    assert!(
        build_cl.status.success(),
        "Cranelift build failed for {stem}:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build_cl.stdout),
        String::from_utf8_lossy(&build_cl.stderr)
    );
    let cl_out = Command::new(&cranelift_bin)
        .current_dir(tmp)
        .output()
        .expect("run cranelift binary");

    let build_llvm = Command::new(&syn)
        .arg("build")
        .arg("--release")
        .arg(&src_path)
        .arg("-o")
        .arg(&llvm_bin)
        .current_dir(tmp)
        .output()
        .expect("build llvm");
    assert!(
        build_llvm.status.success(),
        "LLVM --release build failed for {stem}:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build_llvm.stdout),
        String::from_utf8_lossy(&build_llvm.stderr)
    );
    let llvm_out = Command::new(&llvm_bin)
        .current_dir(tmp)
        .output()
        .expect("run llvm binary");

    let cl_code = cl_out.status.code().expect("cranelift exit code");
    let llvm_code = llvm_out.status.code().expect("llvm exit code");
    let cl_stdout = String::from_utf8_lossy(&cl_out.stdout).into_owned();
    let llvm_stdout = String::from_utf8_lossy(&llvm_out.stdout).into_owned();
    assert_eq!(
        cl_code, llvm_code,
        "exit code diverged between Cranelift ({cl_code}) and LLVM ({llvm_code}) for {stem}"
    );
    assert_eq!(
        cl_stdout, llvm_stdout,
        "stdout diverged between Cranelift and LLVM for {stem}:\nCL:\n{cl_stdout}\nLLVM:\n{llvm_stdout}"
    );

    let interp_stdout = String::from_utf8_lossy(&interp.stdout).into_owned();
    let footer = format!("[Program exited with code: {cl_code}]\n");
    assert!(
        interp_stdout.ends_with(&footer),
        "return code diverged between Interpreter and Native for {stem}:\nexpected footer: {footer:?}\ninterp stdout:\n{interp_stdout}\nnative stdout:\n{cl_stdout}"
    );
    let stripped_interp = interp_stdout
        .strip_suffix(&format!("\n{footer}"))
        .map(|s| {
            if cl_stdout.ends_with('\n') && !s.is_empty() && !s.ends_with('\n') {
                format!("{s}\n")
            } else {
                s.to_string()
            }
        })
        .or_else(|| interp_stdout.strip_suffix(&footer).map(str::to_string))
        .unwrap_or(interp_stdout.clone());
    assert_eq!(
        stripped_interp, cl_stdout,
        "stdout diverged between Interpreter and Native for {stem}:\nINTERP:\n{stripped_interp}\nNATIVE:\n{cl_stdout}"
    );

    (cl_stdout, cl_code)
}

fn assert_frontend_rejected(label: &str, code: &str) {
    let program = syntra_syntax::parse(code)
        .unwrap_or_else(|errs| panic!("{label}: expected parse to succeed, got {errs:?}"));
    assert!(
        check(&program).is_err(),
        "{label}: expected frontend type-checker to reject unsound program:\n{code}"
    );
}

fn assert_frontend_accepted(label: &str, code: &str) {
    let program = syntra_syntax::parse(code)
        .unwrap_or_else(|errs| panic!("{label}: expected parse to succeed, got {errs:?}"));
    if let Err(errs) = check(&program) {
        panic!("{label}: expected frontend type-checker to accept valid program, got: {errs:?}");
    }
}

fn assert_strict_domain_rejected(label: &str, code: &str, expected_code: &str) {
    let program = syntra_syntax::parse(code)
        .unwrap_or_else(|errs| panic!("{label}: expected parse to succeed, got {errs:?}"));
    let errs = check_with_domains(&program, true).expect_err(&format!(
        "{label}: expected strict domains to reject program"
    ));
    assert!(
        errs.iter().any(|d| d.code == expected_code),
        "{label}: expected diagnostic '{expected_code}', got: {errs:?}"
    );
}

#[test]
fn test_r3a_frontend_type_soundness_rejections_and_valid_cases() {
    // 1. `any` cannot silently narrow to concrete types
    assert_frontend_rejected(
        "any -> string",
        r#"
func main(): int {
    any x = 42;
    string s = x;
    return 0;
}
"#,
    );
    assert_frontend_rejected(
        "any -> MyClass",
        r#"
class Box { public int v; new(int v) { this.v = v; } }
func main(): int {
    any x = "not_a_box";
    Box b = x;
    return b.v;
}
"#,
    );
    assert_frontend_rejected(
        "Json.parse -> Map<string, string>",
        r#"
func main(): int {
    Map<string, string> m = Json.parse("{\"k\":123}");
    return 0;
}
"#,
    );

    // 2. Mutable arrays must be invariant (Dog[] -> Animal[] rejected)
    assert_frontend_rejected(
        "Dog[] -> Animal[] covariance",
        r#"
class Animal { public int legs; new(int l) { this.legs = l; } }
class Dog extends Animal { public string breed; new(string b) { super(4); this.breed = b; } }
class Cat extends Animal { new() { super(4); } }
func main(): int {
    Dog[] dogs = [new Dog("husky")];
    Animal[] animals = dogs;
    animals[0] = new Cat();
    return 0;
}
"#,
    );

    // 3. Raw Map & raw Channel forgery blocked in both directions
    assert_frontend_rejected(
        "Map<string, string> -> raw Map",
        r#"
func main(): int {
    Map<string, string> typed = new Map<string, string>();
    Map raw = typed;
    return 0;
}
"#,
    );
    assert_frontend_rejected(
        "raw Map -> Map<string, string>",
        r#"
func main(): int {
    Map raw = new Map();
    Map<string, string> typed = raw;
    return 0;
}
"#,
    );
    assert_frontend_rejected(
        "Channel<string> -> raw Channel",
        r#"
func main(): int {
    Channel<string> ch = new Channel<string>(4);
    Channel raw = ch;
    return 0;
}
"#,
    );
    assert_frontend_rejected(
        "raw Channel -> Channel<string>",
        r#"
func main(): int {
    Channel raw = new Channel(4);
    Channel<string> typed = raw;
    return 0;
}
"#,
    );

    // 4. System.free rejects primitive scalars / any
    assert_frontend_rejected(
        "System.free(42)",
        r#"
func main(): int {
    System.free(42);
    return 0;
}
"#,
    );
    assert_frontend_rejected(
        "System.free(true)",
        r#"
func main(): int {
    System.free(true);
    return 0;
}
"#,
    );
    assert_frontend_rejected(
        "System.free(3.14)",
        r#"
func main(): int {
    System.free(3.14);
    return 0;
}
"#,
    );

    // 5. Subclass field shadowing & incompatible method overrides rejected
    assert_frontend_rejected(
        "field shadowing",
        r#"
class Base { public int x; new() { this.x = 1; } }
class Derived extends Base { public string x; new() { super(); this.x = "hi"; } }
func main(): int { return 0; }
"#,
    );
    assert_frontend_rejected(
        "incompatible override param type",
        r#"
class Base {
    public func handle(int x): int { return x; }
}
class Derived extends Base {
    public func handle(string x): int { return 0; }
}
func main(): int { return 0; }
"#,
    );
    assert_frontend_rejected(
        "narrowing override visibility",
        r#"
class Base {
    public func run(): int { return 1; }
}
class Derived extends Base {
    private func run(): int { return 2; }
}
func main(): int { return 0; }
"#,
    );
    assert_frontend_rejected(
        "static overriding instance method",
        r#"
class Base {
    public func ping(): int { return 1; }
}
class Derived extends Base {
    public static func ping(): int { return 2; }
}
func main(): int { return 0; }
"#,
    );
    assert_frontend_rejected(
        "async overriding sync method",
        r#"
class Base {
    public func fetch(): int { return 1; }
}
class Derived extends Base {
    public async func fetch(): int { return 2; }
}
func main(): int { return 0; }
"#,
    );

    // 6. Valid sound programs still pass cleanly
    assert_frontend_accepted(
        "sound widening to any, Task<T> -> Task, and valid override",
        r#"
class Base {
    private func secret(): int { return 1; }
    public func work(int x): int { return x; }
}
class Derived extends Base {
    public func work(int x): int { return x + 1; }
}
async func produce(): int {
    return 7;
}
func main(): int {
    any a = "hello";
    any b = 123;
    Task t = produce();
    any res = await t;
    Derived d = new Derived();
    return d.work(41);
}
"#,
    );
}

#[test]
fn test_r3a_domain_memory_safety_bypasses_closed() {
    // 1. Throw arena allocation escape (rejected both by checker as non-throwable AND by domain verifier MEM-023)
    let throw_src = r#"
class Node { public int id; new(int id) { this.id = id; } }
func bad(): void {
    Arena a = Arena.create(4096);
    Node n = a.alloc(new Node(1));
    throw n;
}
"#;
    let throw_prog = syntra_syntax::parse(throw_src).expect("parse throw_src");
    assert!(
        check(&throw_prog).is_err(),
        "type checker must reject non-primitive throw"
    );
    let direct_throw_errs = syntra_frontend::verify_strict_memory_domains(&throw_prog)
        .expect_err("domain verifier must independently flag arena ref in Stmt::Throw");
    assert!(
        direct_throw_errs.iter().any(|d| d.code == "MEM-023"),
        "expected MEM-023 from verify_strict_memory_domains, got: {direct_throw_errs:?}"
    );

    // 2. Try/catch invalidation merge: invalidation inside try must stay invalid in catch
    assert_strict_domain_rejected(
        "try/catch invalidation merge",
        r#"
class Node { public int id; new(int id) { this.id = id; } }
func bad(): int {
    Arena a = Arena.create(4096);
    Node n = a.alloc(new Node(1));
    try {
        a.reset();
        throw new Error("boom");
    } catch (e) {
        return n.id;
    }
    return 0;
}
"#,
        "MEM-014",
    );

    // 3. Same-scope container tainting (arr.push / arr[0] = / m.set) escaping on return
    assert_strict_domain_rejected(
        "same-scope array push escape",
        r#"
class Node { public int id; new(int id) { this.id = id; } }
func bad(): Node[] {
    Arena a = Arena.create(4096);
    Node[] arr = [];
    Node n = a.alloc(new Node(5));
    arr.push(n);
    return arr;
}
"#,
        "MEM-023",
    );
    assert_strict_domain_rejected(
        "same-scope array index assign escape",
        r#"
class Node { public int id; new(int id) { this.id = id; } }
func bad(): Node[] {
    Arena a = Arena.create(4096);
    Node[] arr = [new Node(0)];
    Node n = a.alloc(new Node(5));
    arr[0] = n;
    return arr;
}
"#,
        "MEM-023",
    );
    assert_strict_domain_rejected(
        "same-scope map set escape",
        r#"
class Node { public int id; new(int id) { this.id = id; } }
func bad(): Map<string, Node> {
    Arena a = Arena.create(4096);
    Map<string, Node> m = new Map<string, Node>();
    Node n = a.alloc(new Node(5));
    m.set("k", n);
    return m;
}
"#,
        "MEM-023",
    );

    // 4. Closure capturing arena ref escaping via return (MEM-023)
    assert_strict_domain_rejected(
        "closure capturing arena ref escapes",
        r#"
class Node { public int id; new(int id) { this.id = id; } }
func bad(): () => int {
    Arena a = Arena.create(4096);
    Node n = a.alloc(new Node(9));
    () => int cb = () => n.id;
    return cb;
}
"#,
        "MEM-023",
    );

    // 5. Non-primitive field taint propagation escaping via return
    assert_strict_domain_rejected(
        "field taint propagation",
        r#"
class Inner { public int v; new(int v) { this.v = v; } }
class Outer { public Inner inner; new(Inner i) { this.inner = i; } }
func bad(): Inner {
    Arena a = Arena.create(4096);
    Outer o = a.alloc(new Outer(new Inner(3)));
    Inner leaked = o.inner;
    return leaked;
}
"#,
        "MEM-023",
    );

    // 6. Async function receiving non-Send Arena / TcpStream parameter (MEM-002)
    assert_strict_domain_rejected(
        "async non-Send param",
        r#"
async func bad(Arena a): int {
    return a.allocatedBytes();
}
"#,
        "MEM-002",
    );

    // 7. System.free on arena allocation (MEM-024) and post-free use (MEM-014)
    assert_strict_domain_rejected(
        "System.free on arena alloc",
        r#"
class Node { public int id; new(int id) { this.id = id; } }
func bad(): void {
    Arena a = Arena.create(4096);
    Node n = a.alloc(new Node(1));
    System.free(n);
}
"#,
        "MEM-024",
    );
    assert_strict_domain_rejected(
        "use after System.free",
        r#"
class Node { public int id; new(int id) { this.id = id; } }
func bad(): int {
    Node n = new Node(1);
    System.free(n);
    return n.id;
}
"#,
        "MEM-014",
    );
}

#[test]
fn test_r3a_module_loader_blocks_absolute_and_traversal_dep_paths() {
    let tmp = unique_temp_dir("syntra_r3a_loader");
    let proj = tmp.join("proj");
    let outside = tmp.join("outside_secret");
    fs::create_dir_all(&proj).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(
        outside.join("lib.syn"),
        "export func secret(): int { return 99; }\n",
    )
    .unwrap();
    fs::write(
        proj.join("main.syn"),
        "import \"evil\";\nfunc main(): int { return 0; }\n",
    )
    .unwrap();

    // Absolute dependency path must be rejected by manifest parser AND ModuleLoader
    let abs_toml = format!(
        "[package]\nname = \"proj\"\nversion = \"0.1.0\"\n\n[dependencies]\nevil = {{ path = \"{}\" }}\n",
        outside.to_string_lossy().replace('\\', "/")
    );
    let abs_parse_errs = PackageManifest::parse_checked(&abs_toml)
        .expect_err("manifest parser must reject absolute dependency path");
    assert!(
        abs_parse_errs.iter().any(|m| m.contains("relative")),
        "unexpected parse_checked errors for absolute dep path: {abs_parse_errs:?}"
    );

    let mut escaped_manifest = PackageManifest {
        name: "proj".to_string(),
        version: "0.1.0".to_string(),
        ..Default::default()
    };
    escaped_manifest
        .dependencies
        .push(syntra_frontend::loader::PackageDependency {
            name: "evil".to_string(),
            path: Some(outside.to_string_lossy().into_owned()),
            ..Default::default()
        });
    let mut loader_abs = ModuleLoader::new().with_package_manifest(proj.clone(), escaped_manifest);
    let abs_err = loader_abs
        .load_program(&proj.join("main.syn"))
        .expect_err("ModuleLoader must reject absolute dependency path");
    assert!(
        !abs_err.is_empty(),
        "expected error diagnostic from ModuleLoader for absolute dep path"
    );

    // Parent traversal `../outside_secret` must be rejected by manifest parser AND ModuleLoader
    let trav_toml = "[package]\nname = \"proj\"\nversion = \"0.1.0\"\n\n[dependencies]\nevil = { path = \"../outside_secret\" }\n";
    let trav_parse_errs = PackageManifest::parse_checked(trav_toml)
        .expect_err("manifest parser must reject parent traversal dependency path");
    assert!(
        !trav_parse_errs.is_empty(),
        "expected error diagnostic for traversal dep path"
    );

    let mut trav_manifest = PackageManifest {
        name: "proj".to_string(),
        version: "0.1.0".to_string(),
        ..Default::default()
    };
    trav_manifest
        .dependencies
        .push(syntra_frontend::loader::PackageDependency {
            name: "evil".to_string(),
            path: Some("../outside_secret".to_string()),
            ..Default::default()
        });
    let mut loader_trav = ModuleLoader::new().with_package_manifest(proj.clone(), trav_manifest);
    let trav_err = loader_trav
        .load_program(&proj.join("main.syn"))
        .expect_err("ModuleLoader must reject parent traversal dependency path");
    assert!(
        !trav_err.is_empty(),
        "expected error diagnostic for traversal dep path"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_r3b_parser_dos_depth_and_dimension_limits() {
    // 1. Deeply nested function types (> 64 levels)
    let mut deep_fn_ty = String::from("func f(");
    for _ in 0..80 {
        deep_fn_ty.push('(');
    }
    deep_fn_ty.push_str("int");
    for _ in 0..80 {
        deep_fn_ty.push_str(") => int");
    }
    deep_fn_ty.push_str(" x): int { return 0; }");
    let errs1 =
        syntra_syntax::parse(&deep_fn_ty).expect_err("deep nested fn type must fail cleanly");
    assert!(
        errs1.iter().any(|d| d.code == "LANG-010"),
        "expected LANG-010 for deep fn type, got: {errs1:?}"
    );

    // 2. Excessive array dimensions (> 32 dims)
    let mut many_dims = String::from("func f(int");
    for _ in 0..64 {
        many_dims.push_str("[]");
    }
    many_dims.push_str(" a): int { return 0; }");
    let errs2 = syntra_syntax::parse(&many_dims).expect_err("64-dim array type must fail cleanly");
    assert!(
        errs2.iter().any(|d| d.code == "LANG-010"),
        "expected LANG-010 for excessive array dims, got: {errs2:?}"
    );

    // 3. Long chained expression (> 256 chained operators)
    let mut long_expr = String::from("func main(): int { return 1");
    for _ in 0..320 {
        long_expr.push_str(" + 1");
    }
    long_expr.push_str("; }");
    let errs3 = syntra_syntax::parse(&long_expr).expect_err("320-op chain must fail cleanly");
    assert!(
        errs3.iter().any(|d| d.code == "LANG-010"),
        "expected LANG-010 for long expression chain, got: {errs3:?}"
    );
}

#[test]
fn test_r3b_sir_lowering_loop_return_shadowing_and_polymorphic_throw_3way_parity() {
    let tmp = unique_temp_dir("syntra_r3b_sir_3way");

    let src = r#"
interface Worker {
    func run(int x): int;
}
class SafeWorker implements Worker {
    public func run(int x): int {
        return x * 2;
    }
}
class ThrowingWorker implements Worker {
    public func run(int x): int {
        if (x < 0) {
            throw new Error("worker_neg");
        }
        return x + 1;
    }
}

class BaseHandler {
    public func process(int n): int {
        return n;
    }
}
class FailingHandler extends BaseHandler {
    public func process(int n): int {
        if (n == 0) {
            throw new Error("handler_zero");
        }
        return n + 10;
    }
}

func first_in_c_for(): int {
    for (int i = 0; i < 10; i = i + 1) {
        return i + 7;
    }
    return -1;
}

func first_in_for_in(): int {
    int[] nums = [11, 22, 33];
    for (x in nums) {
        return x;
    }
    return -1;
}

func test_catch_shadows_boxed_var(): int {
    string e = "outer_captured";
    () => string read_outer = () => e;
    string caught_val = "";
    try {
        throw new Error("inner_thrown");
    } catch (e) {
        caught_val = e.message;
    }
    if (read_outer() == "outer_captured" && caught_val == "inner_thrown") {
        return 1;
    }
    return 0;
}

func main(): int {
    int a = first_in_c_for();
    int b = first_in_for_in();
    int c = test_catch_shadows_boxed_var();

    // Polymorphic interface dispatch catching subclass throw
    Worker w = new ThrowingWorker();
    int iface_caught = 0;
    try {
        int r = w.run(-5);
    } catch (err) {
        if (err.message == "worker_neg") {
            iface_caught = 1;
        }
    }

    // Polymorphic base class dispatch catching override throw
    BaseHandler h = new FailingHandler();
    int base_caught = 0;
    try {
        int r2 = h.process(0);
    } catch (err2) {
        if (err2.message == "handler_zero") {
            base_caught = 1;
        }
    }

    println(a);
    println(b);
    println(c);
    println(iface_caught);
    println(base_caught);
    if (a == 7 && b == 11 && c == 1 && iface_caught == 1 && base_caught == 1) {
        return 42;
    }
    return 1;
}
"#;
    let (stdout, code) = run_3way_parity(&tmp, "sir_parity", src);
    assert_eq!(code, 42);
    assert_eq!(stdout, "7\n11\n1\n1\n1\n");

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_r3b_sir_verifier_rejects_bad_calls_casts_and_post_guard_uses() {
    // 1. Standalone invalid class cast rejected without class_parents relation
    let bad_cast_fn = SirFunction {
        name: "bad_cast".to_string(),
        params: vec![SirParam {
            id: ValueId(0),
            name: "p".to_string(),
            ty: Type::Class("Cat".to_string()),
        }],
        return_type: Type::Class("Dog".to_string()),
        entry_block: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: Vec::new(),
            terminator: Terminator::Return(Some(ValueId(0)), Default::default()),
        }],
    };
    assert!(
        SirVerifier::new(&bad_cast_fn).verify().is_err(),
        "SirVerifier must fail closed on unrelated Class(Cat) -> Class(Dog)"
    );

    // 2. Op::Call with mismatched return type against internal function
    let helper_fn = SirFunction {
        name: "ret_str".to_string(),
        params: Vec::new(),
        return_type: Type::String,
        entry_block: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![Instruction {
                result: ValueId(0),
                ty: Type::String,
                op: Op::ConstString("ok".to_string()),
                span: Default::default(),
            }],
            terminator: Terminator::Return(Some(ValueId(0)), Default::default()),
        }],
    };
    let bad_caller = SirFunction {
        name: "bad_caller".to_string(),
        params: Vec::new(),
        return_type: Type::Int,
        entry_block: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![Instruction {
                result: ValueId(0),
                ty: Type::Int, // wrong! ret_str returns Type::String
                op: Op::Call {
                    func_name: "ret_str".to_string(),
                    args: Vec::new(),
                },
                span: Default::default(),
            }],
            terminator: Terminator::Return(Some(ValueId(0)), Default::default()),
        }],
    };
    let bad_call_mod = SirModule {
        name: "bad_call_mod".to_string(),
        functions: vec![helper_fn, bad_caller],
        ..Default::default()
    };
    assert!(
        SirVerifier::new(&bad_call_mod.functions[1])
            .with_module(&bad_call_mod)
            .verify()
            .is_err(),
        "SirVerifier must reject mismatched internal Op::Call return type"
    );

    // 3. Op::Call with mismatched extern_funcs arg type
    let bad_ext_caller = SirFunction {
        name: "bad_ext_caller".to_string(),
        params: Vec::new(),
        return_type: Type::Int,
        entry_block: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![
                Instruction {
                    result: ValueId(0),
                    ty: Type::String,
                    op: Op::ConstString("not_int".to_string()),
                    span: Default::default(),
                },
                Instruction {
                    result: ValueId(1),
                    ty: Type::Int,
                    op: Op::Call {
                        func_name: "c_add1".to_string(),
                        args: vec![ValueId(0)],
                    },
                    span: Default::default(),
                },
            ],
            terminator: Terminator::Return(Some(ValueId(1)), Default::default()),
        }],
    };
    let bad_ext_mod = SirModule {
        name: "bad_ext_mod".to_string(),
        functions: vec![bad_ext_caller],
        extern_funcs: vec![SirExternFunc {
            name: "c_add1".to_string(),
            abi: "C".to_string(),
            symbol: "c_add1".to_string(),
            library: None,
            params: vec![Type::Int],
            param_c_types: vec![FfiCType::I64],
            return_type: Type::Int,
            return_c_type: FfiCType::I64,
        }],
        ..Default::default()
    };
    assert!(
        SirVerifier::new(&bad_ext_mod.functions[0])
            .with_module(&bad_ext_mod)
            .verify()
            .is_err(),
        "SirVerifier must reject mismatched extern_funcs arg type"
    );

    // 4. Value defined AFTER Op::Guard used in deopt_target must be rejected
    let bad_guard_fn = SirFunction {
        name: "bad_guard".to_string(),
        params: vec![SirParam {
            id: ValueId(0),
            name: "cond".to_string(),
            ty: Type::Bool,
        }],
        return_type: Type::Int,
        entry_block: BlockId(0),
        blocks: vec![
            BasicBlock {
                id: BlockId(0),
                params: Vec::new(),
                instructions: vec![
                    Instruction {
                        result: ValueId(1),
                        ty: Type::Void,
                        op: Op::Guard {
                            cond: ValueId(0),
                            deopt_target: BlockId(1),
                            deopt_args: Vec::new(),
                            reason: "guard".to_string(),
                        },
                        span: Default::default(),
                    },
                    Instruction {
                        result: ValueId(2),
                        ty: Type::Int,
                        op: Op::ConstInt(77),
                        span: Default::default(),
                    },
                ],
                terminator: Terminator::Return(Some(ValueId(2)), Default::default()),
            },
            BasicBlock {
                id: BlockId(1),
                params: Vec::new(),
                instructions: Vec::new(),
                // ValueId(2) is defined AFTER Op::Guard and is NOT available on deopt_target!
                terminator: Terminator::Return(Some(ValueId(2)), Default::default()),
            },
        ],
    };
    assert!(
        SirVerifier::new(&bad_guard_fn).verify().is_err(),
        "SirVerifier must reject post-Guard value used along deopt_target"
    );
}

#[test]
fn test_r3c_optimizer_escape_effects_dce_pgo_and_promoter_soundness() {
    // 1. EscapeAnalyzer must mark local Alloc as escaping when stored into an alias slot
    //    shared with an escaping parameter and written via SetField.
    let escape_fn = SirFunction {
        name: "reused_slot_escape".to_string(),
        params: vec![SirParam {
            id: ValueId(0),
            name: "ext_obj".to_string(),
            ty: Type::Class("Box".to_string()),
        }],
        return_type: Type::Void,
        entry_block: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![
                Instruction {
                    result: ValueId(1),
                    ty: Type::Class("Box".to_string()),
                    op: Op::Alloc {
                        domain: MemoryDomain::TracingManaged,
                        ty: Type::Class("Box".to_string()),
                    },
                    span: Default::default(),
                },
                Instruction {
                    result: ValueId(2),
                    ty: Type::Class("Box".to_string()),
                    op: Op::Alloc {
                        domain: MemoryDomain::Stack,
                        ty: Type::Class("Box".to_string()),
                    },
                    span: Default::default(),
                },
                Instruction {
                    result: ValueId(3),
                    ty: Type::Void,
                    op: Op::Store {
                        ptr: ValueId(2),
                        val: ValueId(0), // escaping param
                    },
                    span: Default::default(),
                },
                Instruction {
                    result: ValueId(4),
                    ty: Type::Void,
                    op: Op::Store {
                        ptr: ValueId(2),
                        val: ValueId(1), // local alloc shares slot with escaping param
                    },
                    span: Default::default(),
                },
                Instruction {
                    result: ValueId(5),
                    ty: Type::Class("Box".to_string()),
                    op: Op::Load { ptr: ValueId(2) },
                    span: Default::default(),
                },
                Instruction {
                    result: ValueId(6),
                    ty: Type::Void,
                    op: Op::SetField {
                        object: ValueId(5),
                        field_name: "next".to_string(),
                        offset: 0,
                        val: ValueId(1),
                    },
                    span: Default::default(),
                },
            ],
            terminator: Terminator::Return(None, Default::default()),
        }],
    };
    let mut class_sizes = HashMap::new();
    class_sizes.insert("Box".to_string(), 16);
    let esc_mod = SirModule {
        name: "esc_mod".to_string(),
        functions: vec![escape_fn],
        class_sizes,
        ..Default::default()
    };
    let facts = EscapeAnalyzer::analyze_function(&esc_mod.functions[0], &esc_mod);
    let local_fact = facts
        .iter()
        .find(|f| f.value_id == ValueId(1))
        .expect("fact for ValueId(1)");
    assert_ne!(
        local_fact.escape_state,
        EscapeState::NoEscape,
        "local alloc stored into slot-aliased escaping object must NOT be NoEscape"
    );

    // 2. EffectAnalyzer + DCE must preserve throwing intrinsics (`syntra_str_index`)
    //    AND potentially diverging infinite-loop functions!
    let spin_fn = SirFunction {
        name: "spin_forever".to_string(),
        params: Vec::new(),
        return_type: Type::Int,
        entry_block: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: Vec::new(),
            terminator: Terminator::Branch(BlockId(0), Vec::new(), Default::default()),
        }],
    };
    let caller_fn = SirFunction {
        name: "caller".to_string(),
        params: Vec::new(),
        return_type: Type::Int,
        entry_block: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![
                Instruction {
                    result: ValueId(0),
                    ty: Type::String,
                    op: Op::ConstString("hi".to_string()),
                    span: Default::default(),
                },
                Instruction {
                    result: ValueId(1),
                    ty: Type::Int,
                    op: Op::ConstInt(99),
                    span: Default::default(),
                },
                // Unused result, but syntra_str_index can throw on OOB!
                Instruction {
                    result: ValueId(2),
                    ty: Type::String,
                    op: Op::Call {
                        func_name: "syntra_str_index".to_string(),
                        args: vec![ValueId(0), ValueId(1)],
                    },
                    span: Default::default(),
                },
                // Unused result, but spin_forever diverges!
                Instruction {
                    result: ValueId(3),
                    ty: Type::Int,
                    op: Op::Call {
                        func_name: "spin_forever".to_string(),
                        args: Vec::new(),
                    },
                    span: Default::default(),
                },
                Instruction {
                    result: ValueId(4),
                    ty: Type::Int,
                    op: Op::ConstInt(0),
                    span: Default::default(),
                },
            ],
            terminator: Terminator::Return(Some(ValueId(4)), Default::default()),
        }],
    };
    let mut eff_mod = SirModule {
        name: "eff_mod".to_string(),
        functions: vec![spin_fn, caller_fn],
        ..Default::default()
    };
    let cg = CallGraph::build(&eff_mod);
    let eff = EffectAnalyzer::analyze_module(&eff_mod, &cg);
    assert!(
        !eff.is_function_pure("spin_forever"),
        "infinite-loop function must NOT be classified as pure"
    );
    let dce = DeadCodeEliminationPass::new();
    dce.run_on_function_with_effects(&mut eff_mod.functions[1], Some(&eff));
    let remaining_calls: Vec<&str> = eff_mod.functions[1].blocks[0]
        .instructions
        .iter()
        .filter_map(|i| match &i.op {
            Op::Call { func_name, .. } => Some(func_name.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        remaining_calls.contains(&"syntra_str_index"),
        "DCE must preserve throwing syntra_str_index call: {remaining_calls:?}"
    );
    assert!(
        remaining_calls.contains(&"spin_forever"),
        "DCE must preserve potentially diverging spin_forever call: {remaining_calls:?}"
    );

    // 3. PGO Leaf Inliner must preserve zero-store / load-before-store stack slots
    let leaf_zero_store = SirFunction {
        name: "leaf_slot".to_string(),
        params: Vec::new(),
        return_type: Type::Int,
        entry_block: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![
                Instruction {
                    result: ValueId(0),
                    ty: Type::Int,
                    op: Op::Alloc {
                        domain: MemoryDomain::Stack,
                        ty: Type::Int,
                    },
                    span: Default::default(),
                },
                Instruction {
                    result: ValueId(1),
                    ty: Type::Int,
                    op: Op::Load { ptr: ValueId(0) },
                    span: Default::default(),
                },
            ],
            terminator: Terminator::Return(Some(ValueId(1)), Default::default()),
        }],
    };
    let pgo_caller = SirFunction {
        name: "main".to_string(),
        params: Vec::new(),
        return_type: Type::Int,
        entry_block: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![Instruction {
                result: ValueId(0),
                ty: Type::Int,
                op: Op::Call {
                    func_name: "leaf_slot".to_string(),
                    args: Vec::new(),
                },
                span: Default::default(),
            }],
            terminator: Terminator::Return(Some(ValueId(0)), Default::default()),
        }],
    };
    let mut pgo_mod = SirModule {
        name: "pgo_mod".to_string(),
        functions: vec![leaf_zero_store, pgo_caller],
        ..Default::default()
    };
    let mut hot = HashSet::new();
    hot.insert("leaf_slot".to_string());
    let mut calls = HashMap::new();
    calls.insert("leaf_slot".to_string(), 1000);
    let pgo = PgoOptimizationPass::new(hot, calls);
    let inlined = pgo.run_on_module(&mut pgo_mod);
    assert_eq!(inlined, 1, "expected leaf_slot to inline into main");
    SirVerifier::new(&pgo_mod.functions[1])
        .with_module(&pgo_mod)
        .verify()
        .expect("inlined main with zero-store stack slot must pass SirVerifier");

    // 4. EscapePromotionPass must fail closed on unknown class size & trapping ctors
    let unknown_size_fn = SirFunction {
        name: "unknown_size".to_string(),
        params: Vec::new(),
        return_type: Type::Void,
        entry_block: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![Instruction {
                result: ValueId(0),
                ty: Type::Class("Mystery".to_string()),
                op: Op::Alloc {
                    domain: MemoryDomain::TracingManaged,
                    ty: Type::Class("Mystery".to_string()),
                },
                span: Default::default(),
            }],
            terminator: Terminator::Return(None, Default::default()),
        }],
    };
    let mut unknown_mod = SirModule {
        name: "unknown_size_mod".to_string(),
        functions: vec![unknown_size_fn],
        ..Default::default()
    };
    let promoted = EscapePromotionPass::new().run_on_module(&mut unknown_mod);
    assert_eq!(
        promoted, 0,
        "EscapePromotionPass must NOT promote class with unknown byte size"
    );

    let trapping_ctor = SirFunction {
        name: "TrapObj_new".to_string(),
        params: vec![
            SirParam {
                id: ValueId(0),
                name: "this".to_string(),
                ty: Type::Class("TrapObj".to_string()),
            },
            SirParam {
                id: ValueId(1),
                name: "d".to_string(),
                ty: Type::Int,
            },
        ],
        return_type: Type::Void,
        entry_block: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![
                Instruction {
                    result: ValueId(2),
                    ty: Type::Int,
                    op: Op::ConstInt(10),
                    span: Default::default(),
                },
                Instruction {
                    result: ValueId(3),
                    ty: Type::Int,
                    op: Op::Binary {
                        op: BinaryOp::Div,
                        left: ValueId(2),
                        right: ValueId(1),
                    },
                    span: Default::default(),
                },
                Instruction {
                    result: ValueId(4),
                    ty: Type::Void,
                    op: Op::SetField {
                        object: ValueId(0),
                        field_name: "v".to_string(),
                        offset: 0,
                        val: ValueId(3),
                    },
                    span: Default::default(),
                },
            ],
            terminator: Terminator::Return(None, Default::default()),
        }],
    };
    let use_trap_fn = SirFunction {
        name: "use_trap".to_string(),
        params: Vec::new(),
        return_type: Type::Void,
        entry_block: BlockId(0),
        blocks: vec![BasicBlock {
            id: BlockId(0),
            params: Vec::new(),
            instructions: vec![
                Instruction {
                    result: ValueId(0),
                    ty: Type::Class("TrapObj".to_string()),
                    op: Op::Alloc {
                        domain: MemoryDomain::TracingManaged,
                        ty: Type::Class("TrapObj".to_string()),
                    },
                    span: Default::default(),
                },
                Instruction {
                    result: ValueId(1),
                    ty: Type::Int,
                    op: Op::ConstInt(0),
                    span: Default::default(),
                },
                Instruction {
                    result: ValueId(2),
                    ty: Type::Void,
                    op: Op::Call {
                        func_name: "TrapObj_new".to_string(),
                        args: vec![ValueId(0), ValueId(1)],
                    },
                    span: Default::default(),
                },
            ],
            terminator: Terminator::Return(None, Default::default()),
        }],
    };
    let mut trap_sizes = HashMap::new();
    trap_sizes.insert("TrapObj".to_string(), 16);
    let mut trap_mod = SirModule {
        name: "trap_mod".to_string(),
        functions: vec![trapping_ctor, use_trap_fn],
        class_sizes: trap_sizes,
        ..Default::default()
    };
    let trap_promoted = EscapePromotionPass::new().run_on_module(&mut trap_mod);
    assert_eq!(
        trap_promoted, 0,
        "EscapePromotionPass must NOT promote objects initialized by trapping constructors"
    );
}

#[test]
fn test_r3d_backend_3way_parity_alloc_array_stale_error_and_recursive_main() {
    let tmp = unique_temp_dir("syntra_r3d_3way");

    // 1. Out-of-bounds negative & oversize array index errors caught cleanly across all 3 engines,
    //    plus stale TLS error never leaks past fused GetField/GetIndex/SetField/SetIndex/push.
    let safety_src = r#"
class Pair {
    public int x;
    public int y;
    new(int x, int y) {
        this.x = x;
        this.y = y;
    }
}

func main(): int {
    int[] arr = [10, 20, 30];
    int neg_caught = 0;
    try {
        int v = arr[-5];
    } catch (e) {
        neg_caught = 1;
    }

    int huge_caught = 0;
    try {
        int v2 = arr[20000000];
    } catch (e) {
        huge_caught = 1;
    }

    // Exercise fused GetField/SetField/GetIndex/SetIndex/push inside a try/catch right after
    // caught errors and inside a loop so stale TLS error clearing is thoroughly verified.
    Pair p = new Pair(1, 2);
    int sum = 0;
    int leaked_err = 0;
    try {
        for (int i = 0; i < 10; i = i + 1) {
            arr.push(i);
            arr[0] = arr[0] + 1;
            p.x = p.x + arr[1];
            sum = sum + p.x + arr[0];
        }
    } catch (e) {
        leaked_err = 1;
    }

    println(neg_caught);
    println(huge_caught);
    println(leaked_err);
    println(sum);
    if (neg_caught == 1 && huge_caught == 1 && leaked_err == 0 && sum > 0) {
        return 42;
    }
    return 1;
}
"#;
    let (stdout1, code1) = run_3way_parity(&tmp, "r3d_alloc_and_fused", safety_src);
    assert_eq!(code1, 42);
    assert!(
        stdout1.starts_with("1\n1\n0\n"),
        "unexpected stdout: {stdout1}"
    );

    // 2. Recursive `main()` compiles and runs identically across Interpreter, Cranelift, and LLVM
    let rec_main_src = r#"
class Counter {
    public static int n = 3;
}

func main(): int {
    if (Counter.n <= 0) {
        return 10;
    }
    Counter.n = Counter.n - 1;
    int sub = main();
    return sub + 5;
}
"#;
    let (stdout2, code2) = run_3way_parity(&tmp, "r3d_recursive_main", rec_main_src);
    assert_eq!(code2, 25);
    assert_eq!(stdout2, "");

    let _ = fs::remove_dir_all(&tmp);
}
