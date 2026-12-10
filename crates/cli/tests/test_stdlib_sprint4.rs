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
        "syntra_stdlib_sprint4_{label}_{}_{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn assert_interp_and_native_pass(src_path: &PathBuf) {
    let root = repo_root();

    let interp = Command::new(syn_bin())
        .arg("test")
        .arg(src_path)
        .current_dir(&root)
        .output()
        .expect("run syn test (interpreter)");
    assert!(
        interp.status.success(),
        "Interpreter test failed for {}:\nstdout:\n{}\nstderr:\n{}",
        src_path.display(),
        String::from_utf8_lossy(&interp.stdout),
        String::from_utf8_lossy(&interp.stderr)
    );

    let native = Command::new(syn_bin())
        .arg("test")
        .arg("--native")
        .arg(src_path)
        .current_dir(&root)
        .output()
        .expect("run syn test --native");
    assert!(
        native.status.success(),
        "Native test failed for {}:\nstdout:\n{}\nstderr:\n{}",
        src_path.display(),
        String::from_utf8_lossy(&native.stdout),
        String::from_utf8_lossy(&native.stderr)
    );
}

#[test]
fn stdlib_cli_parser_differential_parity() {
    let dir = temp_test_dir("cli");
    let src = dir.join("cli_test.syn");
    fs::write(
        &src,
        r##"
import cli;

func main(): int {
    string[] argv = [
        "--verbose",
        "--port=8080",
        "--host",
        "127.0.0.1",
        "-d",
        "-ab",
        "build",
        "--",
        "--not-a-flag",
        "final.syn"
    ];
    CliArgs args = CliArgs.parse(argv);

    if (args.hasFlag("verbose") == false) { return 1; }
    if (args.hasFlag("a") == false || args.hasFlag("b") == false) { return 2; }
    if (args.hasFlag("d") == false) { return 3; }
    if (args.hasOption("port") == false || args.getOption("port") != "8080") { return 4; }
    if (args.getOption("host") != "127.0.0.1") { return 5; }
    if (args.getOptionOr("missing", "fallback") != "fallback") { return 6; }

    if (args.positionalCount() != 3) { return 7; }
    if (args.positionalAt(0) != "build") { return 8; }
    if (args.positionalAt(1) != "--not-a-flag") { return 9; }
    if (args.positionalAt(2) != "final.syn") { return 10; }

    bool missingThrew = false;
    try {
        string bad = args.getOption("missing");
    } catch (e) {
        missingThrew = true;
    }
    if (missingThrew == false) { return 11; }

    return 0;
}
"##,
    )
    .expect("write cli_test.syn");

    assert_interp_and_native_pass(&src);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn stdlib_datetime_differential_parity() {
    let dir = temp_test_dir("datetime");
    let src = dir.join("datetime_test.syn");
    fs::write(
        &src,
        r##"
import datetime;

func main(): int {
    // 1. Epoch verification
    DateTime epoch = DateTime.fromUnixMs(0);
    if (epoch.toIso8601() != "1970-01-01T00:00:00Z") { return 1; }
    if (epoch.toUnixMs() != 0) { return 2; }

    // 2. Leap year rules
    if (DateTime.isLeapYear(2000) == false || DateTime.isLeapYear(2024) == false) { return 3; }
    if (DateTime.isLeapYear(1900) || DateTime.isLeapYear(2023)) { return 4; }
    if (DateTime.daysInMonth(2024, 2) != 29 || DateTime.daysInMonth(2023, 2) != 28) { return 5; }

    // 3. Round-trip parsing + timezone offset normalization
    DateTime dt = DateTime.parseIso8601("2026-12-09T23:30:45.125+01:00");
    if (dt.toIso8601() != "2026-12-09T22:30:45.125Z") { return 6; }
    DateTime roundTrip = DateTime.fromUnixMs(dt.toUnixMs());
    if (roundTrip.toIso8601() != "2026-12-09T22:30:45.125Z") { return 7; }

    // 4. Pre-1970 negative timestamp round-trip
    DateTime preEpoch = DateTime.fromYmdHms(1969, 12, 31, 23, 59, 59);
    if (preEpoch.toUnixMs() != -1000) { return 8; }
    DateTime preBack = DateTime.fromUnixMs(-1000);
    if (preBack.toIso8601() != "1969-12-31T23:59:59Z") { return 9; }

    // 5. Arithmetic and invalid date rejection
    DateTime tomorrow = dt.addDays(1).addHours(2);
    if (tomorrow.diffMs(dt) != 26 * 3600000) { return 10; }

    bool invalidThrew = false;
    try {
        DateTime bad = DateTime.parseIso8601("2023-02-29T00:00:00Z");
    } catch (e) {
        invalidThrew = true;
    }
    if (invalidThrew == false) { return 11; }

    DateTime now = DateTime.nowUtc();
    if (now.year < 2020) { return 12; }

    return 0;
}
"##,
    )
    .expect("write datetime_test.syn");

    assert_interp_and_native_pass(&src);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn stdlib_regex_differential_parity_and_redos_resistance() {
    let dir = temp_test_dir("regex");
    let src = dir.join("regex_test.syn");
    fs::write(
        &src,
        r##"
import regex;

func main(): int {
    // 1. Literals, quantifiers, character classes, alternation, grouping
    Regex itemRx = Regex.compile("(foo|bar)-[a-z]+-[0-9]+");
    RegexMatch m1 = itemRx.findFirst("prefix bar-baz-42 suffix");
    if (m1.matched == false || m1.text != "bar-baz-42" || m1.start != 7 || m1.end != 17) {
        return 1;
    }

    // 2. Anchors and escapes
    Regex fullId = Regex.compile("^user_\\w+\\d+$");
    if (fullId.isMatch("user_alice99") == false) { return 2; }
    if (fullId.isMatch("user_alice99!") || fullId.isMatch("xuser_alice99")) { return 3; }

    // 3. findAll + replaceAll
    Regex digits = Regex.compile("\\d+");
    RegexMatch[] nums = digits.findAll("a=12, b=345, c=6");
    if (nums.length() != 3 || nums[0].text != "12" || nums[1].text != "345" || nums[2].text != "6") {
        return 4;
    }
    string masked = digits.replaceAll("a=12, b=345", "#");
    if (masked != "a=#, b=#") { return 5; }

    // 4. Negated character class + dot
    Regex nonDigits = Regex.compile("[^0-9]+");
    if (nonDigits.findFirst("123abc456").text != "abc") { return 6; }

    // 5. Malformed pattern rejection
    bool invalidThrew = false;
    try {
        Regex bad = Regex.compile("(unclosed[abc");
    } catch (e) {
        invalidThrew = true;
    }
    if (invalidThrew == false) { return 7; }

    // 6. ReDoS resistance: catastrophic backtracking pattern on 80 'a's completes in linear time
    Regex redos = Regex.compile("^(a+)+b$");
    string attack = "";
    for (int i = 0; i < 80; i = i + 1) {
        attack = attack + "a";
    }
    int startMs = System.monotonicMs();
    bool attackMatched = redos.isMatch(attack);
    int elapsedMs = System.monotonicMs() - startMs;
    if (attackMatched) { return 8; }
    if (elapsedMs > 10000) { return 9; }

    return 0;
}
"##,
    )
    .expect("write regex_test.syn");

    assert_interp_and_native_pass(&src);
    let _ = fs::remove_dir_all(&dir);
}
