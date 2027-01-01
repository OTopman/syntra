use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn syn_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_syn"))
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

fn run_differential(tmp: &std::path::Path, stem: &str, source: &str) -> (String, i32) {
    let syn = syn_bin();
    let src_path = tmp.join(format!("{stem}.syn"));
    let bin_path = tmp.join(format!("{stem}_bin"));
    fs::write(&src_path, source).expect("write source");

    let interp = Command::new(&syn)
        .arg("run")
        .arg(&src_path)
        .current_dir(tmp)
        .output()
        .expect("run interpreter");
    let build = Command::new(&syn)
        .arg("build")
        .arg(&src_path)
        .arg("-o")
        .arg(&bin_path)
        .current_dir(tmp)
        .output()
        .expect("build native");
    assert!(
        build.status.success(),
        "native build failed for {stem}:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let native = Command::new(&bin_path)
        .current_dir(tmp)
        .output()
        .expect("run native");

    assert!(
        interp.status.success(),
        "syn run failed for {stem}:\n{}",
        String::from_utf8_lossy(&interp.stderr)
    );
    let native_code = native.status.code().expect("native exit code");

    let native_stdout = String::from_utf8_lossy(&native.stdout).into_owned();
    let interp_stdout = String::from_utf8_lossy(&interp.stdout).into_owned();
    let footer = format!("[Program exited with code: {native_code}]\n");
    assert!(
        interp_stdout.ends_with(&footer),
        "return code diverged for {stem}: expected '{footer}', got interp stdout:\n{interp_stdout}\nnative stdout:\n{native_stdout}"
    );
    let stripped_interp = interp_stdout
        .strip_suffix(&format!("\n{footer}"))
        .map(|s| {
            if native_stdout.ends_with('\n') && !s.is_empty() && !s.ends_with('\n') {
                format!("{s}\n")
            } else {
                s.to_string()
            }
        })
        .or_else(|| interp_stdout.strip_suffix(&footer).map(str::to_string))
        .unwrap_or(interp_stdout.clone());
    assert_eq!(
        stripped_interp, native_stdout,
        "stdout diverged for {stem}:\nINTERP:\n{stripped_interp}\nNATIVE:\n{native_stdout}"
    );
    (native_stdout, native_code)
}

#[test]
fn test_fe002_air007_generic_functions_and_classes_parity() {
    let syn = syn_bin();
    let tmp = unique_temp_dir("syntra_generics_parity");
    let src = r#"
class Box<T> {
    public T val;
    new(T v) {
        this.val = v;
    }
    func get(): T {
        return this.val;
    }
    func set(T v) {
        this.val = v;
    }
    func cloneBox(): Box<T> {
        return new Box<T>(this.val);
    }
}

class Pair<A, B> {
    public A first;
    public B second;
    new(A first, B second) {
        this.first = first;
        this.second = second;
    }
    func getFirst(): A {
        return this.first;
    }
    func getSecond(): B {
        return this.second;
    }
}

func identity<T>(T x): T {
    return x;
}

func pickSecond<A, B>(A a, B b): B {
    return b;
}

func wrapBox<T>(T v): Box<T> {
    return new Box<T>(v);
}

func unbox<T>(Box<T> b): T {
    return b.get();
}

func headOr<T>(T[] items, T fallback): T {
    if (items.length() == 0) {
        return fallback;
    }
    return items[0];
}

func main(): int {
    Box<int> bi = new Box<int>(10);
    bi.set(bi.get() + 5);

    Box<bool> bb = new Box<bool>(false);
    bb.set(true);

    Box<float> bf = wrapBox(3.25);
    Box<float> bfCopy = bf.cloneBox();
    bf.set(bf.get() * 2.0 + 0.5);

    Box<string> bs = new Box<string>("syn");
    bs.set(bs.get() + "-ok");

    float[] fItems = [1.5, 2.5, 4.0];
    Box<float[]> bArr = new Box<float[]>(fItems);

    Box<Box<float>> nested = new Box<Box<float>>(bfCopy);
    float nestedVal = nested.get().get();

    Pair<float, bool> pair = new Pair<float, bool>(unbox(bf), unbox(bb));
    Box<float>[] boxList = [bfCopy, bf];

    int idInt = identity(27);
    float idFloat = identity(1.75);
    bool idBool = identity(true);
    string idStr = pickSecond(99, "generic-str");
    float firstF = headOr(bArr.get(), 0.0);

    println($"bi={bi.get()}|bb={pair.getSecond()}|bf={pair.getFirst()}|nested={nestedVal}");
    println($"bs={bs.get()}|idFloat={idFloat}|idBool={idBool}|idStr={idStr}|firstF={firstF}");
    println($"boxList={boxList[0].get()},{boxList[1].get()}");

    if (bi.get() != 15 || idInt != 27 || pair.getSecond() == false) {
        return 10;
    }
    if (pair.getFirst() != 7.0 || nestedVal != 3.25 || firstF != 1.5) {
        return 11;
    }
    return 42;
}
"#;
    let (stdout, code) = run_differential(&tmp, "generics_ok", src);
    assert_eq!(code, 42);
    assert!(stdout.contains("bi=15|bb=true|bf=7|nested=3.25\n"));
    assert!(stdout.contains("bs=syn-ok|idFloat=1.75|idBool=true|idStr=generic-str|firstF=1.5\n"));
    assert!(stdout.contains("boxList=3.25,7\n"));

    let bad_cases = [
        (
            "conflicting_generic_fn_inference",
            "func same<T>(T a, T b): T { return a; }\nfunc main(): int { int x = same(1, \"bad\"); return x; }",
        ),
        (
            "uninferrable_generic_param",
            "func ghost<T>(int x): int { return x; }\nfunc main(): int { return ghost(5); }",
        ),
        (
            "missing_class_type_args",
            "class Box<T> { public T v; new(T v) { this.v = v; } }\nfunc main(): int { Box b = new Box(1); return 0; }",
        ),
        (
            "wrong_class_setter_type",
            "class Box<T> { public T v; new(T v) { this.v = v; } func set(T v) { this.v = v; } }\nfunc main(): int { Box<float> b = new Box<float>(1.5); b.set(\"bad\"); return 0; }",
        ),
    ];
    for (label, bad_src) in bad_cases {
        let p = tmp.join(format!("bad_{label}.syn"));
        fs::write(&p, bad_src).unwrap();
        let out = Command::new(&syn)
            .arg("check")
            .arg(&p)
            .current_dir(&tmp)
            .output()
            .unwrap();
        assert!(
            !out.status.success(),
            "syn check should reject invalid generic case '{label}'"
        );
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_air005_higher_order_array_callbacks_parity() {
    let syn = syn_bin();
    let tmp = unique_temp_dir("syntra_sir005_callbacks");
    let src = r#"
class Tag<T> {
    public T item;
    new(T item) {
        this.item = item;
    }
    func get(): T {
        return this.item;
    }
}

func identity<T>(T x): T {
    return x;
}

func scaleFloat(float x): float {
    return x * 1.5;
}

func keepPositiveFloat(float x): bool {
    return x > 0.0;
}

func sumFloats(float acc, float x): float {
    return acc + x;
}

func logWord(string s) {
    println("word:" + s);
}

func main(): int {
    float[] nums = [-2.0, 1.5, 4.0, -0.5, 2.0];
    float[] clamped = nums.map((float x) => {
        if (x < 0.0) {
            return 0.0;
        }
        return x * 2.0;
    });
    float[] scaled = nums.filter(keepPositiveFloat).map(scaleFloat);
    float total = scaled.reduce(sumFloats, 0.5);
    float blockTotal = clamped.reduce((float acc, float v) => {
        if (v > 0.0) {
            return acc + v;
        }
        return acc;
    }, 0.0);

    string[] words = ["alpha", "beta", "apricot", "plum"];
    string[] aWords = words.filter(w => {
        if (w.startsWith("a")) {
            return true;
        }
        return false;
    });
    string[] upperWords = aWords.map(w => w.toUpper()).map(identity);
    string joined = upperWords.reduce((acc, w) => {
        if (acc == "") {
            return w;
        }
        return acc + "," + w;
    }, "");

    bool[] flags = [true, false, true, true];
    int trueCount = flags.filter(b => b).map((bool b) => {
        if (b) {
            return 1;
        }
        return 0;
    }).reduce((int a, int b) => a + b, 0);

    Tag<float>[] tags = nums.filter(x => x > 1.0).map(x => new Tag<float>(x + 0.25));
    tags.forEach((Tag<float> t) => {
        if (t.get() < 2.0) {
            println("small:" + t.get());
            return;
        }
        println("large:" + t.get());
    });
    upperWords.forEach(logWord);

    println($"total={total}|blockTotal={blockTotal}|joined={joined}|trueCount={trueCount}");
    if (total != 11.75 || blockTotal != 15.0 || trueCount != 3) {
        return 10;
    }
    return 42;
}
"#;
    let (stdout, code) = run_differential(&tmp, "callbacks_ok", src);
    assert_eq!(code, 42);
    assert!(stdout.contains("small:1.75\nlarge:4.25\nlarge:2.25\n"));
    assert!(stdout.contains("word:ALPHA\nword:APRICOT\n"));
    assert!(stdout.contains("total=11.75|blockTotal=15|joined=ALPHA,APRICOT|trueCount=3\n"));

    let bad_cases = [
        (
            "bad_map_arity",
            "func main(): int { int[] a = [1, 2]; int[] b = a.map((int x, int y) => x + y); return b.length(); }",
        ),
        (
            "bad_filter_non_bool",
            "func main(): int { int[] a = [1, 2]; int[] b = a.filter(x => x + 1); return b.length(); }",
        ),
        (
            "bad_map_block_fallthrough",
            "func main(): int { int[] a = [1, 2]; int[] b = a.map((int x) => { if (x > 0) { return x; } }); return b.length(); }",
        ),
        (
            "bad_reduce_return_type",
            "func main(): int { int[] a = [1, 2]; int s = a.reduce((int acc, int x) => \"nope\", 0); return s; }",
        ),
    ];
    for (label, bad_src) in bad_cases {
        let p = tmp.join(format!("bad_cb_{label}.syn"));
        fs::write(&p, bad_src).unwrap();
        let out = Command::new(&syn)
            .arg("check")
            .arg(&p)
            .current_dir(&tmp)
            .output()
            .unwrap();
        assert!(
            !out.status.success(),
            "syn check should reject invalid callback case '{label}'"
        );
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_air009_try_finally_abrupt_exits_parity() {
    let syn = syn_bin();
    let tmp = unique_temp_dir("syntra_sir009_finally");

    let src = r#"
func retFromTry(bool early): float {
    try {
        println("t1:try");
        if (early) {
            return 3.5;
        }
        println("t1:body_end");
    } finally {
        println("t1:finally");
    }
    return 9.25;
}

func retFromCatch(): string {
    try {
        println("t2:try");
        throw new Error("err2");
    } catch (e) {
        println("t2:catch:" + e.message);
        return "from_catch:" + e.message;
    } finally {
        println("t2:finally");
    }
}

func finallyOverridesReturn(): int {
    try {
        println("t3:try");
        return 10;
    } finally {
        println("t3:finally_override");
        return 77;
    }
}

func finallyOverridesThrow(): int {
    try {
        throw new Error("suppressed_by_finally_return");
    } finally {
        println("t4:finally_override_throw");
        return 88;
    }
}

func finallyThrowOverridesReturn(): string {
    try {
        try {
            return "never_returned";
        } finally {
            println("t8:finally_throws");
            throw new Error("finally_err");
        }
    } catch (ef) {
        return "t8:caught:" + ef.message;
    }
}

func main(): int {
    float r1 = retFromTry(true);
    float r2 = retFromTry(false);
    string r3 = retFromCatch();
    int r4 = finallyOverridesReturn();
    int r5 = finallyOverridesThrow();
    println($"r1={r1}|r2={r2}|r3={r3}|r4={r4}|r5={r5}");

    // Uncaught throw in try-only-finally propagated to outer catch after inner finally runs once
    try {
        try {
            println("t5:inner_try");
            throw new Error("inner_boom");
        } finally {
            println("t5:inner_finally");
        }
    } catch (e) {
        println("t5:outer_caught:" + e.message);
    } finally {
        println("t5:outer_finally");
    }

    // Division by zero in try-only-finally propagated to outer catch after inner finally runs once
    try {
        try {
            int z = 0;
            int bad = 10 / z;
            println(bad);
        } finally {
            println("t6:div_finally");
        }
    } catch (DivisionByZeroError e) {
        println("t6:div_caught:" + e.message);
    }

    // Rethrow from catch block still runs its own finally once before outer catch
    try {
        try {
            throw new Error("first");
        } catch (e) {
            println("t7:inner_catch:" + e.message);
            throw new Error("rethrown:" + e.message);
        } finally {
            println("t7:inner_finally");
        }
    } catch (e2) {
        println("t7:outer_catch:" + e2.message);
    }

    // Throw inside finally overrides prior return from try
    println(finallyThrowOverridesReturn());

    // Inline block-bodied Array.map callback with try/finally around return
    int[] mapped = [2, 4].map((int x) => {
        try {
            return x * 10;
        } finally {
            println($"t9:map_fin:{x}");
        }
    });
    println($"mapped={mapped[0]},{mapped[1]}");

    return 42;
}
"#;
    let (stdout, code) = run_differential(&tmp, "finally_ok", src);
    assert_eq!(code, 42);
    let expected = "\
t1:try
t1:finally
t1:try
t1:body_end
t1:finally
t2:try
t2:catch:err2
t2:finally
t3:try
t3:finally_override
t4:finally_override_throw
r1=3.5|r2=9.25|r3=from_catch:err2|r4=77|r5=88
t5:inner_try
t5:inner_finally
t5:outer_caught:inner_boom
t5:outer_finally
t6:div_finally
t6:div_caught:Division by zero
t7:inner_catch:first
t7:inner_finally
t7:outer_catch:rethrown:first
t8:finally_throws
t8:caught:finally_err
t9:map_fin:2
t9:map_fin:4
mapped=20,40
";
    assert_eq!(stdout, expected);

    // 2. Top-level uncaught throw escaping try/finally must execute finally ONCE and exit nonzero (1)
    let uncaught_src = r#"
func main(): int {
    try {
        println("BEFORE_THROW");
        throw new Error("UNCAUGHT_BOOM");
    } finally {
        println("FINALLY_RAN_ONCE");
    }
    println("UNREACHABLE_AFTER");
    return 0;
}
"#;
    let uncaught_path = tmp.join("uncaught_finally.syn");
    let uncaught_bin = tmp.join("uncaught_finally_bin");
    fs::write(&uncaught_path, uncaught_src).unwrap();

    let interp_out = Command::new(&syn)
        .arg("run")
        .arg(&uncaught_path)
        .current_dir(&tmp)
        .output()
        .unwrap();
    let build_out = Command::new(&syn)
        .arg("build")
        .arg(&uncaught_path)
        .arg("-o")
        .arg(&uncaught_bin)
        .current_dir(&tmp)
        .output()
        .unwrap();
    assert!(
        build_out.status.success(),
        "uncaught finally build failed:\n{}",
        String::from_utf8_lossy(&build_out.stderr)
    );
    let native_out = Command::new(&uncaught_bin)
        .current_dir(&tmp)
        .output()
        .unwrap();

    assert_eq!(interp_out.status.code(), Some(1));
    assert_eq!(native_out.status.code(), Some(1));

    let interp_stdout = String::from_utf8_lossy(&interp_out.stdout);
    let interp_stderr = String::from_utf8_lossy(&interp_out.stderr);
    let native_stdout = String::from_utf8_lossy(&native_out.stdout);
    let native_stderr = String::from_utf8_lossy(&native_out.stderr);

    assert_eq!(interp_stdout, "BEFORE_THROW\nFINALLY_RAN_ONCE\n");
    assert!(interp_stderr.contains("UNCAUGHT_BOOM"));
    assert!(native_stdout.starts_with("BEFORE_THROW\nFINALLY_RAN_ONCE\n"));
    assert_eq!(native_stdout.matches("FINALLY_RAN_ONCE").count(), 1);
    assert!(!native_stdout.contains("UNREACHABLE_AFTER"));
    let native_combined = format!("{native_stdout}{native_stderr}");
    assert!(native_combined.contains("UNCAUGHT_BOOM"));

    let _ = fs::remove_dir_all(&tmp);
}
