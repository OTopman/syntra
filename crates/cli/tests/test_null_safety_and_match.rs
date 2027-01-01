use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
}

fn temp_dir(prefix: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "syntra_null_match_{prefix}_{}_{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn run_all_three_backends(dir: &Path, src_path: &Path, name: &str) -> (Output, Output, Output) {
    let syn = syn_bin();
    let interp = Command::new(&syn)
        .arg("run")
        .arg(src_path)
        .current_dir(dir)
        .output()
        .expect("run interpreter");

    let cl_bin = dir.join(format!("{name}_cranelift"));
    let cl_build = Command::new(&syn)
        .arg("build")
        .arg(src_path)
        .arg("-o")
        .arg(&cl_bin)
        .current_dir(dir)
        .output()
        .expect("build cranelift");
    assert!(
        cl_build.status.success(),
        "[{name}] Cranelift build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&cl_build.stdout),
        String::from_utf8_lossy(&cl_build.stderr)
    );
    let cl_run = Command::new(&cl_bin)
        .current_dir(dir)
        .output()
        .expect("exec cranelift binary");

    let llvm_bin = dir.join(format!("{name}_llvm"));
    let llvm_build = Command::new(&syn)
        .arg("build")
        .arg("--release")
        .arg(src_path)
        .arg("-o")
        .arg(&llvm_bin)
        .current_dir(dir)
        .output()
        .expect("build llvm release");
    assert!(
        llvm_build.status.success(),
        "[{name}] LLVM --release build failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&llvm_build.stdout),
        String::from_utf8_lossy(&llvm_build.stderr)
    );
    let llvm_run = Command::new(&llvm_bin)
        .current_dir(dir)
        .output()
        .expect("exec llvm binary");

    (interp, cl_run, llvm_run)
}

fn assert_three_way_ok(dir: &Path, src: &str, name: &str, expected_stdout: &str) {
    let src_path = dir.join("main.syn");
    fs::write(&src_path, src).expect("write source");
    let (interp, cl, llvm) = run_all_three_backends(dir, &src_path, name);
    for (label, out) in [
        ("interpreter", &interp),
        ("cranelift", &cl),
        ("llvm --release", &llvm),
    ] {
        assert!(
            out.status.success(),
            "[{name}] {label} failed (code {:?}):\nstdout:\n{}\nstderr:\n{}",
            out.status.code(),
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let raw_stdout = String::from_utf8_lossy(&out.stdout).replace("\r\n", "\n");
        let stdout = if label == "interpreter" {
            raw_stdout
                .strip_suffix("\n[Program exited with code: 0]\n")
                .unwrap_or(&raw_stdout)
                .to_string()
        } else {
            raw_stdout
        };
        assert_eq!(
            stdout,
            expected_stdout,
            "[{name}] {label} stdout mismatch!\nstderr:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn three_way_reference_and_primitive_null_safety_and_helpers() {
    let dir = temp_dir("null_safety");
    let src = r#"
class Address {
    public string city;
    new(string city) {
        this.city = city;
    }
    public func upperCity(): string {
        return this.city.toUpper();
    }
}

class User {
    public string name;
    public Address? addr;
    new(string name, Address? addr) {
        this.name = name;
        this.addr = addr;
    }
}

class Counter {
    public int hits = 0;
    public func bump(string fallback): string {
        this.hits = this.hits + 1;
        return fallback;
    }
}

func forceBang(User? u): string {
    return u!.name;
}

func main(): int {
    // 1. Reference nullability, ?. chaining, ?? short-circuiting
    Counter ctr = new Counter();
    User? u1 = new User("Ada", new Address("Lagos"));
    User? u2 = new User("Bob", null);
    User? u3 = null;

    string c1 = u1?.addr?.upperCity() ?? ctr.bump("MISS1");
    string c2 = u2?.addr?.upperCity() ?? ctr.bump("MISS2");
    string c3 = u3?.addr?.upperCity() ?? ctr.bump("MISS3");
    println(c1 + "|" + c2 + "|" + c3 + "|" + ctr.hits);

    // 2. Safe indexing ?[ on nullable arrays
    int[]? maybeArr = [10, 20, 30];
    int[]? noArr = null;
    int a1 = maybeArr?[1] ?? -1;
    int a2 = noArr?[0] ?? -9;
    println(a1 + "|" + a2);

    // 3. Primitive nullability: 0 / 0.0 / false are strictly distinct from null
    int? z = 0;
    int? nInt = null;
    float? zf = 0.0;
    float? nFloat = null;
    bool? bf = false;
    bool? nBool = null;

    bool pOk = (z != null) && (nInt == null) && (z == 0) && (z != nInt)
        && (zf != null) && (nFloat == null) && (zf == 0.0)
        && (bf != null) && (nBool == null) && (bf == false);
    int? z2 = 0;
    bool eqBox = (z == z2) && (nInt == null) && ((z ?? 99) == 0) && ((nInt ?? 99) == 99);
    println(pOk + "|" + eqBox + "|" + (bf ?? true));

    // 4. Nullable element arrays and maps
    int?[] scores = [0, null, 7];
    int s0 = scores[0] ?? -1;
    int s1 = scores[1] ?? -2;
    int s2 = scores[2] ?? -3;
    println(s0 + "|" + s1 + "|" + s2);

    Map<string, int?> cache = new Map<string, int?>();
    cache.set("zero", 0);
    cache.set("empty", null);
    int? cz = cache.getOrNull("zero");
    int? ce = cache.getOrNull("empty");
    int? cm = cache.getOrNull("missing");
    println((cz != null) + "|" + (cz ?? -1) + "|" + (ce == null) + "|" + (cm == null));

    // 5. Array null-safe helpers + System.getEnvOrNull
    int[] nums = [5, 8, 13];
    int[] empty = [];
    println((nums.firstOrNull() ?? -1) + "|" + (nums.lastOrNull() ?? -1) + "|" + (nums.getOrNull(9) ?? -1) + "|" + (empty.firstOrNull() ?? -1));
    string? missingEnv = System.getEnvOrNull("SYNTRA_DEFINITELY_UNSET_ENV_VAR_9991");
    println(missingEnv == null);

    // 6. ! traps with NullReferenceError + stack trace + Error.cause: Error?
    string caughtInfo = "none";
    try {
        string bad = forceBang(null);
        println(bad);
    } catch (NullReferenceError nre) {
        bool hasFrame = nre.stack.contains("forceBang");
        bool causeNull = nre.cause == null;
        caughtInfo = nre.name + "|" + hasFrame + "|" + causeNull;
    }
    println(caughtInfo);

    // 7. Error.cause non-null chaining with ?.
    Error inner = new IoError("disk failed").withCode("E_IO");
    Error outer = Error.wrap("load failed", inner);
    string? causeCode = outer.cause?.code;
    println(causeCode ?? "no_code");
    return 0;
}
"#;
    let expected = concat!(
        "LAGOS|MISS2|MISS3|2\n",
        "20|-9\n",
        "true|true|false\n",
        "0|-2|7\n",
        "true|0|true|true\n",
        "5|13|-1|-1\n",
        "true\n",
        "NullReferenceError|true|true\n",
        "E_IO\n",
    );
    assert_three_way_ok(&dir, src, "null_safety", expected);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn three_way_flow_sensitive_smart_narrowing() {
    let dir = temp_dir("smart_narrowing");
    let src = r#"
class Node {
    public int val;
    public Node? next;
    new(int val, Node? next) {
        this.val = val;
        this.next = next;
    }
}

func greet(string? name): string {
    if (name == null) {
        return "anon";
    }
    return "hi:" + name.toUpper();
}

func doublePositive(int? n): int {
    if (n != null && n > 0) {
        return n * 2;
    }
    if (n == null || n == 0) {
        return -1;
    }
    return n;
}

func sumList(Node? head): int {
    int total = 0;
    Node? cur = head;
    while (cur != null) {
        total = total + cur.val;
        cur = cur.next;
    }
    return total;
}

func main(): int {
    println(greet(null) + "|" + greet("syntra"));
    println(doublePositive(null) + "|" + doublePositive(0) + "|" + doublePositive(-4) + "|" + doublePositive(6));

    Node list = new Node(10, new Node(20, new Node(12, null)));
    println(sumList(list) + "|" + sumList(null));
    return 0;
}
"#;
    let expected = "anon|hi:SYNTRA\n-1|-1|-4|12\n42|0\n";
    assert_three_way_ok(&dir, src, "smart_narrowing", expected);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn three_way_enums_generics_recursive_and_exhaustive_match() {
    let dir = temp_dir("enums_match");
    let src = r#"
enum Color {
    Red,
    Green,
    Blue,
}

enum RideState {
    Requested(string pickup),
    Assigned(string driver, int eta),
    Completed(int fareCents),
    Cancelled,

    public func isTerminal(): bool {
        return match (this) {
            RideState.Completed(_) | RideState.Cancelled => true,
            RideState.Requested(_) | RideState.Assigned(_, _) => false,
        };
    }
}

enum Result<T, E> {
    Ok(T value),
    Err(E error),

    public func unwrapOr(T fallback): T {
        return match (this) {
            Result.Ok(v) => v,
            Result.Err(_) => fallback,
        };
    }
}

enum Arith {
    Num(int v),
    Add(Arith l, Arith r),
    Mul(Arith l, Arith r),

    public func eval(): int {
        return match (this) {
            Arith.Num(v) => v,
            Arith.Add(l, r) => l.eval() + r.eval(),
            Arith.Mul(l, r) => l.eval() * r.eval(),
        };
    }
}

class FakeRouter {
    public func match(string path): string {
        return "route:" + path;
    }
}

func divide(int a, int b): Result<int, string> {
    if (b == 0) {
        return Result.Err("div0");
    }
    return Result.Ok(a / b);
}

func classifyRide(RideState s): string {
    return match (s) {
        RideState.Requested(p) => "req:" + p,
        RideState.Assigned(d, eta) if eta <= 3 => "soon:" + d,
        RideState.Assigned(d, eta) => {
            int mins = eta;
            "wait:" + d + ":" + mins
        },
        RideState.Completed(fare) => "done:" + fare,
        RideState.Cancelled => "cancel",
    };
}

func describeOptInt(int? x): string {
    return match (x) {
        null => "none",
        -1 | 0 => "zero_or_neg1",
        v if v > 10 => "big:" + v,
        v => "small:" + v,
    };
}

func main(): int {
    // 1. Unit enum equality, toString, and or-pattern match
    Color c1 = Color.Red;
    Color c2 = Color.Red;
    Color c3 = Color.Blue;
    int colorCode = match (c3) {
        Color.Red | Color.Green => 1,
        Color.Blue => 2,
    };
    println((c1 == c2) + "|" + (c1 != c3) + "|" + c1.toString() + "|" + colorCode);

    // 2. Payload enum, guards, block tail expr, methods, structural equality
    RideState r1 = RideState.Assigned("Kofi", 2);
    RideState r2 = RideState.Assigned("Kofi", 2);
    RideState r3 = RideState.Assigned("Kofi", 8);
    RideState r4 = RideState.Completed(1500);
    println(classifyRide(r1) + "|" + classifyRide(r3) + "|" + classifyRide(r4));
    println((r1 == r2) + "|" + (r1 == r3) + "|" + r1.isTerminal() + "|" + r4.isTerminal());
    println(r1.toString());

    // 3. Generic enum Result<T, E> with inferred and explicit type args
    Result<int, string> ok = divide(42, 6);
    Result<int, string> err = divide(42, 0);
    Result<int, string> explicitOk = Result<int, string>.Ok(99);
    println(ok.unwrapOr(-1) + "|" + err.unwrapOr(-1) + "|" + explicitOk.unwrapOr(-1));
    println((ok == Result<int, string>.Ok(7)) + "|" + (err == Result<int, string>.Err("div0")));

    // 4. Recursive tree enum + structural equality
    Arith tree1 = Arith.Mul(Arith.Add(Arith.Num(2), Arith.Num(5)), Arith.Num(6));
    Arith tree2 = Arith.Mul(Arith.Add(Arith.Num(2), Arith.Num(5)), Arith.Num(6));
    Arith tree3 = Arith.Num(42);
    println(tree1.eval() + "|" + (tree1 == tree2) + "|" + (tree1 == tree3));

    // 5. Nullable match with auto-narrowing + negative literal + or-pattern + guard
    println(describeOptInt(null) + "|" + describeOptInt(-1) + "|" + describeOptInt(0) + "|" + describeOptInt(4) + "|" + describeOptInt(25));

    // 6. Statement match with diverging throw/return/break arms + contextual router.match()
    int acc = 0;
    for (int i = 0; i < 4; i = i + 1) {
        match (i) {
            0 => { acc = acc + 10; },
            1 => { acc = acc + 20; },
            2 => break,
            _ => { acc = acc + 100; },
        }
    }
    string caughtDiv = "ok";
    try {
        int? missing = null;
        int mustExist = match (missing) {
            null => throw new ValueError("missing_val"),
            v => v,
        };
        println(mustExist);
    } catch (ValueError ve) {
        caughtDiv = ve.message;
    }
    FakeRouter router = new FakeRouter();
    println(acc + "|" + caughtDiv + "|" + router.match("/rides"));
    return 0;
}
"#;
    let expected = concat!(
        "true|true|Color.Red|2\n",
        "soon:Kofi|wait:Kofi:8|done:1500\n",
        "true|false|false|true\n",
        "RideState.Assigned(Kofi, 2)\n",
        "7|-1|99\n",
        "true|true\n",
        "42|true|false\n",
        "none|zero_or_neg1|zero_or_neg1|small:4|big:25\n",
        "30|missing_val|route:/rides\n",
    );
    assert_three_way_ok(&dir, src, "enums_match", expected);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn three_way_multithreaded_gc_stress_enums_and_boxed_nullables() {
    let dir = temp_dir("gc_stress");
    let src = r#"
enum Packet {
    Empty,
    Data(int seq, int? payload),
}

func worker(int id): int {
    int sum = 0;
    for (int i = 0; i < 200; i = i + 1) {
        int? maybeVal = null;
        if (i % 2 == 0) {
            maybeVal = i + id;
        }
        Packet p = Packet.Data(i, maybeVal);
        int delta = match (p) {
            Packet.Empty => 0,
            Packet.Data(seq, val) => match (val) {
                null => seq,
                v => v,
            },
        };
        sum = sum + delta;
    }
    return sum;
}

func main(): int {
    Task<int> t1 = Task.spawn(() => worker(1));
    Task<int> t2 = Task.spawn(() => worker(2));
    Task<int> t3 = Task.spawn(() => worker(3));
    Task<int> t4 = Task.spawn(() => worker(4));
    int total = (await t1) + (await t2) + (await t3) + (await t4);
    println(total);
    return 0;
}
"#;
    // Each worker sums i from 0..199 = 19900, plus id on 100 even iterations:
    // w(1)=20000, w(2)=20100, w(3)=20200, w(4)=20300 => total = 80600
    assert_three_way_ok(&dir, src, "gc_stress", "80600\n");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn compile_time_diagnostics_for_null_safety_and_match() {
    let syn = syn_bin();
    let dir = temp_dir("diagnostics");

    let cases: &[(&str, &str, &str)] = &[
        (
            "null_001.syn",
            "NULL-001",
            "func main(): int { string s = null; return 0; }",
        ),
        (
            "null_002.syn",
            "NULL-002",
            "func take(int x): int { return x; } func main(): int { int? a = 1; return take(a); }",
        ),
        (
            "null_003.syn",
            "NULL-003",
            "class U { public string name = \"a\"; } func main(): int { U? u = null; println(u.name); return 0; }",
        ),
        (
            "null_004_void.syn",
            "NULL-004",
            "func bad(): void? { return; } func main(): int { return 0; }",
        ),
        (
            "null_004_double.syn",
            "NULL-004",
            "func main(): int { int?? x = null; return 0; }",
        ),
        (
            "null_005.syn",
            "NULL-005",
            "class Inner { public int v = 1; } class Outer { public Inner inner; new() {} } func main(): int { return 0; }",
        ),
        (
            "match_001.syn",
            "MATCH-001",
            "enum E { A, B, C } func main(): int { E e = E.A; return match (e) { E.A => 1, E.B => 2 }; }",
        ),
        (
            "match_002.syn",
            "MATCH-002",
            "enum E { A, B } func main(): int { E e = E.A; return match (e) { E.A => 1, E.B => 2, E.A => 3 }; }",
        ),
        (
            "match_003.syn",
            "MATCH-003",
            "enum E { Pair(int a, int b) } func main(): int { E e = E.Pair(1, 2); return match (e) { E.Pair(x) => x }; }",
        ),
        (
            "match_004.syn",
            "MATCH-004",
            "enum E { A, B } func main(): int { E e = E.A; int x = match (e) { E.A => 1, E.B => \"oops\" }; return x; }",
        ),
    ];

    for (filename, expected_code, code) in cases {
        let path = dir.join(filename);
        fs::write(&path, code).expect("write negative test");
        let out = Command::new(&syn)
            .arg("check")
            .arg(&path)
            .current_dir(&dir)
            .output()
            .expect("run syn check");
        assert!(
            !out.status.success(),
            "[{filename}] expected syn check to fail with {expected_code}, but it succeeded!"
        );
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            combined.contains(expected_code),
            "[{filename}] expected diagnostic code '{expected_code}' in output, got:\n{combined}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}
