use std::fs;
use std::path::PathBuf;

struct XorShift64(u64);

impl XorShift64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn gen_range(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            0
        } else {
            (self.next_u64() as usize) % upper
        }
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn load_seed_corpus() -> Vec<String> {
    let mut seeds = vec![
        String::new(),
        "func main(): int { return 0; }".to_string(),
        "class A { public int x; new(int x) { this.x = x; } func get(): int { return this.x; } }\nfunc main(): int { A a = new A(1); return a.get(); }".to_string(),
        "func main(): int { int[] xs = [1, 2, 3]; Map<string, string> m = new Map<string, string>(); m.set(\"k\", \"v\"); return xs.length() + m.len(); }".to_string(),
        "func main(): int { string s = \"a=${1 + 2} b=${true}\"; return s.length(); }".to_string(),
        "func main(): int { try { throw \"boom\"; } catch (string e) { return e.length(); } return 0; }".to_string(),
        "func f(int n): int { if (n <= 1) { return n; } return f(n - 1) + f(n - 2); } func main(): int { return f(5); }".to_string(),
    ];

    let root = repo_root();
    for dir in ["examples", "stdlib"] {
        let path = root.join(dir);
        if let Ok(entries) = fs::read_dir(path) {
            let mut paths: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|entry| entry.path()))
                .filter(|p| p.extension().is_some_and(|ext| ext == "syn"))
                .collect();
            paths.sort();
            for p in paths {
                if let Ok(text) = fs::read_to_string(&p) {
                    if !text.is_empty() && text.len() <= 16 * 1024 {
                        seeds.push(text);
                    }
                }
            }
        }
    }
    seeds
}

fn mutate_source(rng: &mut XorShift64, base: &str, seeds: &[String]) -> String {
    const TOKENS: &[&str] = &[
        "func ",
        "class ",
        "import ",
        "return ",
        "while (",
        "for (",
        "if (",
        "else ",
        "try {",
        "catch (string e) {",
        "finally {",
        "throw ",
        "new ",
        "Map<string, string>",
        "int[] ",
        "string ",
        "float ",
        "bool ",
        "void ",
        "async ",
        "await ",
        "${",
        "\"",
        "'",
        "//",
        "/*",
        "*/",
        "{",
        "}",
        "(",
        ")",
        "[",
        "]",
        "<",
        ">",
        ";",
        ":",
        ",",
        ".",
        "+",
        "-",
        "*",
        "/",
        "%",
        "<<",
        ">>",
        "&&",
        "||",
        "==",
        "!=",
        "9223372036854775807",
        "-9223372036854775808",
        "1e9999",
        "0xdeadbeef",
        "\"\\u{1F680}\"",
        "\0",
        "🚀",
    ];

    let mut chars: Vec<char> = base.chars().take(1024).collect();
    let ops = 1 + rng.gen_range(4);
    for _ in 0..ops {
        match rng.gen_range(7) {
            0 => {
                // Insert interesting token
                let pos = rng.gen_range(chars.len() + 1);
                let tok = TOKENS[rng.gen_range(TOKENS.len())];
                chars.splice(pos..pos, tok.chars());
            }
            1 if !chars.is_empty() => {
                // Delete slice
                let start = rng.gen_range(chars.len());
                let max_del = (chars.len() - start).min(24);
                let del = 1 + rng.gen_range(max_del);
                chars.drain(start..(start + del));
            }
            2 if !chars.is_empty() => {
                // Overwrite single char with ASCII/UTF-8 edge
                let pos = rng.gen_range(chars.len());
                let c = match rng.gen_range(5) {
                    0 => '"',
                    1 => '$',
                    2 => '{',
                    3 => '}',
                    _ => char::from_u32(32 + rng.gen_range(95) as u32).unwrap_or('x'),
                };
                chars[pos] = c;
            }
            3 if !seeds.is_empty() => {
                // Splice a random slice from another seed
                let other = &seeds[rng.gen_range(seeds.len())];
                let ochars: Vec<char> = other.chars().take(512).collect();
                if !ochars.is_empty() {
                    let s = rng.gen_range(ochars.len());
                    let take = 1 + rng.gen_range((ochars.len() - s).min(48));
                    let pos = rng.gen_range(chars.len() + 1);
                    chars.splice(pos..pos, ochars[s..(s + take)].iter().copied());
                }
            }
            4 => {
                // Deep delimiter nesting stress
                let depth = 4 + rng.gen_range(32);
                let (open, close) = match rng.gen_range(3) {
                    0 => ('(', ')'),
                    1 => ('[', ']'),
                    _ => ('{', '}'),
                };
                let mut nested = Vec::with_capacity(depth * 2 + 1);
                for _ in 0..depth {
                    nested.push(open);
                }
                nested.push('1');
                for _ in 0..depth {
                    nested.push(close);
                }
                let pos = rng.gen_range(chars.len() + 1);
                chars.splice(pos..pos, nested);
            }
            5 if chars.len() > 2 => {
                // Duplicate a chunk
                let start = rng.gen_range(chars.len());
                let len = 1 + rng.gen_range((chars.len() - start).min(32));
                let chunk: Vec<char> = chars[start..(start + len)].to_vec();
                let pos = rng.gen_range(chars.len() + 1);
                chars.splice(pos..pos, chunk);
            }
            _ => {
                // Random token sequence
                let count = 3 + rng.gen_range(20);
                chars.clear();
                for _ in 0..count {
                    chars.extend(TOKENS[rng.gen_range(TOKENS.len())].chars());
                }
            }
        }
        if chars.len() > 2048 {
            chars.truncate(2048);
        }
    }
    chars.into_iter().collect()
}

fn verify_sir_module(
    module: &syntra_sir::SirModule,
) -> Result<(), Vec<syntra_diagnostics::Diagnostic>> {
    let errs = syntra_sir::verify_module(module);
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs)
    }
}

fn exercise_full_pipeline(src: &str) {
    let Ok(program) = syntra_syntax::parse(src) else {
        return;
    };
    if syntra_frontend::check(&program).is_err() {
        return;
    }
    let Ok(mut sir) = syntra_sir::lower_and_verify(&program) else {
        return;
    };
    let pipeline = syntra_opt::OptimizationPipeline::default_pipeline();
    if pipeline.optimize(&mut sir).is_ok() {
        verify_sir_module(&sir).expect("SIR verification must succeed after optimization pipeline");
    }
    if let Ok(ir) = syntra_backend_cranelift::emit_module_llvm_ir(&sir) {
        assert!(
            !ir.contains(" add nsw ")
                && !ir.contains(" add nuw ")
                && !ir.contains("getelementptr inbounds"),
            "Emitted LLVM IR must remain UB-free"
        );
    }
}

#[test]
fn test_fuzz_compiler_pipeline_mutated_seeds_never_panic() {
    let iters: usize = std::env::var("SYNTRA_FUZZ_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1500);

    let seeds = load_seed_corpus();
    let mut rng = XorShift64(0x51A7_A002_2026_F00D);

    // Explicit adversarial parser/typechecker edge inputs
    let adversarial = [
        "",
        "\"unterminated",
        "\"${${${${${${${${${${1}}}}}}}}}}\"",
        "((((((((((((((((((((((((((((((((((((((((((((((((1))))))))))))))))))))))))))))))))))))))))))))))))",
        "func main(): int { int x = 9223372036854775807 + 1; return x << 65; }",
        "func main(): int { int x = 1 / 0; return x % 0; }",
        "class C extends C { public int x; }",
        "func a(): int { return b(); } func b(): int { return a(); }",
        "/* unterminated comment",
        "func f(int a, int a): int { return a; }",
    ];
    for case in adversarial {
        exercise_full_pipeline(case);
    }

    for i in 0..iters {
        let base = &seeds[i % seeds.len()];
        let mutated = mutate_source(&mut rng, base, &seeds);
        exercise_full_pipeline(&mutated);
    }
}

fn gen_int_expr(rng: &mut XorShift64, depth: usize, allow_acc: bool) -> String {
    if depth == 0 {
        return match rng.gen_range(6) {
            0 => "a".to_string(),
            1 => "b".to_string(),
            2 => (if allow_acc { "acc" } else { "a" }).to_string(),
            3 => format!("{}", rng.gen_range(100)),
            4 => "9223372036854775807".to_string(),
            _ => "(-17)".to_string(),
        };
    }
    let lhs = gen_int_expr(rng, depth - 1, allow_acc);
    let rhs = gen_int_expr(rng, depth - 1, allow_acc);
    let op = match rng.gen_range(9) {
        0 => "+",
        1 => "-",
        2 => "*",
        3 => "^",
        4 => "&",
        5 => "|",
        6 => "<<",
        7 => ">>",
        _ => {
            return format!("({lhs} / (({rhs} & 7) + 1))");
        }
    };
    format!("({lhs} {op} {rhs})")
}

#[test]
fn test_fuzz_compiler_structure_aware_valid_programs() {
    let count: usize = std::env::var("SYNTRA_FUZZ_VALID_ITERS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(250);
    let mut rng = XorShift64(0xC0DE_51A7_A777_0001);

    for i in 0..count {
        let e1 = gen_int_expr(&mut rng, 2, false);
        let e2 = gen_int_expr(&mut rng, 2, true);
        let e3 = gen_int_expr(&mut rng, 1, true);
        let use_try = (i & 1) == 0;
        let use_map = (i & 2) == 0;
        let use_arr = (i & 4) == 0;

        let mut body = String::new();
        body.push_str(&format!("    int acc = {e1};\n"));
        body.push_str(&format!("    float fv = 1.5 + ({}.0 * 0.25);\n", i % 11));
        body.push_str("    if (fv > 2.0) { acc = acc + 1; } else { acc = acc - 1; }\n");
        body.push_str("    int k = 0;\n");
        body.push_str(&format!("    while (k < {}) {{\n", 1 + (i % 5)));
        body.push_str(&format!("        acc = acc ^ {e2};\n"));
        body.push_str("        k = k + 1;\n");
        body.push_str("    }\n");
        if use_arr {
            body.push_str("    int[] arr = [1, 2, 3];\n");
            body.push_str(&format!("    arr.push({e3});\n"));
            body.push_str("    acc = acc + arr[0] + arr.length();\n");
        }
        if use_map {
            body.push_str("    Map<string, string> mp = new Map<string, string>();\n");
            body.push_str("    string s = \"v-\" + acc + \"-\" + b + \"-end\";\n");
            body.push_str("    mp.set(\"key\", s.slice(0, 4));\n");
            body.push_str("    if (mp.has(\"key\")) { acc = acc + mp.get(\"key\").length(); }\n");
        }
        if use_try {
            body.push_str("    try {\n");
            body.push_str("        if (a < 0) { throw new ValueError(\"neg\"); }\n");
            body.push_str("    } catch (ValueError err) {\n");
            body.push_str("        acc = acc + err.message.length();\n");
            body.push_str("    }\n");
        }
        body.push_str("    return acc;\n");

        let src = format!(
            "class Box{i} {{\n    public int val;\n    new(int v) {{ this.val = v; }}\n    func get(): int {{ return this.val; }}\n}}\n\nfunc helper(int a, int b): int {{\n{body}}}\n\nfunc main(): int {{\n    Box{i} bx = new Box{i}({i});\n    return helper(bx.get(), {});\n}}\n",
            (i as i64) - 50
        );

        let program = syntra_syntax::parse(&src).unwrap_or_else(|e| {
            panic!("Generated valid program #{i} failed to parse: {e:?}\n{src}")
        });
        syntra_frontend::check(&program).unwrap_or_else(|e| {
            panic!("Generated valid program #{i} failed typecheck: {e:?}\n{src}")
        });
        let mut sir = syntra_sir::lower_and_verify(&program).unwrap_or_else(|e| {
            panic!("Generated valid program #{i} failed SIR lowering/verify: {e:?}\n{src}")
        });
        let pipeline = syntra_opt::OptimizationPipeline::default_pipeline();
        pipeline.optimize(&mut sir).unwrap_or_else(|e| {
            panic!("Generated valid program #{i} failed opt pipeline: {e:?}\n{src}")
        });
        verify_sir_module(&sir).unwrap_or_else(|e| {
            panic!("Generated valid program #{i} failed post-opt SIR verify: {e:?}\n{src}")
        });
        let ir = syntra_backend_cranelift::emit_module_llvm_ir(&sir).unwrap_or_else(|e| {
            panic!("Generated valid program #{i} failed LLVM IR emission: {e:?}\n{src}")
        });
        assert!(
            !ir.contains(" add nsw ")
                && !ir.contains(" add nuw ")
                && !ir.contains("getelementptr inbounds"),
            "Generated valid program #{i} emitted UB-tainted LLVM IR"
        );
    }
}
