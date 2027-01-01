//! # Syntra Frontend Semantic Analysis Engine
//!
//! Provides static semantics, bidirectional type checking, lexical symbol resolution,
//! and recursive multi-file package and dependency loading.

pub mod checker;
pub mod domains;
pub mod loader;
pub mod symbols;
pub mod types;

pub use checker::TypeChecker;
pub use domains::verify_strict_memory_domains;
pub use loader::{
    collect_package_roots_readonly, find_package_manifest, find_syntra_toml,
    git_dependency_cache_dir, item_name_and_visibility, read_package_manifest,
    resolve_git_dependency, resolve_git_dependency_with_progress, resolve_package_module_file,
    rewrite_items_with_renames, wrap_imported_module_items, ModuleLoader, PackageDependency,
    PackageManifest, SecurityConfig,
};
pub use symbols::*;
pub use types::Type;

use syntra_diagnostics::Diagnostic;
use syntra_syntax::ast::{ExternFuncDecl, Item, Program};

/// Collects all `extern "C"` declarations in a parsed program (including inside nested namespaces).
pub fn collect_extern_funcs(program: &Program) -> Vec<ExternFuncDecl> {
    fn collect_items(items: &[Item], prefix: Option<&str>, out: &mut Vec<ExternFuncDecl>) {
        for item in items {
            match item {
                Item::ExternFunc(ext) => {
                    let mut decl = ext.clone();
                    if let Some(ns) = prefix {
                        decl.name = format!("{ns}_{}", ext.name);
                    }
                    out.push(decl);
                }
                Item::Namespace(ns) => {
                    let next_prefix = match prefix {
                        Some(p) => format!("{p}_{}", ns.name),
                        None => ns.name.clone(),
                    };
                    collect_items(&ns.items, Some(&next_prefix), out);
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    collect_items(&program.items, None, &mut out);
    out
}

/// Validates the semantic correctness and static types of a parsed Syntra AST program.
///
/// # Arguments
/// * `program` - The parsed AST program root.
///
/// # Returns
/// * `Ok(())` - Program passed all static analysis checks.
/// * `Err(Vec<Diagnostic>)` - List of semantic diagnostics and type violation errors.
pub fn check(program: &Program) -> Result<(), Vec<Diagnostic>> {
    let mut checker = TypeChecker::new();
    checker.check_program(program)
}

/// Validates static types and, when `strict_domains` is true, enforces strict
/// compile-time memory-domain isolation and handle/arena lifecycle safety (`MEM-001..023`).
pub fn check_with_domains(program: &Program, strict_domains: bool) -> Result<(), Vec<Diagnostic>> {
    check(program)?;
    if strict_domains {
        verify_strict_memory_domains(program)?;
    }
    Ok(())
}

/// Type checks a Syntra AST program and produces the populated global symbol table.
///
/// # Arguments
/// * `program` - The parsed AST program root.
///
/// # Returns
/// * `Ok(SymbolTable)` - Global symbol table with classes, methods, and functions.
/// * `Err(Vec<Diagnostic>)` - List of semantic diagnostics if checking failed.
pub fn check_and_get_symbols(program: &Program) -> Result<SymbolTable, Vec<Diagnostic>> {
    let mut checker = TypeChecker::new();
    checker.check_program(program)?;
    Ok(checker.into_symbols())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_type_checking_valid_program() {
        let src = r#"
        class Hero {
            public string name;
            public int level;
            new(string name, int level) {
                this.name = name;
                this.level = level;
            }
        }

        func main(): int {
            Hero[] party = [new Hero("Aria", 10), new Hero("Finn", 12)];
            int total = 0;
            for (int i = 0; i < party.length; i = i + 1) {
                total = total + party[i].level;
            }
            return total;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("Parse error");
        if let Err(diags) = check(&prog) {
            for d in &diags {
                eprintln!("Type check diag: {d:?}");
            }
            panic!("Type check failed: {} errors", diags.len());
        }
    }

    #[test]
    fn test_type_checking_mismatch_fails() {
        let src = r#"
        func main(): int {
            int x = "not an int";
            return x;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("Parse error");
        assert!(check(&prog).is_err());
    }

    #[test]
    fn rejects_non_void_functions_with_reachable_fallthrough() {
        let source = r#"
            func empty(): int { }
            func one_sided(bool condition): int {
                if (condition) { return 1; }
            }
            func main(): int { return 0; }
        "#;
        let program = syntra_syntax::parse(source).expect("missing-return source should parse");
        let diagnostics = check(&program).expect_err("non-void fallthrough must be rejected");
        let missing_returns: Vec<_> = diagnostics
            .iter()
            .filter(|diagnostic| {
                diagnostic
                    .message
                    .contains("reach the end without returning")
            })
            .collect();
        assert_eq!(missing_returns.len(), 2);
    }

    #[test]
    fn accepts_non_void_functions_that_return_or_throw_on_every_path() {
        let source = r#"
            func choose(bool condition): int {
                if (condition) { return 1; }
                else { return 2; }
            }
            func fail(): int { throw new Error("failure"); }
            func guarded(bool condition): int {
                try {
                    if (condition) { return 3; }
                    throw new ValueError("failure");
                } catch (ValueError error) {
                    return 4;
                } catch (error) {
                    return 5;
                } finally {
                    int cleanup = 0;
                }
            }
            func main(): int { return choose(true); }
        "#;
        let program = syntra_syntax::parse(source).expect("complete-return source should parse");
        assert!(check(&program).is_ok());
    }

    #[test]
    fn enforces_private_field_and_method_visibility() {
        let source = r#"
            class SecretBox {
                private int secret;
                private func hidden(): int { return 7; }
                public func readInside(): int { return this.secret + this.hidden(); }
            }
            func main(): int {
                SecretBox box = new SecretBox();
                return box.secret + box.hidden();
            }
        "#;
        let program = syntra_syntax::parse(source).expect("visibility source should parse");
        let diagnostics =
            check(&program).expect_err("private members must not be externally visible");
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("Member 'secret'")
                && diagnostic.message.contains("is private")));
        assert!(diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("Member 'hidden'")
                && diagnostic.message.contains("is private")));
    }

    #[test]
    fn enforces_visibility_for_static_generic_and_derived_accesses() {
        let source = r#"
            class SecretBox {
                private int secret;
                private static func hiddenStatic(): int { return 9; }
                public func readInside(): int {
                    this.secret = 3;
                    return this.secret + SecretBox.hiddenStatic();
                }
            }
            class Box<T> {
                private T secret;
                private func hidden(): T { return this.secret; }
                public func readInside(): T { return this.secret; }
            }
            class Parent {
                private int secret;
            }
            class Child extends Parent {
                public func readParent(Parent other): int { return other.secret; }
            }
            func main(): int {
                SecretBox box = new SecretBox();
                box.secret = 4;
                int value = box.secret + box.hidden() + SecretBox.hiddenStatic();
                Box<int> genericBox = new Box<int>();
                genericBox.secret = value;
                value = value + genericBox.secret + genericBox.hidden();
                return value;
            }
        "#;
        let program = syntra_syntax::parse(source).expect("visibility source should parse");
        let errors = check(&program).expect_err("private access must be rejected in all forms");

        for member in ["secret", "hidden", "hiddenStatic"] {
            assert!(
                errors.iter().any(
                    |error| error.message.contains(&format!("Member '{member}'"))
                        && error.message.contains("is private")
                ),
                "expected a private-access diagnostic for {member}; got {errors:#?}"
            );
        }
    }

    #[test]
    fn array_methods_match_supported_signatures() {
        let valid_source = r#"
            class TypedBuffer<T> {
                public T[] items;
                public func append(T item): int { return this.items.push(item); }
            }
            func main(): int {
                int[] numbers = [1, 2];
                int first = numbers.get(0);
                int length = numbers.push(3);
                int count = numbers.length();
                bool empty = numbers.isEmpty();
                string[] words = ["safe", "fast"];
                words.push("checked");
                string joined = words.join(" ");
                return first + length + count + joined.length;
            }
        "#;
        let valid_program = syntra_syntax::parse(valid_source).expect("array source should parse");
        assert!(check(&valid_program).is_ok());

        let invalid_source = r#"
            class InvalidBuffer<T> {
                public T[] items;
                public func appendString(): int { return this.items.push("wrong"); }
                public func appendInt(): int { return this.items.push(1); }
            }
            func main(): int {
                int[] numbers = [1, 2];
                numbers.push("wrong element type");
                numbers.get(1.5);
                numbers.push();
                numbers.get(0, 1);
                numbers.length(0);
                string[] words = ["one"];
                words.join();
                return numbers.length();
            }
        "#;
        let invalid_program =
            syntra_syntax::parse(invalid_source).expect("array source should parse");
        let errors = check(&invalid_program).expect_err("invalid array method types must fail");
        assert!(errors
            .iter()
            .any(|error| error.message.contains("Array.push value type 'string'")));
        assert!(errors.iter().any(|error| error
            .message
            .contains("Array.push value type 'string'")
            && error.message.contains("element type 'T'")));
        assert!(errors.iter().any(
            |error| error.message.contains("Array.push value type 'int'")
                && error.message.contains("element type 'T'")
        ));
        assert!(errors
            .iter()
            .any(|error| error.message.contains("Array.get expects an int index")));
        assert!(errors
            .iter()
            .any(|error| error.message.contains("Array.push(val) expects 1 argument")));
        assert!(errors.iter().any(|error| error
            .message
            .contains("Array.get(index) expects 1 argument")));
        assert!(errors
            .iter()
            .any(|error| error.message.contains("Array.length() expects 0 arguments")));
        assert!(errors.iter().any(|error| error
            .message
            .contains("Array.join(separator) expects 1 argument")));
    }

    #[test]
    fn test_string_methods_type_check() {
        let src = r#"
        func main(): int {
            string s = "Syntra";
            int len = s.length;
            bool c = s.contains("eth");
            string upper = s.toUpper();
            string[] parts = s.split("e");
            string rejoined = parts.join("-");
            return len;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("Parse error");
        if let Err(diags) = check(&prog) {
            for d in &diags {
                eprintln!("Type check diag: {d:?}");
            }
            panic!("Type check failed: {} errors", diags.len());
        }
    }

    #[test]
    fn rejects_float_arguments_for_string_index_methods() {
        let src = r#"
        func main(): int {
            string text = "Syntra";
            string a = text.slice(0.5, 2);
            string b = text.substring(0, 2.5);
            string c = text.charAt(1.5);
            int d = text.charCodeAt(1.5);
            return d;
        }
        "#;
        let program = syntra_syntax::parse(src).expect("program should parse");
        let errors = check(&program).expect_err("string indices must be integers");
        for member in ["slice", "substring", "charAt", "charCodeAt"] {
            assert!(
                errors.iter().any(|error| error
                    .message
                    .contains(&format!("String.{member} expects an int index"))),
                "missing integer-index diagnostic for String.{member}: {errors:?}"
            );
        }
    }

    #[test]
    fn test_rejects_non_string_array_join_elements() {
        let src = r#"
        func main(): int {
            int[] numbers = [1, 2, 3];
            string joined = numbers.join(",");
            return joined.length;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("Parse error");
        let errors = check(&prog).expect_err("integer arrays cannot reach native string join");
        assert!(errors.iter().any(|error| error
            .message
            .contains("Array.join requires string elements")));
    }

    #[test]
    fn test_rejects_non_string_native_map_keys() {
        let src = r#"
        func main(): int {
            Map<int, string> values = new Map<int, string>();
            values.set(1, "value");
            string value = values.get(1);
            bool present = values.has(1);
            bool removed = values.remove(1);
            string indexed = values[1];
            return value.length;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("Parse error");
        let errors = check(&prog).expect_err("native map keys must be strings");
        assert!(errors
            .iter()
            .any(|error| error.message.contains("Map keys must have type string")));
        assert!(errors
            .iter()
            .any(|error| error.message.contains("Map.set requires a string key")));
        assert!(errors
            .iter()
            .any(|error| error.message.contains("Map.get requires a string key")));
        assert!(errors
            .iter()
            .any(|error| error.message.contains("Map.has requires a string key")));
        assert!(errors
            .iter()
            .any(|error| error.message.contains("Map.remove requires a string key")));
        assert!(errors
            .iter()
            .any(|error| error.message.contains("Map index key must be string")));
    }

    #[test]
    fn test_module_loader_resolves_imports() {
        let test_path = std::path::PathBuf::from("examples/multi_file_test.syn");
        if test_path.exists() {
            let mut loader = ModuleLoader::new();
            let prog = loader
                .load_program(&test_path)
                .expect("Failed to load program");
            assert!(check(&prog).is_ok());
        }
    }

    #[test]
    fn test_file_io_type_check() {
        let src = r#"
        func main(): int {
            string path = "/tmp/test.txt";
            bool w = File.writeText(path, "content");
            string s = File.readText(path);
            bool e = File.exists(path);
            int sz = File.size(path);
            string[] lines = File.readLines(path);
            bool d = File.delete(path);

            File f = new File("/tmp/oop.txt");
            bool fe = f.exists();
            bool fw = f.writeText("oop");
            string fr = f.readText();
            string fp = f.getPath();
            string fp2 = f.path;
            bool fd = f.delete();
            return sz;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("Parse error");
        if let Err(diags) = check(&prog) {
            for d in &diags {
                eprintln!("Type check diag: {d:?}");
            }
            panic!("Type check failed: {} errors", diags.len());
        }
    }

    #[test]
    fn test_system_and_error_handling_type_check() {
        let src = r#"
        class NotFoundError extends Error {
            public string resource;
            new(string resource) {
                super("Missing " + resource);
                this.name = "NotFoundError";
                this.code = "E_NOT_FOUND";
                this.resource = resource;
            }
        }

        func main(): int {
            string[] args = System.args();
            string env = System.getEnv("PATH");
            int now = System.timeMs();
            string user = "Syntra";
            string greeting = $"Hello {user}, time is {now}";

            try {
                throw new NotFoundError("rider").withCode("E_404");
            } catch (NotFoundError nf) {
                greeting = nf.resource + ":" + nf.message + nf.stack;
                StackFrame[] fs = nf.frames;
                if (fs.length() > 0) {
                    greeting = fs[0].file;
                }
            } catch (err) {
                greeting = err.toString();
                if (err.hasCause()) {
                    greeting = err.cause?.message ?? "";
                }
                throw;
            } finally {
                now = 0;
            }
            return now;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("Parse error");
        if let Err(diags) = check(&prog) {
            for d in &diags {
                eprintln!("Type check diag: {d:?}");
            }
            panic!("Type check failed: {} errors", diags.len());
        }
    }

    #[test]
    fn strict_error_type_rules_reject_invalid_throw_rethrow_and_catch() {
        // [ERR-001] throwing non-Error
        let bad_throw = syntra_syntax::parse("func main(): void { throw \"boom\"; }").unwrap();
        let diags = check(&bad_throw).expect_err("must reject string throw");
        assert!(diags.iter().any(|d| d.code == "ERR-001"));

        // [ERR-002] bare throw; outside catch
        let bad_rethrow = syntra_syntax::parse("func main(): void { throw; }").unwrap();
        let diags = check(&bad_rethrow).expect_err("must reject bare throw outside catch");
        assert!(diags.iter().any(|d| d.code == "ERR-002"));

        // [ERR-003] catch (string e)
        let bad_catch = syntra_syntax::parse(
            "func main(): void { try { throw new Error(\"x\"); } catch (string e) {} }",
        )
        .unwrap();
        let diags = check(&bad_catch).expect_err("must reject catch (string e)");
        assert!(diags.iter().any(|d| d.code == "ERR-003"));

        // [ERR-004] unreachable catch clause after broader Error catch
        let bad_order = syntra_syntax::parse(
            "func main(): void { try { throw new ValueError(\"x\"); } catch (Error e) {} catch (ValueError v) {} }",
        )
        .unwrap();
        let diags = check(&bad_order).expect_err("must reject unreachable catch");
        assert!(diags.iter().any(|d| d.code == "ERR-004"));
    }

    #[test]
    fn test_maps_and_json_and_lambdas_type_check() {
        let src = r#"
        class Box<T> {
            T value;
            constructor(T value) {
                this.value = value;
            }
            func get(): T {
                return this.value;
            }
        }

        func main(): int {
            Map<string, int> m = new Map<string, int>();
            m.set("apple", 100);
            m.set("banana", 200);
            int a = m.get("apple");
            bool h = m.has("banana");
            int sz = m.len();
            string[] k = m.keys();

            string jsonStr = "{\"id\": 1, \"name\": \"Syntra\"}";
            Map<string, any> parsed = Json.parse(jsonStr);
            string encoded = Json.stringify(m);

            int[] nums = [1, 2, 3, 4, 5];
            int[] doubled = nums.map((int x) => x * 2);
            int[] evens = nums.filter(x => x > 2);
            int sum = nums.reduce((int acc, int x) => acc + x, 0);

            Box<int> b = new Box<int>(42);
            int val = b.get();

            return val;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("Parse error");
        if let Err(diags) = check(&prog) {
            for d in &diags {
                eprintln!("Type check diag: {d:?}");
            }
            panic!("Type check failed: {} errors", diags.len());
        }
    }

    #[test]
    fn test_async_await_type_check_valid() {
        let src = r#"
        async fn get_count(): int {
            return 42;
        }

        async fn get_name(): string {
            return "Syntra";
        }

        fn main(): void {
            int c = await get_count();
            string n = await get_name();
            Task<int> t = get_count();
            int c2 = await t;
            int sum = await get_count() + 10;
        }
        "#;
        let prog = syntra_syntax::parse(src).expect("Parse error");
        assert!(
            check(&prog).is_ok(),
            "Valid async/await types must pass type check"
        );
    }

    #[test]
    fn test_async_await_type_mismatch_fails() {
        let src_assign_mismatch = r#"
        async fn get_count(): int {
            return 42;
        }

        fn main(): void {
            string s = await get_count();
        }
        "#;
        let prog1 = syntra_syntax::parse(src_assign_mismatch).expect("Parse error");
        assert!(
            check(&prog1).is_err(),
            "Assigning await int to string must fail type check"
        );

        let src_await_non_task = r#"
        fn main(): void {
            int x = await 42;
        }
        "#;
        let prog2 = syntra_syntax::parse(src_await_non_task).expect("Parse error");
        let res2 = check(&prog2);
        assert!(res2.is_err(), "Awaiting non-Task int must fail type check");
        let errs = res2.unwrap_err();
        assert!(errs
            .iter()
            .any(|d| d.message.contains("'await' expression expects a Task")));
    }

    #[test]
    fn test_http_response_set_header_type_check() {
        let repo_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut loader =
            loader::ModuleLoader::new().with_search_paths(vec![repo_root.join("stdlib")]);
        let http_example = repo_root.join("examples/http_server_test.syn");
        let prog = loader
            .load_program(&http_example)
            .expect("Load http_server_test.syn");
        let check_res = check(&prog);
        assert!(
            check_res.is_ok(),
            "http_server_test with setHeader should typecheck cleanly"
        );
    }

    #[test]
    fn test_type_assignability_soundness_rejects_unsound_coercions() {
        // 1. Class -> string implicit coercion rejected
        let src_class_to_str = r#"
        class User { public string name; }
        fn main(): void {
            User u = new User();
            string s = u;
        }
        "#;
        let prog1 = syntra_syntax::parse(src_class_to_str).expect("Parse error");
        assert!(
            check(&prog1).is_err(),
            "Implicit Class -> string coercion must fail type check"
        );

        // 2. Distinct GenericParam or GenericParam -> concrete int rejected
        let src_generic_mismatch = r#"
        class Pair<A, B> {
            public A first;
            constructor(A first) { this.first = first; }
            func getSecond(B alt): A {
                return alt;
            }
        }
        fn main(): void {
            Pair<int, string> p = new Pair<int, string>(1);
            Pair<string, int> q = p;
        }
        "#;
        let prog2 = syntra_syntax::parse(src_generic_mismatch).expect("Parse error");
        assert!(
            check(&prog2).is_err(),
            "Unbound GenericParam A = B must fail type check"
        );

        // 3. Raw generic erasure Box<int> -> Box -> Box<string> rejected
        let src_raw_erasure = r#"
        class Box<T> {
            public T val;
            constructor(T val) { this.val = val; }
        }
        fn main(): void {
            Box<int> bi = new Box<int>(42);
            Box raw = bi;
            Box<string> bs = raw;
        }
        "#;
        let prog3 = syntra_syntax::parse(src_raw_erasure).expect("Parse error");
        assert!(
            check(&prog3).is_err(),
            "Raw generic erasure on user class Box<T> must fail type check"
        );

        // 4. Empty array literal `[]` still assigns cleanly to `int[]` while mismatched arrays fail
        let src_array_ok = r#"
        fn main(): void {
            int[] empty = [];
            int[] nums = [1, 2, 3];
        }
        "#;
        let prog4 = syntra_syntax::parse(src_array_ok).expect("Parse error");
        assert!(
            check(&prog4).is_ok(),
            "Empty array literal should assign cleanly to typed array"
        );
    }
}
