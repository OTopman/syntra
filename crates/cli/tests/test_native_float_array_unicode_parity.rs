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
    let bin_path = tmp.join(format!("{stem}_bin{}", std::env::consts::EXE_SUFFIX));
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
fn test_be001_be002_be004_be005_float_and_div_parity() {
    let tmp = unique_temp_dir("syntra_float_math_parity");
    let src = r#"
func main(): int {
    // BE-001: Exact IEEE-754 float equality and NaN/signed-zero/near-zero behavior
    float zero = 0.0;
    float negZero = -1.0 * 0.0;
    float tiny = 1.0 / 100000000000000000000.0; // 1e-20
    float posInf = 1.0 / 0.0;
    float negInf = -1.0 / 0.0;
    float nanVal = 0.0 / 0.0;

    if (zero == tiny) { return 10; }
    if ((zero != tiny) == false) { return 11; }
    if ((zero == negZero) == false) { return 12; }
    if (zero != negZero) { return 13; }
    if ((posInf == posInf) == false) { return 14; }
    if (posInf == negInf) { return 15; }
    if (nanVal == nanVal) { return 16; }
    if ((nanVal != nanVal) == false) { return 17; }

    // BE-002: Integer division and modulo by zero caught via language runtime errors
    int caught = 0;
    try {
        int z = 0;
        int bad = 42 / z;
        println(bad);
    } catch (e) {
        caught = caught + 1;
    }
    try {
        int z2 = 0;
        int bad2 = 42 % z2;
        println(bad2);
    } catch (e) {
        caught = caught + 1;
    }
    if (caught != 2) { return 18; }

    // BE-004: Floating-point and integer Math built-ins + global min/max/abs
    float hyp = Math.sqrt(Math.pow(3.0, 2.0) + Math.pow(4.0, 2.0));
    float a1 = Math.abs(-12.75);
    float a2 = abs(-6.25);
    float mn = Math.min(4.5, -2.25, 9.0);
    float mx = max(1.5, 8.75, 3.0);
    float cl = Math.clamp(12.5, -1.0, 7.25);
    float[] fArr = [3.5, -1.25, 9.5, 0.5];
    float arrMin = Math.min(fArr);
    float arrMax = Math.max(fArr);
    int iRoot = Math.sqrt(144);
    int iPow = Math.pow(2, 10);

    if (hyp != 5.0 || a1 != 12.75 || a2 != 6.25 || mn != -2.25 || mx != 8.75 || cl != 7.25) {
        return 19;
    }
    if (arrMin != -1.25 || arrMax != 9.5 || iRoot != 12 || iPow != 1024) {
        return 20;
    }

    // BE-005: Float-to-string across concatenation, interpolation, print, println, System.println
    string cat = "hyp=" + hyp + "|negZero=" + negZero + "|zero=" + zero + "|tiny=" + (1.0 / 100000.0);
    println(cat);
    println($"math={a1},{mn},{mx},{cl},{arrMin},{arrMax}");
    print(3.5);
    print("|");
    println(-42.0);
    System.println(0.1 + 0.2);
    System.println(posInf);
    System.println(negInf);
    System.println(nanVal);

    return 42;
}
"#;
    let (stdout, code) = run_differential(&tmp, "float_math_print", src);
    assert_eq!(code, 42);
    assert!(stdout.contains("hyp=5|negZero=-0|zero=0|tiny=0.00001\n"));
    assert!(stdout.contains("math=12.75,-2.25,8.75,7.25,-1.25,9.5\n"));
    assert!(stdout.contains("3.5|-42\n"));
    assert!(stdout.contains("0.30000000000000004\ninf\n-inf\nNaN\n"));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_be006_air011_rt032_arrays_for_in_and_unicode_case_parity() {
    let tmp = unique_temp_dir("syntra_array_unicode_parity");
    let src = r#"
class BoxItem {
    public int tag;
    public string label;
    new(int tag, string label) {
        this.tag = tag;
        this.label = label;
    }
}

func main(): int {
    // BE-006: bool[], float[], string[], class[], int[] literal, index, assign, push, get
    bool[] flags = [true, false, true];
    flags[1] = true;
    flags.push(false);
    if (flags[0] == false || flags[1] == false || flags.get(3)) { return 10; }

    float[] weights = [1.25, 2.5];
    weights[0] = -3.75;
    weights.push(6.5);
    if (weights[0] != -3.75 || weights.get(1) != 2.5 || weights[2] != 6.5) { return 11; }

    string[] words = ["alpha", "beta"];
    words[1] = "gamma";
    words.push("delta");
    if (words.join("-") != "alpha-gamma-delta") { return 12; }

    BoxItem[] items = [new BoxItem(7, "seven"), new BoxItem(8, "eight")];
    items[1] = new BoxItem(9, "nine");
    items.push(new BoxItem(10, "ten"));
    if (items[0].tag + items[1].tag + items[2].tag != 26) { return 13; }
    if (items[1].label != "nine") { return 14; }

    // SIR-011: for..in over mutable array observes future-index element updates
    // while preserving initial length when elements are appended mid-loop.
    int[] seq = [1, 2, 3];
    int observed = 0;
    for (x in seq) {
        observed = observed * 100 + x;
        if (x == 1) {
            seq[1] = 9;
            seq.push(77);
        }
    }
    if (observed != 10903 || seq.length() != 4 || seq[3] != 77) { return 15; }

    // Dynamic string concatenation preserves value immutability of shared dynamic LHS strings
    string dynBase = "CounterName".slice(0, 7);
    string dynExtended = dynBase + ".new" + ":" + 1;
    if (dynBase != "Counter" || dynExtended != "Counter.new:1") { return 16; }

    // RT-032: Unicode case conversion parity (ASCII, accented Latin, Greek + final sigma, Cyrillic, expansions)
    string ascii = "Syntra-HTTP_1.1";
    string latin = "café naïve über";
    string greekUpper = "ΣΟΦΟΣ ΟΣ";
    string cyrillic = "Привет Мир";
    string expand = "straße ﬁﬂ";

    println(ascii.toUpper() + "|" + ascii.toLower());
    println(latin.toUpper() + "|" + latin.toUpper().toLower());
    println(greekUpper.toLower() + "|" + greekUpper.toLower().toUpper());
    println(cyrillic.toUpper() + "|" + cyrillic.toLower());
    println(expand.toUpper());

    return 42;
}
"#;
    let (stdout, code) = run_differential(&tmp, "array_unicode", src);
    assert_eq!(code, 42);
    assert!(stdout.contains("SYNTRA-HTTP_1.1|syntra-http_1.1\n"));
    assert!(stdout.contains("CAFÉ NAÏVE ÜBER|café naïve über\n"));
    assert!(stdout.contains("σοφος ος|ΣΟΦΟΣ ΟΣ\n"));
    assert!(stdout.contains("ПРИВЕТ МИР|привет мир\n"));
    assert!(stdout.contains("STRASSE FIFL\n"));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_air008_task_spawn_callback_arity_and_type_validation() {
    let syn = syn_bin();
    let tmp = unique_temp_dir("syntra_sir008_task_spawn");

    // 1. Valid 0-arg and 1-arg Task.spawn parity
    let ok_src = r#"
func double_it(int x): int {
    return x * 2;
}

func scale_f(float x): float {
    return x * 2.5;
}

func push_chan(Channel<int> c): int {
    c.send(19);
    return 1;
}

func main(): int {
    Task t0 = Task.spawn(() => 10);
    Task t1 = Task.spawn(double_it, 6);
    Task t2 = Task.spawn((int v) => v + 1, 0);
    Task t_f = Task.spawn(scale_f, 2.0);
    Channel<int> ch = new Channel<int>(2);
    Task t3 = Task.spawn(push_chan, ch);
    int fromChan = ch.recv();
    t3.join();
    float scaled = t_f.join();
    if (scaled != 5.0) {
        return 99;
    }
    return t0.join() + t1.join() + t2.join() + fromChan;
}
"#;
    let (_, code) = run_differential(&tmp, "valid_task_spawn", ok_src);
    assert_eq!(code, 42);

    // 2. Invalid Task.spawn callback arities and wrong argument types must fail closed
    let bad_cases = [
        (
            "two_param_fn",
            "func addTwo(int a, int b): int { return a + b; }\nfunc main(): int { Task t = Task.spawn(addTwo, 5); return t.join(); }",
        ),
        (
            "missing_arg_for_one_param_fn",
            "func inc(int a): int { return a + 1; }\nfunc main(): int { Task t = Task.spawn(inc); return t.join(); }",
        ),
        (
            "extra_arg_for_zero_param_fn",
            "func seven(): int { return 7; }\nfunc main(): int { Task t = Task.spawn(seven, 5); return t.join(); }",
        ),
        (
            "two_param_lambda",
            "func main(): int { Task t = Task.spawn((int a, int b) => a + b, 5); return t.join(); }",
        ),
        (
            "wrong_arg_type",
            "func inc(int a): int { return a + 1; }\nfunc main(): int { Task t = Task.spawn(inc, \"not_int\"); return t.join(); }",
        ),
    ];

    for (label, bad_src) in bad_cases {
        let p = tmp.join(format!("bad_{label}.syn"));
        fs::write(&p, bad_src).unwrap();
        let check_out = Command::new(&syn)
            .arg("check")
            .arg(&p)
            .current_dir(&tmp)
            .output()
            .unwrap();
        assert!(
            !check_out.status.success(),
            "syn check should reject invalid Task.spawn case '{label}'"
        );
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_be007_rt013_map_indexed_generic_ownership_and_json_parity() {
    let tmp = unique_temp_dir("syntra_be007_rt013_parity");
    let src = r#"
class EntryBox<V> {
    public Map<string, V> inner;
    new() {
        this.inner = new Map<string, V>();
    }
    func putVal(string k, V v): void {
        this.inner[k] = v;
    }
    func readVal(string k): V {
        return this.inner[k];
    }
}

class TagItem {
    public int id;
    new(int id) { this.id = id; }
}

class OrderRecord {
    public string customer;
    public TagItem[] tags;
    public Map<string, int> counts;
    public bool paid;
    new(string customer, TagItem[] tags, Map<string, int> counts, bool paid) {
        this.customer = customer;
        this.tags = tags;
        this.counts = counts;
        this.paid = paid;
    }
}

func main(): int {
    // BE-007: indexed map set/get (`m[k] = v`), generic Map<string, V>, and keys/values lifetime
    Map<string, float> fMap = new Map<string, float>();
    fMap["pi"] = 3.25;
    if (fMap["pi"] != 3.25 || fMap.get("pi") != 3.25) { return 10; }

    Map<string, string> sMap = new Map<string, string>();
    sMap["greeting"] = "hello-owned";
    string[] ks = sMap.keys();
    string[] vs = sMap.values();
    sMap.remove("greeting");
    sMap.clear();
    if (ks.length() != 1 || ks[0] != "greeting" || vs.length() != 1 || vs[0] != "hello-owned") {
        return 11;
    }

    Map<string, TagItem> objMap = new Map<string, TagItem>();
    objMap["a"] = new TagItem(77);
    if (objMap["a"].id != 77) { return 12; }

    // Nested user Map<string, Map<string, int>> keeps live aliased inner map across clear()
    Map<string, int> innerCounts = new Map<string, int>();
    innerCounts["n"] = 4;
    Map<string, Map<string, int>> nestedMaps = new Map<string, Map<string, int>>();
    nestedMaps["c"] = innerCounts;
    nestedMaps.clear();
    if (innerCounts["n"] != 4) { return 12; }

    EntryBox<float> gBox = new EntryBox<float>();
    gBox.putVal("half", 0.5);
    if (gBox.readVal("half") != 0.5) { return 13; }

    // RT-013: Nested JSON arrays/objects round-trip, sorted keys, user classes, and typed Json.stringify parity
    Map<string, any> doc = Json.parse("{\"z\":1,\"nums\":[10,20,30],\"flags\":[true,false],\"nested\":{\"tiny\":0.00001,\"ok\":true}}");
    if (!doc.has("nums") || doc.size() != 4) { return 14; }
    println(Json.stringify(doc));

    OrderRecord ord = new OrderRecord("Ada", [new TagItem(1), new TagItem(2)], innerCounts, true);
    println(Json.stringify(ord));
    println(Json.stringify(objMap));

    int[] iArr = [4, 5, 6];
    float[] fArr = [1.5, 0.00001];
    bool[] bArr = [true, false];
    string[] strArr = ["a\"b", "c\nd"];
    println(Json.stringify(42));
    println(Json.stringify(0.00001));
    println(Json.stringify(false));
    println(Json.stringify("x\ty"));
    println(Json.stringify(iArr));
    println(Json.stringify(fArr));
    println(Json.stringify(bArr));
    println(Json.stringify(strArr));

    // Catchable error on non-finite float stringify
    int caught = 0;
    try {
        float nanVal = 0.0 / 0.0;
        println(Json.stringify(nanVal));
    } catch (e) {
        caught = caught + 1;
    }
    try {
        Json.parse("{\"bad\":[1,]}");
    } catch (e) {
        caught = caught + 1;
    }
    if (caught != 2) { return 15; }

    return 42;
}
"#;
    let (stdout, code) = run_differential(&tmp, "map_json_parity", src);
    assert_eq!(code, 42);
    assert!(stdout.contains("{\"flags\":[true,false],\"nested\":{\"ok\":true,\"tiny\":0.00001},\"nums\":[10,20,30],\"z\":1}\n"));
    assert!(stdout.contains("{\"counts\":{\"n\":4},\"customer\":\"Ada\",\"paid\":true,\"tags\":[{\"id\":1},{\"id\":2}]}\n"));
    assert!(stdout.contains("{\"a\":{\"id\":77}}\n"));
    assert!(stdout.contains("[4,5,6]\n[1.5,0.00001]\n[true,false]\n[\"a\\\"b\",\"c\\nd\"]\n"));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_air003_capturing_closures_and_callbacks_parity() {
    let tmp = unique_temp_dir("syntra_sir003_closures");
    let src = r#"
class Counter {
    public int base;
    public float weight;
    new(int b, float w) {
        this.base = b;
        this.weight = w;
    }

    func makeAdder(int bonus): (int) => int {
        string tag = "ok";
        return (int delta) => {
            if (tag == "ok") {
                return this.base + bonus + delta;
            }
            return 0;
        };
    }

    func scaleAll(float[] xs, float extra): float[] {
        return xs.map((float x) => (x * this.weight) + extra);
    }
}

func apply2(int a, int b, (int, int) => int cb): int {
    return cb(a, b);
}

func main(): int {
    int outer = 5;
    float mult = 1.5;
    bool flag = true;
    string label = "sync";
    Counter c = new Counter(10, 2.0);

    // Capturing local primitives + class reference + nested lambda
    (int) => int outerFn = (int k) => {
        (int) => int innerFn = (int m) => {
            int bonus = 0;
            if (flag && label == "sync") {
                bonus = c.base;
            }
            return outer + bonus + k + m;
        };
        return innerFn(3);
    };
    if (outerFn(2) != 20) { return 11; }

    // Capturing implicit `this` and fields across returned closures and array callbacks
    (int) => int addFromThis = c.makeAdder(7);
    if (addFromThis(4) != 21) { return 12; }

    float[] scaled = c.scaleAll([2.0], 0.5);
    if (scaled[0] != 4.5) { return 13; }

    // Capturing float + passing closure into higher-order function
    (float) => float floatCapture = (float x) => x * mult + 1.0;
    if (floatCapture(4.0) != 7.0) { return 14; }

    int ho = apply2(3, 9, (int x, int y) => (x * outer) + y);
    if (ho != 24) { return 15; }

    // Capturing lambda in Task.spawn and ThreadPool.submit
    Task<int> tSpawn = Task.spawn((int x) => outer + c.base + x, 6);
    if (await tSpawn != 21) { return 16; }

    ThreadPool pool = new ThreadPool(2);
    Task<int> tpTask = pool.submit((int x) => outer + x + c.base, 8);
    int tpRes = tpTask.join();
    pool.shutdown();
    if (tpRes != 23) { return 17; }

    println("CLOSURES_OK");
    return 42;
}
"#;
    let (stdout, code) = run_differential(&tmp, "capturing_closures", src);
    assert_eq!(code, 42);
    assert!(stdout.contains("CLOSURES_OK\n"));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_rt020_typed_async_and_task_spawn_parity() {
    let tmp = unique_temp_dir("syntra_rt020_typed_async");
    let src = r#"
class BoxedResult {
    public int code;
    public string msg;
    new(int c, string m) {
        this.code = c;
        this.msg = m;
    }
}

async func wideAndTyped(
    int a, int b, int c, int d,
    int e, int f, float g, string h
): float {
    int total = a + b + c + d + e + f;
    if (h == "double" && total == 21) {
        return 42.0 + (g * 2.0);
    }
    return g;
}

async func asyncFlag(bool cond, string prefix): bool {
    return cond && prefix == "yes";
}

async func asyncObj(int code, string msg): BoxedResult {
    return new BoxedResult(code, msg);
}

async func asyncVoidFail(bool failNow): void {
    if (failNow) {
        throw new Error("boom-from-worker");
    }
}

func main(): int {
    float w = await wideAndTyped(1, 2, 3, 4, 5, 6, 1.5, "double");
    if (w != 45.0) { return 21; }

    Task<bool> tb = asyncFlag(true, "yes");
    if (tb.join() == false) { return 22; }

    BoxedResult br = await asyncObj(7, "typed-ok");
    if (br.code != 7 || br.msg != "typed-ok") { return 23; }

    // Void async + caught error from worker thread
    await asyncVoidFail(false);
    int caught = 0;
    try {
        await asyncVoidFail(true);
    } catch (e) {
        caught = caught + 1;
    }
    if (caught != 1) { return 24; }

    // Typed Task.spawn with float arg & float return, bool return, class return, and error
    Task<float> tf = Task.spawn((float x) => x * 1.5 + 0.5, 3.0);
    if (await tf != 5.0) { return 25; }

    Task<BoxedResult> to = Task.spawn((int k) => new BoxedResult(k + 1, "spawned"), 9);
    BoxedResult spawned = to.join();
    if (spawned.code != 10 || spawned.msg != "spawned") { return 26; }

    try {
        Task<int> bad = Task.spawn(() => {
            throw new Error("spawn-boom");
            return 1;
        });
        bad.join();
    } catch (e) {
        caught = caught + 1;
    }
    if (caught != 2) { return 27; }

    println("ASYNC_TYPED_OK");
    return 42;
}
"#;
    let (stdout, code) = run_differential(&tmp, "typed_async_parity", src);
    assert_eq!(code, 42);
    assert!(stdout.contains("ASYNC_TYPED_OK\n"));
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn test_any_string_coercion_and_map_any_parity() {
    let tmp = unique_temp_dir("syntra_any_str_parity");
    let src = r#"
func main(): int {
    // 1. Json.parse Map<string, any> -> string and int coercion via "" + and println
    Map<string, any> parsed = Json.parse("{\"email\":\"ada@syntraride.app\",\"fare\":1500,\"zero\":0}");
    string email = "" + parsed.get("email");
    string fare = "" + parsed.get("fare");
    string zero = "" + parsed.get("zero");
    if (email != "ada@syntraride.app") { return 11; }
    if (fare != "1500") { return 12; }
    if (zero != "0") { return 13; }
    println(parsed.get("email"));
    println(parsed.get("fare"));

    // 2. User-constructed Map<string, any> with SSO short strings, long heap strings, and ints
    Map<string, any> m = new Map<string, any>();
    m.set("short", "hi");
    m.set("long", "a-much-longer-heap-allocated-map-string-value-for-sso-overflow");
    m.set("count", 42);
    if (m.has("short") && ("" + m.get("short")) != "hi") { return 14; }
    if (m.has("long") && ("" + m.get("long")) != "a-much-longer-heap-allocated-map-string-value-for-sso-overflow") {
        return 15;
    }
    if (m.has("count") && ("" + m.get("count")) != "42") { return 16; }

    // Ensure returned string survives map mutation/clear
    string saved = "" + m.get("short");
    m.clear();
    if (saved != "hi") { return 17; }

    println("ANY_STR_PARITY_OK");
    return 42;
}
"#;
    let (stdout, code) = run_differential(&tmp, "any_str_parity", src);
    assert_eq!(code, 42);
    assert!(stdout.contains("ada@syntraride.app\n"));
    assert!(stdout.contains("1500\n"));
    assert!(stdout.contains("ANY_STR_PARITY_OK\n"));
    let _ = fs::remove_dir_all(&tmp);
}
