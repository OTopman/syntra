use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

#[cfg(all(unix, any(target_arch = "x86_64", target_arch = "aarch64")))]
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("{prefix}_{}_{}", std::process::id(), nonce));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

/// Runs a `.syn` program across all three execution engines:
/// 1. Interpreter (`syn run`)
/// 2. Native Cranelift (`syn build`)
/// 3. Native LLVM `-O3` + ThinLTO (`syn build --release`)
///
/// Returns `(interp_stdout, cranelift_stdout, llvm_stdout)` after asserting exit code 0 on all three.
fn run_three_way_parity(test_name: &str, source: &str) -> (String, String, String) {
    let dir = unique_temp_dir(&format!("syntra_p2_{test_name}"));
    let src_path = dir.join("prog.syn");
    fs::write(&src_path, source).expect("write source");

    // 1. Interpreter
    let interp_out = Command::new(syn_bin())
        .arg("run")
        .arg(&src_path)
        .current_dir(&dir)
        .output()
        .expect("run interpreter");
    assert!(
        interp_out.status.success(),
        "[{test_name}] interpreter failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&interp_out.stdout),
        String::from_utf8_lossy(&interp_out.stderr)
    );
    let interp_stdout = String::from_utf8_lossy(&interp_out.stdout).to_string();

    // 2. Native Cranelift
    let cl_bin = dir.join(format!("prog_cl{}", std::env::consts::EXE_SUFFIX));
    let cl_build = Command::new(syn_bin())
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&cl_bin)
        .current_dir(&dir)
        .output()
        .expect("build cranelift");
    assert!(
        cl_build.status.success(),
        "[{test_name}] cranelift build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&cl_build.stdout),
        String::from_utf8_lossy(&cl_build.stderr)
    );
    let cl_run = Command::new(&cl_bin)
        .current_dir(&dir)
        .output()
        .expect("run cranelift binary");
    assert!(
        cl_run.status.success(),
        "[{test_name}] cranelift binary failed (code {:?}):\nstdout:\n{}\nstderr:\n{}",
        cl_run.status.code(),
        String::from_utf8_lossy(&cl_run.stdout),
        String::from_utf8_lossy(&cl_run.stderr)
    );
    let cl_stdout = String::from_utf8_lossy(&cl_run.stdout).to_string();

    // 3. Native LLVM --release
    let ll_bin = dir.join(format!("prog_llvm{}", std::env::consts::EXE_SUFFIX));
    let ll_build = Command::new(syn_bin())
        .arg("build")
        .arg(&src_path)
        .arg("--release")
        .arg("-o")
        .arg(&ll_bin)
        .current_dir(&dir)
        .output()
        .expect("build llvm release");
    assert!(
        ll_build.status.success(),
        "[{test_name}] llvm --release build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&ll_build.stdout),
        String::from_utf8_lossy(&ll_build.stderr)
    );
    let ll_run = Command::new(&ll_bin)
        .current_dir(&dir)
        .output()
        .expect("run llvm binary");
    assert!(
        ll_run.status.success(),
        "[{test_name}] llvm binary failed (code {:?}):\nstdout:\n{}\nstderr:\n{}",
        ll_run.status.code(),
        String::from_utf8_lossy(&ll_run.stdout),
        String::from_utf8_lossy(&ll_run.stderr)
    );
    let ll_stdout = String::from_utf8_lossy(&ll_run.stdout).to_string();

    let _ = fs::remove_dir_all(&dir);
    (interp_stdout, cl_stdout, ll_stdout)
}

#[test]
fn test_phase2_core_ergonomics_three_way_parity() {
    let src = r#"
/* outer block comment
   /* nested block comment */
   still inside comment */
func wrap(string s): string {
    return "[" + s + "]";
}

func apply(int x, (int) => int cb): int {
    return cb(x);
}

func doubleIt(int n): int {
    return n * 2;
}

class Counter {
    public int calls;
    new() { this.calls = 0; }
    func nextIdx(): int {
        this.calls += 1;
        return 1;
    }
}

func main(): int {
    // Unary !
    bool flag = false;
    println(!flag);
    println(!!flag);

    // Hex, binary, octal, scientific, and exact i64::MIN
    int hexVal = 0xFF;
    int binVal = 0b1010;
    int octVal = 0o77;
    float sci = 1.5e2;
    int minVal = -9223372036854775808;
    println(hexVal);
    println(binVal);
    println(octVal);
    println(sci);
    println(minVal == (-9223372036854775807 - 1));

    // Signed arithmetic right shift parity
    int neg = -8;
    println(neg >> 1);
    println((-8) >> 1);

    // break & continue with try/finally
    int finCount = 0;
    int sum = 0;
    for (int i = 0; i < 6; i += 1) {
        try {
            if (i == 2) {
                continue;
            }
            if (i == 5) {
                break;
            }
            sum += i;
        } finally {
            finCount += 1;
        }
    }
    println(sum);
    println(finCount);

    // Compound assignment evaluates index expression strictly once
    Counter ctr = new Counter();
    int[] arr = [10, 20, 30];
    arr[ctr.nextIdx()] += 5;
    println(arr[1]);
    println(ctr.calls);

    // Interpolated string with nested quotes & braces
    string interp = $"a {wrap(\"}\")} b";
    println(interp);

    // Function type annotation & multi-dimensional arrays
    println(apply(21, doubleIt));
    int[][] grid = [[1, 2], [3, 4]];
    println(grid[1][0] + grid[0][1]);
    return 0;
}
"#;
    let (interp, cl, ll) = run_three_way_parity("ergonomics", src);
    let expected_lines = [
        "true", "false", "255", "10", "63", "150", "true", "-4", "-4", "8", "6", "25", "1",
        "a [}] b", "42", "5",
    ];
    for (label, out) in [("interp", &interp), ("cranelift", &cl), ("llvm", &ll)] {
        for line in &expected_lines {
            assert!(
                out.lines().any(|l| l.trim() == *line),
                "[{label}] missing expected line '{line}' in output:\n{out}"
            );
        }
    }
    assert_eq!(cl, ll, "Cranelift and LLVM outputs must match identically");
}

#[test]
fn test_phase2_type_and_domain_soundness_rejections() {
    let invalid_type_cases: &[(&str, &str)] = &[
        ("call_non_callable_int", "func main(): int { int x = 5; x(1); return 0; }"),
        (
            "static_call_on_instance_method",
            "class Foo { func hi(): int { return 1; } } func main(): int { return Foo.hi(); }",
        ),
        (
            "instance_call_on_static_method",
            "class Foo { static func hi(): int { return 1; } } func main(): int { Foo f = new Foo(); return f.hi(); }",
        ),
        (
            "this_in_static_method",
            "class Foo { public int x; static func bad(): int { return this.x; } } func main(): int { return 0; }",
        ),
        ("non_lvalue_assign", "func main(): int { 1 + 2 = 3; return 0; }"),
        ("ghost_type", "func main(): int { GhostType g = null; return 0; }"),
        (
            "wrong_generic_arity",
            "class Box<T> { public T v; new(T v) { this.v = v; } } func main(): int { Box<int, string> b = null; return 0; }",
        ),
        (
            "raw_generic_narrowing",
            "func main(): int { Channel c = new Channel<int>(1); Channel<int> c2 = c; return 0; }",
        ),
        (
            "variadic_extern_rejected",
            "extern \"C\" func printf(string fmt, ...): i32; func main(): int { return 0; }",
        ),
    ];

    for (name, code) in invalid_type_cases {
        let parse_res = syntra_syntax::parse(code);
        let rejected = match parse_res {
            Err(_) => true,
            Ok(prog) => syntra_frontend::check(&prog).is_err(),
        };
        assert!(
            rejected,
            "Invalid program '{name}' MUST be rejected at compile time:\n{code}"
        );
    }

    let invalid_domain_cases: &[(&str, &str)] = &[
        (
            "arena_alias_use_after_destroy",
            r#"
class Node { public int v; new(int v) { this.v = v; } }
func main(): int {
    Arena a = Arena.create(1024);
    Node n = a.alloc(new Node(7));
    Arena b = a;
    b.destroy();
    return n.v;
}
"#,
        ),
        (
            "arena_ref_escaped_via_array_literal",
            r#"
class Node { public int v; new(int v) { this.v = v; } }
func leak(): Node[] {
    Arena a = Arena.create(1024);
    Node n = a.alloc(new Node(1));
    Node[] arr = [n];
    return arr;
}
func main(): int { return 0; }
"#,
        ),
        (
            "arena_ref_cross_iteration_use_after_reset",
            r#"
class Node { public int v; new(int v) { this.v = v; } }
func main(): int {
    Arena a = Arena.create(1024);
    Node saved = a.alloc(new Node(0));
    int i = 0;
    while (i < 2) {
        if (i == 1) {
            int x = saved.v;
        }
        saved = a.alloc(new Node(i));
        a.reset();
        i += 1;
    }
    return 0;
}
"#,
        ),
        (
            "stored_lambda_thread_capture_arena_ref",
            r#"
class Node { public int v; new(int v) { this.v = v; } }
func main(): int {
    Arena a = Arena.create(1024);
    Node n = a.alloc(new Node(42));
    () => int cb = () => n.v;
    Task<int> t = Task.spawn(cb);
    return t.join();
}
"#,
        ),
    ];

    for (name, code) in invalid_domain_cases {
        let prog = syntra_syntax::parse(code)
            .unwrap_or_else(|e| panic!("Domain test '{name}' should parse cleanly: {e:?}"));
        let res = syntra_frontend::check_with_domains(&prog, true);
        assert!(
            res.is_err(),
            "Strict memory domain test '{name}' MUST be rejected:\n{code}"
        );
    }
}

#[test]
fn test_phase2_oop_inheritance_interfaces_statics_namespaces_parity() {
    let src = r#"
interface Greeter {
    func greet(): string;
}

class Animal implements Greeter {
    public static int created = 0;
    public string name;
    public int legs = 4;

    new(string name) {
        this.name = name;
        Animal.created += 1;
    }

    func greet(): string {
        return "Animal:" + this.name;
    }
}

class Dog extends Animal {
    public string breed;

    new(string name, string breed) {
        super(name);
        this.breed = breed;
    }

    override func greet(): string {
        return super.greet() + "/" + this.breed;
    }
}

namespace Geo {
    namespace Inner {
        class Point {
            public int x = 10;
            public int y;
            new(int y) { this.y = y; }
            func sum(): int { return this.x + this.y; }
        }
    }
}

func runGreeter(Greeter g): string {
    return g.greet();
}

func main(): int {
    Animal a = new Animal("Fox");
    Dog d = new Dog("Rex", "Husky");
    println(runGreeter(a));
    println(runGreeter(d));
    println(d.legs);
    println(Animal.created);

    Geo.Inner.Point p = new Geo.Inner.Point(32);
    println(p.sum());
    return 0;
}
"#;
    let (interp, cl, ll) = run_three_way_parity("oop_ns", src);
    for (label, out) in [("interp", &interp), ("cranelift", &cl), ("llvm", &ll)] {
        for expected in ["Animal:Fox", "Animal:Rex/Husky", "4", "2", "42"] {
            assert!(
                out.lines().any(|l| l.trim() == expected),
                "[{label}] missing '{expected}' in:\n{out}"
            );
        }
    }
    assert_eq!(cl, ll, "Cranelift and LLVM OOP outputs must match");
}

#[test]
fn test_phase2_closures_callbacks_mutable_capture_and_8_args_parity() {
    let src = r#"
func sq(float x): float {
    return x * x;
}

func isEven(int n): bool {
    return (n % 2) == 0;
}

func callFloat((float) => float f, float v): float {
    return f(v);
}

func callBool((int) => bool pred, int v): bool {
    return pred(v);
}

func main(): int {
    // 1. Mutable capture cell shared with outer scope & persisting across calls
    int count = 0;
    (int) => int inc = (int by) => {
        count += by;
        return count;
    };
    println(inc(3));
    println(inc(4));
    println(count);

    // 2. Named float callback trampoline & bool callback trampoline
    println(callFloat(sq, 3.5));
    println(callBool(isEven, 4));
    println(callBool(isEven, 5));

    // 3. 8-argument closure call (zero truncation beyond 6 args!)
    int bonus = 100;
    (int, int, int, int, int, int, int, int) => int sum8 = (int a, int b, int c, int d, int e, int f, int g, int h) => {
        return a + b + c + d + e + f + g + h + bonus;
    };
    println(sum8(1, 2, 3, 4, 5, 6, 7, 8));
    return 0;
}
"#;
    let (interp, cl, ll) = run_three_way_parity("closures", src);
    for (label, out) in [("interp", &interp), ("cranelift", &cl), ("llvm", &ll)] {
        for expected in ["3", "7", "7", "12.25", "true", "false", "136"] {
            assert!(
                out.lines().any(|l| l.trim() == expected),
                "[{label}] missing '{expected}' in:\n{out}"
            );
        }
    }
    assert_eq!(cl, ll, "Cranelift and LLVM closure outputs must match");
}

#[test]
fn test_phase2_codegen_boxed_float_bool_overwrite_and_null_deref_catch() {
    let src = r#"
class Holder {
    public bool flag;
    public int tag;
    new(bool flag, int tag) {
        this.flag = flag;
        this.tag = tag;
    }
}

class NullableBox {
    public Holder? item;
    new() {}
}

func readTag(Holder? h): int {
    return h!.tag;
}

func main(): int {
    // 1. Boxed float roundtrip through closure & Map
    (float) => float idFloat = (float x) => x;
    float f = idFloat(1.5);
    println(f);

    Map<string, float> mf = new Map<string, float>();
    mf.set("pi", 1.5);
    println(mf.get("pi"));

    // 2. Bool field overwrite true -> false leaves clean zero byte/word
    Holder h = new Holder(true, 99);
    h.flag = false;
    println(h.flag);
    println(h.tag);

    // 3. Direct null assertion trap caught cleanly by try/catch (zero segfault!)
    NullableBox nb = new NullableBox();
    Holder? empty = nb.item;
    string caught1 = "none";
    try {
        int bad = empty!.tag;
        println(bad);
    } catch (e) {
        caught1 = "caught_direct";
    }
    println(caught1);

    // 4. Null assertion trap inside helper caught cleanly by caller try/catch
    string caught2 = "none";
    try {
        int bad2 = readTag(empty);
        println(bad2);
    } catch (e) {
        caught2 = "caught_helper";
    }
    println(caught2);
    return 0;
}
"#;
    let (interp, cl, ll) = run_three_way_parity("codegen_soundness", src);
    for (label, out) in [("interp", &interp), ("cranelift", &cl), ("llvm", &ll)] {
        for expected in ["1.5", "false", "99", "caught_direct", "caught_helper"] {
            assert!(
                out.lines().any(|l| l.trim() == expected),
                "[{label}] missing '{expected}' in:\n{out}"
            );
        }
    }
    assert_eq!(cl, ll, "Cranelift and LLVM codegen outputs must match");
}

#[test]
fn test_phase2_optimizer_soundness_escape_constfold_and_pgo_inline() {
    use syntra_analysis::escape::{EscapeAnalyzer, EscapeReason, EscapeState};
    use syntra_diagnostics::Span;
    use syntra_frontend::Type;
    use syntra_opt::const_fold::ConstantFoldingPass;
    use syntra_opt::escape_promoter::EscapePromotionPass;
    use syntra_opt::pgo::PgoOptimizationPass;
    use syntra_opt::OptimizationPass;
    use syntra_sir::ir::*;
    use syntra_syntax::ast::BinaryOp;

    let sp = Span::new(0, 1);

    // 1. EscapeAnalyzer must mark object stored through a parameter pointer as escaping!
    {
        let func = SirFunction {
            name: "store_into_param".to_string(),
            params: vec![SirParam {
                id: ValueId(0),
                name: "out_slot".to_string(),
                ty: Type::Int,
            }],
            return_type: Type::Void,
            entry_block: BlockId(0),
            blocks: vec![BasicBlock {
                id: BlockId(0),
                params: vec![],
                instructions: vec![
                    Instruction {
                        result: ValueId(1),
                        ty: Type::Class("Item".to_string()),
                        op: Op::Alloc {
                            domain: MemoryDomain::TracingManaged,
                            ty: Type::Class("Item".to_string()),
                        },
                        span: sp,
                    },
                    Instruction {
                        result: ValueId(2),
                        ty: Type::Void,
                        op: Op::Store {
                            ptr: ValueId(0),
                            val: ValueId(1),
                        },
                        span: sp,
                    },
                ],
                terminator: Terminator::Return(None, sp),
            }],
        };
        let module = SirModule {
            name: "esc_mod".to_string(),
            class_sizes: std::collections::HashMap::new(),
            extern_funcs: vec![],
            functions: vec![func],
            ..Default::default()
        };
        let report = EscapeAnalyzer::analyze_module(&module);
        let fact = report
            .facts
            .iter()
            .find(|f| f.value_id == ValueId(1))
            .expect("Expected AllocationFact for v1");
        assert!(
            matches!(
                fact.escape_state,
                EscapeState::Escaped(EscapeReason::StoredToHeap(_))
            ),
            "Object stored through parameter pointer MUST escape, got {:?}",
            fact.escape_state
        );
    }

    // 2. EscapePromotionPass must NOT delete zero-arg constructor side effects!
    {
        let code = r#"
class SideEffect {
    public int x;
    new() {
        println("ctor_ran");
        this.x = 77;
    }
}
func main(): int {
    SideEffect s = new SideEffect();
    return s.x;
}
"#;
        let prog = syntra_syntax::parse(code).unwrap();
        syntra_frontend::check(&prog).unwrap();
        let mut module = syntra_sir::lower_and_verify(&prog).unwrap();
        let pass = EscapePromotionPass;
        let _ = pass.run_on_module(&mut module);
        let main_fn = module.functions.iter().find(|f| f.name == "main").unwrap();
        let has_ctor_or_print = main_fn.blocks.iter().any(|b| {
            b.instructions.iter().any(|i| {
                matches!(&i.op, Op::Call { func_name, .. } if func_name == "SideEffect_new" || func_name == "syntra_println_str" || func_name == "println")
            })
        });
        assert!(
            has_ctor_or_print,
            "EscapePromotionPass must NOT delete zero-arg constructor side effects!"
        );
    }

    // 3. ConstantFoldingPass folds signed (-8) >> 1 == -4
    {
        let mut module = SirModule {
            name: "cf_shr".to_string(),
            class_sizes: std::collections::HashMap::new(),
            extern_funcs: vec![],
            functions: vec![SirFunction {
                name: "main".to_string(),
                params: vec![],
                return_type: Type::Int,
                entry_block: BlockId(0),
                blocks: vec![BasicBlock {
                    id: BlockId(0),
                    params: vec![],
                    instructions: vec![
                        Instruction {
                            result: ValueId(0),
                            ty: Type::Int,
                            op: Op::ConstInt(-8),
                            span: sp,
                        },
                        Instruction {
                            result: ValueId(1),
                            ty: Type::Int,
                            op: Op::ConstInt(1),
                            span: sp,
                        },
                        Instruction {
                            result: ValueId(2),
                            ty: Type::Int,
                            op: Op::Binary {
                                op: BinaryOp::Shr,
                                left: ValueId(0),
                                right: ValueId(1),
                            },
                            span: sp,
                        },
                    ],
                    terminator: Terminator::Return(Some(ValueId(2)), sp),
                }],
            }],
            ..Default::default()
        };
        let changed = ConstantFoldingPass.run_on_function(&mut module.functions[0]);
        assert!(changed, "ConstantFoldingPass should fold (-8) >> 1");
        assert!(
            matches!(
                module.functions[0].blocks[0].instructions[2].op,
                Op::ConstInt(-4)
            ),
            "Expected signed (-8) >> 1 == -4, got {:?}",
            module.functions[0].blocks[0].instructions[2].op
        );
    }

    // 4. PgoOptimizationPass actually inlines lowered Syntra leaf functions!
    {
        let code = r#"
func addOne(int x): int {
    return x + 1;
}
func main(): int {
    int a = addOne(10);
    int b = addOne(a);
    return b;
}
"#;
        let prog = syntra_syntax::parse(code).unwrap();
        syntra_frontend::check(&prog).unwrap();
        let mut module = syntra_sir::lower_and_verify(&prog).unwrap();
        let mut func_calls = std::collections::HashMap::new();
        func_calls.insert("addOne".to_string(), 100u64);
        let pgo = PgoOptimizationPass::new(std::collections::HashSet::new(), func_calls);
        let changed = pgo.run(&mut module).unwrap();
        assert!(
            changed,
            "PgoOptimizationPass must inline hot lowered Syntra leaf function 'addOne'"
        );
        let main_fn = module.functions.iter().find(|f| f.name == "main").unwrap();
        let remaining_calls = main_fn
            .blocks
            .iter()
            .flat_map(|b| b.instructions.iter())
            .filter(|i| matches!(&i.op, Op::Call { func_name, .. } if func_name == "addOne"))
            .count();
        assert_eq!(
            remaining_calls, 0,
            "All calls to hot leaf 'addOne' should have been inlined"
        );
    }
}

#[cfg(all(unix, any(target_arch = "x86_64", target_arch = "aarch64")))]
#[test]
fn test_phase2_self_hosting_math_map_float_utf8_libc_symbol_and_cleanup() {
    let dir = unique_temp_dir("syntra_p2_self_host");
    let syn_self_src = repo_root().join("src/syn_self.syn");
    let syn_self_bin = dir.join("syn_self_bin");
    let build_self = Command::new(syn_bin())
        .arg("build")
        .arg(&syn_self_src)
        .arg("-o")
        .arg(&syn_self_bin)
        .current_dir(&dir)
        .output()
        .expect("build syn_self");
    assert!(
        build_self.status.success(),
        "Failed building syn_self:\n{}",
        String::from_utf8_lossy(&build_self.stderr)
    );

    let test_syn = dir.join("p2_self_target.syn");
    let test_code = r#"
func read(int x): int {
    return x + 100;
}

func main(): int {
    println(Math.abs(-42));
    println(read(23));

    Map<string, float> m = new Map<string, float>();
    m.set("k", 0.1);
    float v = m.get("k");
    float sum = v + 3.14159;
    if (sum > 3.24 && sum < 3.25) {
        println("float_ok");
    }
    println("héllo");
    return 0;
}
"#;
    fs::write(&test_syn, test_code).expect("write test_syn");

    // 1. Test syn_self default ASM build (checks Math.abs, Map<string, float>, func read(), AND .s cleanup!)
    let out_asm_bin = dir.join("p2_asm_bin");
    let asm_out = Command::new(&syn_self_bin)
        .arg(&test_syn)
        .arg("--rt")
        .arg(repo_root().join("crates/runtime/native/syntra_rt.c"))
        .arg("-o")
        .arg(&out_asm_bin)
        .current_dir(&dir)
        .output()
        .expect("run syn_self asm");
    assert!(
        asm_out.status.success(),
        "syn_self asm failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&asm_out.stdout),
        String::from_utf8_lossy(&asm_out.stderr)
    );
    assert!(
        !PathBuf::from(format!("{}.s", out_asm_bin.display())).exists(),
        "Intermediate .s file should be cleaned up when --emit-asm / -S is not passed"
    );
    let run_asm = Command::new(&out_asm_bin).output().expect("run asm bin");
    assert!(run_asm.status.success());
    let asm_stdout = String::from_utf8_lossy(&run_asm.stdout);
    for expected in ["42", "123", "float_ok", "héllo"] {
        assert!(
            asm_stdout.lines().any(|l| l.trim() == expected),
            "syn_self asm missing '{expected}' in:\n{asm_stdout}"
        );
    }

    // 2. Test syn_self --release LLVM build (checks 0.1 / 3.14159 hex floats, UTF-8 byte lengths, exact ptr/void/double externs, AND .ll cleanup!)
    let out_ll_bin = dir.join("p2_ll_bin");
    let ll_out = Command::new(&syn_self_bin)
        .arg(&test_syn)
        .arg("--release")
        .arg("--rt")
        .arg(repo_root().join("crates/runtime/native/syntra_rt.c"))
        .arg("-o")
        .arg(&out_ll_bin)
        .current_dir(&dir)
        .output()
        .expect("run syn_self --release");
    assert!(
        ll_out.status.success(),
        "syn_self --release failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&ll_out.stdout),
        String::from_utf8_lossy(&ll_out.stderr)
    );
    assert!(
        !PathBuf::from(format!("{}.ll", out_ll_bin.display())).exists(),
        "Intermediate .ll file should be cleaned up when --emit-ir / --emit-llvm is not passed"
    );
    let run_ll = Command::new(&out_ll_bin).output().expect("run llvm bin");
    assert!(run_ll.status.success());
    let ll_stdout = String::from_utf8_lossy(&run_ll.stdout);
    for expected in ["42", "123", "float_ok", "héllo"] {
        assert!(
            ll_stdout.lines().any(|l| l.trim() == expected),
            "syn_self --release missing '{expected}' in:\n{ll_stdout}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}
