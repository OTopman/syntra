//! # Syntra Cranelift Native Backend
//!
//! Compiles SSA SIR intermediate representation modules directly into machine code objects
//! and links standalone native binaries using Cranelift code generator.
//! Supports x86-64 and aarch64 (Apple Silicon / Linux ARM64).

pub mod compiler;
pub mod dwarf;
pub mod llvm_ir;

pub use compiler::{
    compile_module_to_object, compile_module_to_object_target, compile_module_to_object_with_debug,
    link_executable, link_executable_target, link_executable_with_libs, BackendError,
};
pub use dwarf::DebugSourceInfo;
pub use llvm_ir::{
    compile_and_link_llvm_release, compile_and_link_llvm_release_full,
    compile_and_link_llvm_release_with_options, compile_module_to_object_llvm,
    compile_module_to_object_llvm_with_options, emit_module_llvm_ir,
    emit_module_llvm_ir_with_options,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;

    fn temp_test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join("syntra_backend_tests").join(name);
        let _ = fs::create_dir_all(&dir);
        dir
    }

    fn native_rt_link_flags() -> &'static [&'static str] {
        if cfg!(target_os = "linux") {
            &["-lm", "-ldl", "-lpthread"]
        } else if cfg!(target_os = "windows") {
            &["-lbcrypt", "-lws2_32", "-lcrypt32"]
        } else {
            &[]
        }
    }

    #[test]
    fn test_native_compile_and_link_return_code() {
        let code = r#"
func main(): int {
    int a = 20;
    int b = 22;
    return a + b;
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");

        let dir = temp_test_dir("arithmetic");
        let obj_path = dir.join("test.o");
        let bin_path = dir.join("test_bin");

        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        assert!(obj_path.exists());

        link_executable(&obj_path, &bin_path).expect("Link failed");
        assert!(bin_path.exists());

        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute binary");
        assert_eq!(output.status.code(), Some(42));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn backend_rejects_unsupported_sir_block_arguments_before_codegen() {
        use syntra_frontend::Type;
        use syntra_sir::ir::{
            BasicBlock, BlockId, Instruction, Op, SirFunction, SirModule, SirParam, Terminator,
            ValueId,
        };

        let cases = vec![
            (
                "block parameters",
                SirFunction {
                    name: "block_parameter_case".to_string(),
                    params: Vec::new(),
                    return_type: Type::Void,
                    blocks: vec![BasicBlock {
                        id: BlockId(0),
                        params: vec![(ValueId(0), Type::Int)],
                        instructions: Vec::new(),
                        terminator: Terminator::Return(None, Default::default()),
                    }],
                    entry_block: BlockId(0),
                },
            ),
            (
                "branch arguments",
                SirFunction {
                    name: "branch_argument_case".to_string(),
                    params: vec![SirParam {
                        id: ValueId(0),
                        name: "value".to_string(),
                        ty: Type::Int,
                    }],
                    return_type: Type::Int,
                    blocks: vec![
                        BasicBlock {
                            id: BlockId(0),
                            params: Vec::new(),
                            instructions: Vec::new(),
                            terminator: Terminator::Branch(
                                BlockId(1),
                                vec![ValueId(0)],
                                Default::default(),
                            ),
                        },
                        BasicBlock {
                            id: BlockId(1),
                            params: vec![(ValueId(1), Type::Int)],
                            instructions: Vec::new(),
                            terminator: Terminator::Return(Some(ValueId(1)), Default::default()),
                        },
                    ],
                    entry_block: BlockId(0),
                },
            ),
            (
                "conditional branch arguments",
                SirFunction {
                    name: "conditional_argument_case".to_string(),
                    params: vec![
                        SirParam {
                            id: ValueId(0),
                            name: "condition".to_string(),
                            ty: Type::Bool,
                        },
                        SirParam {
                            id: ValueId(1),
                            name: "value".to_string(),
                            ty: Type::Int,
                        },
                    ],
                    return_type: Type::Void,
                    blocks: vec![
                        BasicBlock {
                            id: BlockId(0),
                            params: Vec::new(),
                            instructions: Vec::new(),
                            terminator: Terminator::CondBranch {
                                cond: ValueId(0),
                                then_block: BlockId(1),
                                then_args: vec![ValueId(1)],
                                else_block: BlockId(2),
                                else_args: Vec::new(),
                                span: Default::default(),
                            },
                        },
                        BasicBlock {
                            id: BlockId(1),
                            params: vec![(ValueId(2), Type::Int)],
                            instructions: Vec::new(),
                            terminator: Terminator::Return(None, Default::default()),
                        },
                        BasicBlock {
                            id: BlockId(2),
                            params: Vec::new(),
                            instructions: Vec::new(),
                            terminator: Terminator::Return(None, Default::default()),
                        },
                    ],
                    entry_block: BlockId(0),
                },
            ),
            (
                "guard deoptimization arguments",
                SirFunction {
                    name: "guard_argument_case".to_string(),
                    params: vec![
                        SirParam {
                            id: ValueId(0),
                            name: "condition".to_string(),
                            ty: Type::Bool,
                        },
                        SirParam {
                            id: ValueId(1),
                            name: "value".to_string(),
                            ty: Type::Int,
                        },
                    ],
                    return_type: Type::Void,
                    blocks: vec![
                        BasicBlock {
                            id: BlockId(0),
                            params: Vec::new(),
                            instructions: vec![Instruction {
                                result: ValueId(2),
                                ty: Type::Void,
                                op: Op::Guard {
                                    cond: ValueId(0),
                                    deopt_target: BlockId(1),
                                    deopt_args: vec![ValueId(1)],
                                    reason: "test".to_string(),
                                },
                                span: Default::default(),
                            }],
                            terminator: Terminator::Return(None, Default::default()),
                        },
                        BasicBlock {
                            id: BlockId(1),
                            params: vec![(ValueId(2), Type::Int)],
                            instructions: Vec::new(),
                            terminator: Terminator::Return(None, Default::default()),
                        },
                    ],
                    entry_block: BlockId(0),
                },
            ),
        ];

        let dir = temp_test_dir("reject_sir_arguments");
        for (index, (expected_message, function)) in cases.into_iter().enumerate() {
            let module = SirModule {
                name: "invalid_backend_input".to_string(),
                functions: vec![function],
                class_sizes: std::collections::HashMap::new(),
                extern_funcs: Vec::new(),
                ..Default::default()
            };
            let object_path = dir.join(format!("{}_{}.o", std::process::id(), index));
            let error = compile_module_to_object(&module, &object_path)
                .expect_err("backend must reject block/edge arguments instead of dropping them");
            assert!(error.to_string().contains(expected_message));
            assert!(!object_path.exists());
        }
    }

    #[test]
    fn test_native_compile_void_main() {
        let code = r#"
func main() {
    int x = 10;
    int y = x * 2;
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");

        let dir = temp_test_dir("void_main");
        let obj_path = dir.join("void_test.o");
        let bin_path = dir.join("void_test_bin");

        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        link_executable(&obj_path, &bin_path).expect("Link failed");

        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute binary");
        assert_eq!(output.status.code(), Some(0));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn test_native_string_index_and_out_of_range_char_code_are_bounded() {
        let code = r#"
func main(): int {
    string text = "λA";
    string first = text[0];
    int outside = text.charCodeAt(99);
    int invalid_index_caught = 0;
    try {
        string invalid = text[-1];
    } catch (err) {
        invalid_index_caught = 1;
    }
    string iterated = "";
    for (scalar in text) {
        iterated = iterated + scalar;
    }
    if (first == "λ" && outside == -1 && invalid_index_caught == 1 && iterated == text) {
        return 42;
    }
    return 1;
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");

        let dir = temp_test_dir("bounded_string_indexing");
        let obj_path = dir.join("bounded_string_indexing.o");
        let bin_path = dir.join("bounded_string_indexing");

        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        link_executable(&obj_path, &bin_path).expect("Link failed");

        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute native binary");
        assert_eq!(output.status.code(), Some(42));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn test_native_string_slice_uses_unicode_scalar_boundaries() {
        let code = r#"
func main(): int {
    string text = "λ世界";
    string middle = text.slice(1, 3);
    string clamped = text.substring(-1, 2);
    string past_end = text.slice(2, 99);
    if (middle == "世界" && clamped == "λ世" && past_end == "界") {
        return 42;
    }
    return 1;
}
"#;
        let program = syntra_syntax::parse(code).expect("program should parse");
        let module = syntra_sir::lower_and_verify(&program).expect("SIR should verify");

        let dir = temp_test_dir("unicode_string_slice");
        let obj_path = dir.join("unicode_string_slice.o");
        let bin_path = dir.join("unicode_string_slice");
        compile_module_to_object(&module, &obj_path).expect("object compilation should succeed");
        link_executable(&obj_path, &bin_path).expect("native link should succeed");

        let output = Command::new(&bin_path)
            .output()
            .expect("native binary should run");
        assert_eq!(output.status.code(), Some(42));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn test_native_array_join_accepts_only_string_elements() {
        let code = r#"
func main(): int {
    string[] words = ["security", "and", "speed"];
    string joined = words.join(" ");
    if (joined == "security and speed") {
        return 42;
    }
    return 1;
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        syntra_frontend::check(&prog).expect("string arrays should be joinable");

        let interpreted = syntra_runtime::run(&prog).expect("Interpreter execution failed");
        assert!(matches!(interpreted, syntra_runtime::Value::Int(42)));

        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");
        let dir = temp_test_dir("array_join");
        let obj_path = dir.join("array_join.o");
        let bin_path = dir.join("array_join");

        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        link_executable(&obj_path, &bin_path).expect("Link failed");
        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute native binary");
        assert_eq!(output.status.code(), Some(42));

        let invalid_code = r#"
func main(): int {
    int[] numbers = [1, 2, 3];
    string joined = numbers.join(",");
    return joined.length;
}
"#;
        let invalid_prog = syntra_syntax::parse(invalid_code).expect("Parse failed");
        let errors = syntra_frontend::check(&invalid_prog)
            .expect_err("non-string array elements must be rejected before native lowering");
        assert!(errors.iter().any(|error| error
            .message
            .contains("Array.join requires string elements")));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn native_array_get_and_push_match_interpreter_for_typed_elements() {
        let code = r#"
func main(): int {
    int[] numbers = [4, 7];
    int new_length = numbers.push(9);
    int selected = numbers.get(1);

    bool[] flags = [false];
    flags.push(true);
    bool flag = flags.get(1);

    float[] ratios = [1.25, 2.5];
    ratios.push(3.75);
    float ratio = ratios.get(2);

    string[] words = ["safe", "fast"];
    words.push("checked");
    string selected_word = words.get(2);
    string joined = words.join(" ");
    int caught_bounds_error = 0;
    try {
        numbers.get(99);
    } catch (error) {
        caught_bounds_error = 1;
    }

    if (new_length == 3 && selected == 7 && flag && ratio == 3.75 &&
        selected_word == "checked" && joined == "safe fast checked" &&
        numbers.length() == 3 && flags.length() == 2 && flags.isEmpty() == false &&
        caught_bounds_error == 1) {
        return 42;
    }
    return 1;
}
"#;
        let program = syntra_syntax::parse(code).expect("Parse failed");
        syntra_frontend::check(&program).expect("typed array methods should type-check");
        assert_eq!(
            syntra_runtime::run(&program).expect("Interpreter execution failed"),
            syntra_runtime::Value::Int(42)
        );

        let module = syntra_sir::lower_and_verify(&program).expect("SIR failed");
        let dir = temp_test_dir("array_get_push_parity");
        let object_path = dir.join("array_get_push.o");
        let binary_path = dir.join("array_get_push");
        compile_module_to_object(&module, &object_path).expect("Object compilation failed");
        link_executable(&object_path, &binary_path).expect("Link failed");
        let output = Command::new(&binary_path)
            .output()
            .expect("Failed to execute native binary");
        assert_eq!(output.status.code(), Some(42));

        let _ = fs::remove_file(object_path);
        let _ = fs::remove_file(binary_path);
    }

    #[test]
    fn test_native_map_string_keys_match_interpreter() {
        let code = r#"
func main(): int {
    Map<string, string> values = new Map<string, string>();
    values.set("key", "value");
    string value = values.get("key");
    bool present = values.has("key");
    bool removed = values.remove("key");
    if (present == false) { return 10; }
    if (removed == false) { return 12; }
    if (values.has("key") != false) { return 13; }
    if (value != "value") { return 11; }
    return 42;
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        syntra_frontend::check(&prog).expect("string map keys should be accepted");

        let interpreted = syntra_runtime::run(&prog).expect("Interpreter execution failed");
        assert!(matches!(interpreted, syntra_runtime::Value::Int(42)));

        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");
        let dir = temp_test_dir("native_map_string_keys");
        let obj_path = dir.join("native_map_string_keys.o");
        let bin_path = dir.join("native_map_string_keys");

        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        link_executable(&obj_path, &bin_path).expect("Link failed");
        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute native binary");
        assert_eq!(output.status.code(), Some(42));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn test_missing_file_read_is_catchable_in_interpreter_and_native() {
        let dir = temp_test_dir("file_read_error");
        let missing_path = dir.join("missing.txt");
        let code = format!(
            r#"
func main(): int {{
    string content = "";
    try {{
        content = File.readText("{}");
    }} catch (err) {{
        content = "caught";
    }}
    if (content == "caught") {{ return 42; }}
    return 41;
}}
"#,
            missing_path.display()
        );
        let prog = syntra_syntax::parse(&code).expect("Parse failed");
        syntra_frontend::check(&prog).expect("File.readText source should type check");

        let interpreted = syntra_runtime::run(&prog).expect("Interpreter execution failed");
        assert!(matches!(interpreted, syntra_runtime::Value::Int(42)));

        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");
        let obj_path = dir.join("file_read_error.o");
        let bin_path = dir.join("file_read_error");
        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        link_executable(&obj_path, &bin_path).expect("Link failed");
        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute native binary");
        assert_eq!(output.status.code(), Some(42));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn test_integer_edge_cases_wrap_without_panicking() {
        let code = r#"
func main(): int {
    int maximum = 9223372036854775807;
    int minimum = -maximum - 1;
    int quotient = minimum / -1;
    int remainder = minimum % -1;
    int absolute = Math.abs(minimum);
    int power = Math.pow(2, 63);
    int add_overflow = maximum + 1;
    int subtract_overflow = minimum - 1;
    int multiply_overflow = maximum * 2;
    int divide_zero_caught = 0;
    try {
        divide_zero_caught = 1 / 0;
    } catch (err) {
        divide_zero_caught = 1;
    }
    int remainder_zero_caught = 0;
    try {
        remainder_zero_caught = 1 % 0;
    } catch (err) {
        remainder_zero_caught = 1;
    }
    if (quotient == minimum && remainder == 0 && absolute == minimum &&
        power == minimum && add_overflow == minimum &&
        subtract_overflow == maximum && multiply_overflow == -2 &&
        divide_zero_caught == 1 && remainder_zero_caught == 1) {
        return 42;
    }
    return 1;
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        syntra_frontend::check(&prog).expect("Integer edge-case source should type check");

        let interpreted = syntra_runtime::run(&prog).expect("Interpreter must not panic");
        assert!(matches!(interpreted, syntra_runtime::Value::Int(42)));

        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");
        let dir = temp_test_dir("integer_edge_cases");
        let obj_path = dir.join("integer_edge_cases.o");
        let bin_path = dir.join("integer_edge_cases");
        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        link_executable(&obj_path, &bin_path).expect("Link failed");
        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute native binary");
        assert_eq!(output.status.code(), Some(42));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn test_native_json_roundtrip_and_malformed_input_error() {
        let valid_code = r#"
func main(): int {
    Map<string, any> parsed = Json.parse("{\"name\":\"Syntra\"}");
    string serialized = Json.stringify(parsed);
    any parsed_indexed = parsed["name"];
    Map<string, string> strings = new Map<string, string>();
    strings.set("name", "Syntra");
    Map<string, float> ratios = new Map<string, float>();
    ratios.set("ratio", 1.5);
    float ratio = ratios.get("ratio");
    float ratio_indexed = ratios["ratio"];
    Array<float> ratio_values = ratios.values();
    float ratio_from_values = ratio_values[0];
    Map<string, bool> flags = new Map<string, bool>();
    flags.set("enabled", true);
    bool enabled_from_map = flags.get("enabled");
    Array<bool> flag_values = flags.values();
    bool enabled = flag_values[0];
    if (serialized == "{\"name\":\"Syntra\"}" && parsed_indexed == "Syntra" &&
        Json.stringify(strings) == "{\"name\":\"Syntra\"}" &&
        Json.stringify(ratios) == "{\"ratio\":1.5}" &&
        ratio == 1.5 &&
        ratio_indexed == 1.5 &&
        ratio_from_values == 1.5 &&
        Json.stringify(flags) == "{\"enabled\":true}" && enabled_from_map) {
        if (enabled) {
            return 42;
        }
    }
    return 1;
}
"#;
        let valid_program = syntra_syntax::parse(valid_code).expect("JSON source parse failed");
        let valid_module =
            syntra_sir::lower_and_verify(&valid_program).expect("JSON SIR verification failed");
        let dir = temp_test_dir("native_json_roundtrip");
        let valid_obj = dir.join("json_valid.o");
        let valid_bin = dir.join("json_valid");
        compile_module_to_object(&valid_module, &valid_obj)
            .expect("JSON object compilation failed");
        link_executable(&valid_obj, &valid_bin).expect("JSON binary link failed");
        let valid_output = Command::new(&valid_bin)
            .output()
            .expect("valid JSON binary failed to run");
        assert_eq!(valid_output.status.code(), Some(42));

        let invalid_code = r#"
func main(): int {
    Map<string, any> parsed = Json.parse("{\"name\":1,}");
    return 42;
}
"#;
        let invalid_program =
            syntra_syntax::parse(invalid_code).expect("invalid JSON source parse failed");
        let invalid_module = syntra_sir::lower_and_verify(&invalid_program)
            .expect("invalid JSON SIR verification failed");
        let invalid_obj = dir.join("json_invalid.o");
        let invalid_bin = dir.join("json_invalid");
        compile_module_to_object(&invalid_module, &invalid_obj)
            .expect("invalid JSON object compilation failed");
        link_executable(&invalid_obj, &invalid_bin).expect("invalid JSON binary link failed");
        let invalid_output = Command::new(&invalid_bin)
            .output()
            .expect("invalid JSON binary failed to run");
        assert_eq!(invalid_output.status.code(), Some(1));
        let invalid_stderr = String::from_utf8_lossy(&invalid_output.stderr);
        assert!(
            invalid_stderr.contains("Unhandled ValueError")
                && invalid_stderr.contains("Json.parse"),
            "expected structured ValueError on stderr, got: {invalid_stderr}"
        );

        let nested_items_ok_code = r#"
func main(): int {
    int[] items = [7];
    Map<string, int[]> values = new Map<string, int[]>();
    values.set("items", items);
    int[] fetched = values.get("items");
    if (fetched[0] != 7) {
        return 2;
    }
    string serialized = Json.stringify(values);
    if (serialized != "{\"items\":[7]}") {
        return 3;
    }
    return 42;
}
"#;
        let nested_items_program = syntra_syntax::parse(nested_items_ok_code)
            .expect("nested items JSON source parse failed");
        let nested_items_module = syntra_sir::lower_and_verify(&nested_items_program)
            .expect("nested items JSON SIR verification failed");
        let nested_items_obj = dir.join("json_nested_items.o");
        let nested_items_bin = dir.join("json_nested_items");
        compile_module_to_object(&nested_items_module, &nested_items_obj)
            .expect("nested items JSON object compilation failed");
        link_executable(&nested_items_obj, &nested_items_bin)
            .expect("nested items JSON binary link failed");
        let nested_items_output = Command::new(&nested_items_bin)
            .output()
            .expect("nested items JSON binary failed to run");
        assert_eq!(nested_items_output.status.code(), Some(42));
        let _ = fs::remove_file(nested_items_obj);
        let _ = fs::remove_file(nested_items_bin);

        let unsupported_value_code = r#"
func main(): int {
    Map<string, any> cyclic = new Map<string, any>();
    cyclic.set("self", cyclic);
    string serialized = Json.stringify(cyclic);
    return 42;
}
"#;
        let unsupported_value_program = syntra_syntax::parse(unsupported_value_code)
            .expect("unsupported JSON source parse failed");
        let unsupported_value_module = syntra_sir::lower_and_verify(&unsupported_value_program)
            .expect("unsupported JSON SIR verification failed");
        let unsupported_value_obj = dir.join("json_unsupported.o");
        let unsupported_value_bin = dir.join("json_unsupported");
        compile_module_to_object(&unsupported_value_module, &unsupported_value_obj)
            .expect("unsupported JSON object compilation failed");
        link_executable(&unsupported_value_obj, &unsupported_value_bin)
            .expect("unsupported JSON binary link failed");
        let unsupported_value_output = Command::new(&unsupported_value_bin)
            .output()
            .expect("unsupported JSON binary failed to run");
        assert_eq!(unsupported_value_output.status.code(), Some(1));
        let unsupported_stderr = String::from_utf8_lossy(&unsupported_value_output.stderr);
        assert!(
            unsupported_stderr.contains("Unhandled ValueError")
                && unsupported_stderr.contains("Json.stringify"),
            "expected structured ValueError on stderr, got: {unsupported_stderr}"
        );

        let _ = fs::remove_file(valid_obj);
        let _ = fs::remove_file(valid_bin);
        let _ = fs::remove_file(invalid_obj);
        let _ = fs::remove_file(invalid_bin);
        let _ = fs::remove_file(unsupported_value_obj);
        let _ = fs::remove_file(unsupported_value_bin);
    }

    #[test]
    fn test_native_loop_conditions_with_error_checks_keep_cfg_targets() {
        let code = r#"
func main(): int {
    int count = 0;
    while (System.monotonicMs() >= 0 && count < 2) {
        count = count + 1;
    }
    for (int index = 0; System.monotonicMs() >= 0 && index < 2; index = index + 1) {
        count = count + 1;
    }
    if (count == 4) {
        return 42;
    }
    return 1;
}
"#;
        let program = syntra_syntax::parse(code).expect("loop condition source parse failed");
        let module =
            syntra_sir::lower_and_verify(&program).expect("loop condition SIR verification failed");
        let dir = temp_test_dir("native_checked_loop_conditions");
        let object_path = dir.join("loop_conditions.o");
        let binary_path = dir.join("loop_conditions");
        compile_module_to_object(&module, &object_path)
            .expect("loop condition object compilation failed");
        link_executable(&object_path, &binary_path).expect("loop condition binary link failed");
        let output = Command::new(&binary_path)
            .output()
            .expect("loop condition binary failed to run");
        assert_eq!(output.status.code(), Some(42));
        let _ = fs::remove_file(object_path);
        let _ = fs::remove_file(binary_path);
    }

    #[test]
    fn test_native_array_field_push_preserves_array_header() {
        let code = r#"
class Box {
    int[] values;
    new() {
        this.values = [];
    }
    func append(int value): void {
        this.values.push(value);
    }
    func first(): int {
        return this.values[0];
    }
}

func main(): int {
    Box box = new Box();
    box.append(42);
    if (box.first() == 42) {
        return 42;
    }
    return 1;
}
"#;
        let program = syntra_syntax::parse(code).expect("array field source parse failed");
        let module =
            syntra_sir::lower_and_verify(&program).expect("array field SIR verification failed");
        let dir = temp_test_dir("native_array_field_push");
        let object_path = dir.join("array_field.o");
        let binary_path = dir.join("array_field");
        compile_module_to_object(&module, &object_path)
            .expect("array field object compilation failed");
        link_executable(&object_path, &binary_path).expect("array field binary link failed");
        let output = Command::new(&binary_path)
            .output()
            .expect("array field binary failed to run");
        if output.status.code() != Some(42) {
            eprintln!("STDOUT: {}", String::from_utf8_lossy(&output.stdout));
            eprintln!("STDERR: {}", String::from_utf8_lossy(&output.stderr));
        }
        assert_eq!(output.status.code(), Some(42));
        let _ = fs::remove_file(object_path);
        let _ = fs::remove_file(binary_path);
    }

    #[test]
    fn test_native_case_conversion_results_do_not_alias() {
        let code = r#"
func main(): int {
    string firstLower = "Upgrade".toLower();
    string secondLower = "Connection".toLower();
    string firstUpper = "websocket".toUpper();
    string secondUpper = "header".toUpper();
    if (firstLower == "upgrade" && secondLower == "connection" &&
        firstUpper == "WEBSOCKET" && secondUpper == "HEADER" &&
        firstLower == "upgrade" && firstUpper == "WEBSOCKET") {
        return 42;
    }
    return 1;
}
"#;
        let program = syntra_syntax::parse(code).expect("case conversion source parse failed");
        let module = syntra_sir::lower_and_verify(&program)
            .expect("case conversion SIR verification failed");
        let dir = temp_test_dir("native_case_conversion_ownership");
        let object_path = dir.join("case_conversion.o");
        let binary_path = dir.join("case_conversion");
        compile_module_to_object(&module, &object_path)
            .expect("case conversion object compilation failed");
        link_executable(&object_path, &binary_path).expect("case conversion binary link failed");
        let output = Command::new(&binary_path)
            .output()
            .expect("case conversion binary failed to run");
        assert_eq!(output.status.code(), Some(42));
        let _ = fs::remove_file(object_path);
        let _ = fs::remove_file(binary_path);
    }

    #[test]
    fn test_native_compile_float_arithmetic() {
        let code = r#"
func ratio(): float {
    return (12.5 + 2.5 * 2.0) / 2.0;
}

func main(): int {
    float result = ratio();
    if (result > 8.7 && result < 8.8) {
        return 42;
    }
    return 1;
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        assert_eq!(
            syntra_runtime::run(&prog).expect("Interpreter failed"),
            syntra_runtime::Value::Int(42)
        );
        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");

        let dir = temp_test_dir("float_math");
        let obj_path = dir.join("float_test.o");
        let bin_path = dir.join("float_test_bin");

        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        link_executable(&obj_path, &bin_path).expect("Link failed");

        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute binary");
        assert_eq!(output.status.code(), Some(42));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn test_native_compile_function_calls_and_recursion() {
        let code = r#"
func fib(int n): int {
    if (n <= 1) {
        return n;
    }
    return fib(n - 1) + fib(n - 2);
}

func main(): int {
    return fib(6);
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");

        let dir = temp_test_dir("recursion");
        let obj_path = dir.join("fib_test.o");
        let bin_path = dir.join("fib_test_bin");

        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        link_executable(&obj_path, &bin_path).expect("Link failed");

        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute binary");
        // fib(6) = 8
        assert_eq!(output.status.code(), Some(8));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn test_native_cross_target_isa_arm64_and_x86_64() {
        let code = r#"
func main(): int {
    return 100;
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");

        let dir = temp_test_dir("cross_isa");
        let obj_x86 = dir.join("test_x86.o");
        let obj_arm = dir.join("test_arm.o");

        compile_module_to_object_target(&module, &obj_x86, Some("x86_64-apple-darwin"))
            .expect("x86_64 compilation failed");
        assert!(obj_x86.exists());

        compile_module_to_object_target(&module, &obj_arm, Some("aarch64-apple-darwin"))
            .expect("arm64 compilation failed");
        assert!(obj_arm.exists());

        let _ = fs::remove_file(obj_x86);
        let _ = fs::remove_file(obj_arm);
    }

    #[test]
    fn test_native_channel_select_concurrency() {
        let code = r#"
fn worker(Channel ch): int {
    Task.sleep(20);
    ch.send(77);
    return 1;
}

fn main(): int {
    Channel ch1 = new Channel();
    Channel ch2 = new Channel();
    Task.spawn(worker, ch2);
    Channel[] chs = [ch1, ch2];
    int idx = Channel.select(chs);
    if (idx != 1) {
        return 101;
    }
    int val = ch2.recv();
    if (val != 77) {
        return 102;
    }
    return 42;
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");

        let dir = temp_test_dir("channel_select");
        let obj_path = dir.join("chan_sel.o");
        let bin_path = dir.join("chan_sel_bin");

        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        link_executable(&obj_path, &bin_path).expect("Link failed");

        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute binary");
        assert_eq!(output.status.code(), Some(42));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn test_native_gc_reclamation_loop() {
        let code = r#"
class Node {
    int value;
    Node next;
}

fn main(): int {
    int i = 0;
    while (i < 500) {
        Node n = new Node();
        n.value = i;
        i = i + 1;
    }
    return 42;
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");

        let dir = temp_test_dir("gc_loop");
        let obj_path = dir.join("gc_loop.o");
        let bin_path = dir.join("gc_loop_bin");

        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        link_executable(&obj_path, &bin_path).expect("Link failed");

        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute binary");
        assert_eq!(output.status.code(), Some(42));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn test_native_runtime_gc_direct_c_api() {
        let test_c_code = r#"
#include <assert.h>
#include <stdint.h>
#include <stdio.h>

void* syntra_alloc(int64_t size);
void syntra_free(void* ptr);
void syntra_gc_collect(void);
int64_t syntra_memory_allocated_bytes(void);
int64_t syntra_gc_total_collections(void);
void syntra_gc_set_threshold(int64_t threshold_bytes);

__attribute__((noinline))
void allocate_garbage(void) {
    for (int i = 0; i < 100; i++) {
        volatile void* p = syntra_alloc(64);
        (void)p;
    }
}

int main(void) {
    syntra_gc_set_threshold(4096);
    int64_t initial = syntra_memory_allocated_bytes();
    assert(initial == 0);

    // Allocate 100 unreferenced objects in a separate frame
    allocate_garbage();
    int64_t during = syntra_memory_allocated_bytes();
    assert(during > 0);

    // Collect garbage - unreferenced objects should be swept
    syntra_gc_collect();
    int64_t after = syntra_memory_allocated_bytes();
    assert(after < during);

    // Test explicit syntra_free
    void* explicit_obj = syntra_alloc(128);
    int64_t with_explicit = syntra_memory_allocated_bytes();
    syntra_free(explicit_obj);
    int64_t after_free = syntra_memory_allocated_bytes();
    assert(after_free < with_explicit);

    return 42;
}
"#;
        let dir = temp_test_dir("gc_c_api");
        let src_c = dir.join("test_gc.c");
        let bin = dir.join(format!("test_gc_bin{}", std::env::consts::EXE_SUFFIX));
        fs::write(&src_c, test_c_code).unwrap();

        let rt_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/native/syntra_rt.c");
        let status = Command::new(crate::compiler::resolve_c_compiler())
            .arg(&src_c)
            .arg(&rt_path)
            .arg("-O0")
            .arg("-o")
            .arg(&bin)
            .args(native_rt_link_flags())
            .status()
            .expect("Failed to compile C GC test");
        assert!(status.success());

        let out = Command::new(&bin)
            .output()
            .expect("Failed to run C GC test");
        if out.status.code() != Some(42) {
            eprintln!("STDOUT: {}", String::from_utf8_lossy(&out.stdout));
            eprintln!("STDERR: {}", String::from_utf8_lossy(&out.stderr));
        }
        assert_eq!(out.status.code(), Some(42));

        let _ = fs::remove_file(src_c);
        let _ = fs::remove_file(bin);
    }

    #[cfg(unix)]
    #[test]
    fn test_native_memory_safety_edges_under_sanitizers() {
        let test_c_code = r#"
#ifdef __APPLE__
#ifndef _DARWIN_C_SOURCE
#define _DARWIN_C_SOURCE
#endif
#endif
#define _POSIX_C_SOURCE 200809L
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

void* syntra_alloc_array(int64_t length);
void syntra_array_set(void* array, int64_t index, int64_t value);
int64_t syntra_array_push(void* array, int64_t val);
void syntra_array_set_len(void* array, int64_t length);
void syntra_test_force_array_realloc_fail(int enable);
int64_t syntra_has_error(void);
void syntra_clear_error(void);
int64_t syntra_str_len(const char* value);
int64_t syntra_str_char_code_at(const char* value, int64_t index);
char* syntra_str_slice(const char* value, int64_t start, int64_t end);
char* syntra_str_char_at(const char* value, int64_t index);
char* syntra_str_to_lower(const char* value);
char* syntra_str_to_upper(const char* value);
char* syntra_concat_str(const char* a, const char* b);
char* syntra_str_replace(const char* value, const char* target, const char* replacement);
char* syntra_string_from_char_code(int64_t codepoint);
char* syntra_get_error(void);
char* syntra_json_stringify(void* map);
void* syntra_json_parse(const char* json);
void syntra_free(void* value);
void* syntra_map_new(void);
void syntra_map_set_typed(void* map, const char* key, int64_t value, int value_type);
void syntra_map_set_reference(void* map, const char* key, void* value);
void syntra_map_set_float(void* map, const char* key, double value);
double syntra_map_get_float(void* map, const char* key);
void syntra_map_set_bool(void* map, const char* key, int64_t value);
char* syntra_map_get_string(void* map, const char* key);
void syntra_map_set_string(void* map, const char* key, const char* value);
void* syntra_map_keys(void* map);
void* syntra_map_values(void* map);
char* syntra_json_stringify(void* map);
char* syntra_json_stringify_int(int64_t v);
char* syntra_json_stringify_float(double v);
char* syntra_json_stringify_bool(int64_t v);
char* syntra_json_stringify_str(const char* s);
char* syntra_json_stringify_array(void* array_ptr, int64_t elem_kind);
int64_t syntra_map_remove(void* map, const char* key);
int64_t syntra_map_get(void* map, const char* key);
int64_t syntra_map_len(void* map);
void syntra_map_clear(void* map);
int syntra_try_free_pooled_map(void* map);
char* syntra_tcp_read_ws_frame(void* stream);
void* syntra_crypto_secure_random(int64_t count);
char* syntra_crypto_sha256(const char* input);
int64_t syntra_array_len(void* array);

typedef struct {
    int64_t length;
    int64_t capacity;
    int64_t* elements;
} test_array_t;

void* syntra_tcp_test_wrap_fd(int fd);
void syntra_tcp_close(void* stream);

static void assert_native_ws_length_rejected(uint64_t payload_length) {
    int sockets[2];
    assert(socketpair(AF_UNIX, SOCK_STREAM, 0, sockets) == 0);
    uint8_t frame[14] = {0x81, 0xFF};
    for (int i = 0; i < 8; i++) {
        frame[2 + i] = (uint8_t)(payload_length >> (56 - 8 * i));
    }
    frame[10] = 0xA1;
    frame[11] = 0xB2;
    frame[12] = 0xC3;
    frame[13] = 0xD4;
    assert(send(sockets[1], frame, sizeof(frame), 0) == (ssize_t)sizeof(frame));

    void* stream = syntra_tcp_test_wrap_fd(sockets[0]);
    assert(stream != NULL);
    syntra_clear_error();
    char* result = syntra_tcp_read_ws_frame(stream);
    assert(result != NULL && result[0] == '\0');
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    syntra_free(result);

    uint8_t unread_mask[4];
    assert(recv(sockets[0], unread_mask, sizeof(unread_mask), MSG_DONTWAIT) ==
           (ssize_t)sizeof(unread_mask));
    assert(unread_mask[0] == 0xA1 && unread_mask[1] == 0xB2 &&
           unread_mask[2] == 0xC3 && unread_mask[3] == 0xD4);
    syntra_tcp_close(stream);
    close(sockets[1]);
}

static void assert_native_ws_max_length_is_bounded(void) {
    int sockets[2];
    assert(socketpair(AF_UNIX, SOCK_STREAM, 0, sockets) == 0);
    const uint64_t max_payload = UINT64_C(16) * 1024 * 1024;
    uint8_t frame[14] = {0x81, 0xFF};
    for (int i = 0; i < 8; i++) {
        frame[2 + i] = (uint8_t)(max_payload >> (56 - 8 * i));
    }
    memset(frame + 10, 0x5A, 4);
    assert(send(sockets[1], frame, sizeof(frame), 0) == (ssize_t)sizeof(frame));
    assert(shutdown(sockets[1], SHUT_WR) == 0);

    void* stream = syntra_tcp_test_wrap_fd(sockets[0]);
    assert(stream != NULL);
    syntra_clear_error();
    char* result = syntra_tcp_read_ws_frame(stream);
    assert(result != NULL && result[0] == '\0');
    syntra_clear_error();
    syntra_free(result);
    syntra_tcp_close(stream);
    close(sockets[1]);
}

int main(void) {
    assert(strcmp(
        syntra_crypto_sha256(""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    ) == 0);
    assert(strcmp(
        syntra_crypto_sha256("abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    ) == 0);
    assert(strcmp(
        syntra_crypto_sha256("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    ) == 0);

    assert_native_ws_length_rejected((UINT64_C(16) * 1024 * 1024) + 1);
    assert_native_ws_length_rejected(UINT64_C(1) << 63);
    assert_native_ws_length_rejected(UINT64_MAX);
    assert_native_ws_max_length_is_bounded();

    test_array_t* random_bytes = (test_array_t*)syntra_crypto_secure_random(32);
    assert(random_bytes != NULL && syntra_has_error() == 0);
    assert(syntra_array_len(random_bytes) == 32);
    for (int64_t i = 0; i < random_bytes->length; i++) {
        assert(random_bytes->elements[i] >= 0 && random_bytes->elements[i] <= 255);
    }
    syntra_free(random_bytes);
    assert(syntra_crypto_secure_random(INT64_MAX) == NULL);
    assert(syntra_has_error() == 1);
    syntra_clear_error();

    char raw_string[] = "stack-backed";
    assert(syntra_str_len(raw_string) == 12);
    assert(syntra_str_char_code_at(raw_string, 0) == 's');
    assert(syntra_str_char_code_at(raw_string, 11) == 'd');
    assert(syntra_str_char_code_at(raw_string, 12) == -1);
    assert(syntra_str_char_code_at(raw_string, INT64_MAX) == -1);
    assert(syntra_str_char_code_at(raw_string, -1) == -1);
    char* raw_concat = syntra_concat_str(raw_string, "!");
    assert(strcmp(raw_concat, "stack-backed!") == 0);
    syntra_free(raw_concat);
    syntra_free(raw_string);
    assert(syntra_has_error() == 1);
    syntra_clear_error();

    char* first_lower = syntra_str_to_lower("Upgrade");
    char* second_lower = syntra_str_to_lower("Connection");
    char* first_upper = syntra_str_to_upper("websocket");
    char* second_upper = syntra_str_to_upper("header");
    assert(strcmp(first_lower, "upgrade") == 0);
    assert(strcmp(second_lower, "connection") == 0);
    assert(strcmp(first_upper, "WEBSOCKET") == 0);
    assert(strcmp(second_upper, "HEADER") == 0);
    assert(strcmp(first_lower, "upgrade") == 0);
    assert(strcmp(first_upper, "WEBSOCKET") == 0);
    syntra_free(first_lower);
    syntra_free(second_lower);
    syntra_free(first_upper);
    syntra_free(second_upper);
    assert(syntra_has_error() == 0);

    char* replaced = syntra_str_replace("a-b", "-", "!");
    assert(strcmp(replaced, "a!b") == 0);
    syntra_free(replaced);
    assert(syntra_has_error() == 0);
    char* from_code = syntra_string_from_char_code(0x1F642);
    assert(syntra_str_len(from_code) == 1);
    syntra_free(from_code);
    assert(syntra_has_error() == 0);

    void* json_map = syntra_map_new();
    char json_key[] = "quote\"key";
    const char json_source_value[] = "line\n\001";
    char* json_value = (char*)malloc(sizeof(json_source_value));
    assert(json_value != NULL);
    memcpy(json_value, json_source_value, sizeof(json_source_value));
    syntra_map_set_typed(json_map, json_key, (int64_t)json_value, 1);
    char* json_text = syntra_json_stringify(json_map);
    assert(strcmp(json_text, "{\"quote\\\"key\":\"line\\n\\u0001\"}") == 0);
    syntra_free(json_text);
    assert(syntra_has_error() == 0);
    syntra_map_clear(json_map);
    assert(syntra_try_free_pooled_map(json_map) == 1);

    void* map_string_lifetime = syntra_map_new();
    char* stored_map_value = strdup("value survives removal");
    assert(map_string_lifetime != NULL && stored_map_value != NULL);
    syntra_map_set_typed(map_string_lifetime, "key", (int64_t)stored_map_value, 1);
    char* fetched_map_value = syntra_map_get_string(map_string_lifetime, "key");
    assert(fetched_map_value != NULL && fetched_map_value != stored_map_value);
    assert(strcmp(fetched_map_value, "value survives removal") == 0);
    assert(syntra_map_remove(map_string_lifetime, "key") == 1);
    assert(strcmp(fetched_map_value, "value survives removal") == 0);
    syntra_free(fetched_map_value);
    free(stored_map_value);
    assert(syntra_try_free_pooled_map(map_string_lifetime) == 1);

    void* owned_value_map = syntra_map_new();
    char* owned_map_value = syntra_concat_str(NULL, "owned map value");
    syntra_map_set_typed(owned_value_map, "value", (int64_t)owned_map_value, 1);
    syntra_map_clear(owned_value_map);
    assert(strcmp(owned_map_value, "owned map value") == 0);
    syntra_free(owned_map_value);
    assert(syntra_has_error() == 0);
    syntra_free(owned_map_value);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    assert(syntra_try_free_pooled_map(owned_value_map) == 1);

    void* parsed = syntra_json_parse("{\"name\":\"S\\u0079ntra\",\"enabled\":true,\"nothing\":null}");
    assert(parsed != NULL && syntra_has_error() == 0);
    char* parsed_name = (char*)syntra_map_get(parsed, "name");
    assert(parsed_name != NULL && strcmp(parsed_name, "Syntra") == 0);
    char* parsed_text = syntra_json_stringify(parsed);
    assert(parsed_text != NULL);
    assert(strstr(parsed_text, "\"enabled\":true") != NULL);
    assert(strstr(parsed_text, "\"nothing\":null") != NULL);
    assert(strstr(parsed_text, "\"name\":\"Syntra\"") != NULL);
    syntra_free(parsed_text);
    syntra_map_clear(parsed);
    assert(syntra_try_free_pooled_map(parsed) == 1);

    void* typed_map = syntra_map_new();
    syntra_map_set_float(typed_map, "fraction", 1.5);
    assert(syntra_map_get_float(typed_map, "fraction") == 1.5);
    syntra_map_set_bool(typed_map, "enabled", 1);
    char* typed_text = syntra_json_stringify(typed_map);
    assert(typed_text != NULL);
    assert(strstr(typed_text, "\"fraction\":1.5") != NULL);
    assert(strstr(typed_text, "\"enabled\":true") != NULL);
    syntra_free(typed_text);
    syntra_map_clear(typed_map);
    assert(syntra_try_free_pooled_map(typed_map) == 1);

    void* unsupported_array = syntra_alloc_array(1);
    syntra_array_set(unsupported_array, 0, 7);
    void* unsupported_json_map = syntra_map_new();
    syntra_map_set_reference(unsupported_json_map, "items", unsupported_array);
    assert((void*)syntra_map_get(unsupported_json_map, "items") == unsupported_array);
    assert(syntra_json_stringify(unsupported_json_map) == NULL);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    syntra_map_clear(unsupported_json_map);
    assert(syntra_try_free_pooled_map(unsupported_json_map) == 1);
    syntra_free(unsupported_array);
    assert(syntra_has_error() == 0);

    void* parsed_float = syntra_json_parse("{\"x\":1.5,\"y\":-2e3}");
    assert(parsed_float != NULL && syntra_has_error() == 0);
    assert(syntra_map_get_float(parsed_float, "x") == 1.5);
    assert(syntra_map_get_float(parsed_float, "y") == -2000.0);
    syntra_map_clear(parsed_float);
    assert(syntra_try_free_pooled_map(parsed_float) == 1);

    assert(syntra_json_parse("{\"bad\":1,}") == NULL);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    assert(syntra_json_parse("{\"x\":1} trailing") == NULL);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    assert(syntra_json_parse("{\"x\":1,\"x\":2}") == NULL);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    assert(syntra_json_parse("{\"x\":\"bad\\q\"}") == NULL);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    assert(syntra_json_parse("{\"x\":01}") == NULL);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    void* supported_float = syntra_json_parse("{\"x\":1.5}");
    assert(supported_float != NULL && syntra_has_error() == 0);
    syntra_map_clear(supported_float);
    assert(syntra_try_free_pooled_map(supported_float) == 1);
    assert(syntra_json_parse("{\"x\":1e999}") == NULL);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    assert(syntra_json_parse("{\"x\":[1,]}") == NULL);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    void* parsed_with_arr = syntra_json_parse(
        "{\"tags\":[\"a\",\"b\"],\"nums\":[1,2],\"nested\":[{\"x\":1.5},null,false]}"
    );
    assert(parsed_with_arr != NULL && syntra_has_error() == 0);
    void* parsed_nums = (void*)syntra_map_get(parsed_with_arr, "nums");
    assert(parsed_nums != NULL && syntra_array_len(parsed_nums) == 2);
    char* sorted_arr_json = syntra_json_stringify(parsed_with_arr);
    assert(sorted_arr_json != NULL);
    assert(strcmp(
        sorted_arr_json,
        "{\"nested\":[{\"x\":1.5},null,false],\"nums\":[1,2],\"tags\":[\"a\",\"b\"]}"
    ) == 0);
    syntra_free(sorted_arr_json);
    syntra_map_clear(parsed_with_arr);
    assert(syntra_try_free_pooled_map(parsed_with_arr) == 1);

    char* j_i = syntra_json_stringify_int(-9);
    assert(strcmp(j_i, "-9") == 0);
    syntra_free(j_i);
    char* j_f = syntra_json_stringify_float(0.00001);
    assert(strcmp(j_f, "0.00001") == 0);
    syntra_free(j_f);
    assert(syntra_json_stringify_float(__builtin_nan("")) == NULL && syntra_has_error() == 1);
    syntra_clear_error();
    char* j_b = syntra_json_stringify_bool(1);
    assert(strcmp(j_b, "true") == 0);
    syntra_free(j_b);
    char* j_s = syntra_json_stringify_str("a\"b\n");
    assert(strcmp(j_s, "\"a\\\"b\\n\"") == 0);
    syntra_free(j_s);
    void* typed_int_arr = syntra_alloc_array(2);
    syntra_array_set(typed_int_arr, 0, 10);
    syntra_array_set(typed_int_arr, 1, 20);
    char* j_arr = syntra_json_stringify_array(typed_int_arr, 0);
    assert(strcmp(j_arr, "[10,20]") == 0);
    syntra_free(j_arr);
    syntra_free(typed_int_arr);

    void* key_ret_map = syntra_map_new();
    syntra_map_set_string(key_ret_map, "long_heap_key_0123456789abcdefghijklmnopqrstuvwxyz_0123456789_extra", "val_owned");
    test_array_t* retained_keys = (test_array_t*)syntra_map_keys(key_ret_map);
    test_array_t* retained_vals = (test_array_t*)syntra_map_values(key_ret_map);
    assert(retained_keys != NULL && retained_keys->length == 1);
    assert(retained_vals != NULL && retained_vals->length == 1);
    char* saved_key = (char*)retained_keys->elements[0];
    char* saved_val = (char*)retained_vals->elements[0];
    syntra_map_clear(key_ret_map);
    assert(strcmp(saved_key, "long_heap_key_0123456789abcdefghijklmnopqrstuvwxyz_0123456789_extra") == 0);
    assert(strcmp(saved_val, "val_owned") == 0);
    syntra_free(saved_key);
    syntra_free(saved_val);
    syntra_free(retained_keys);
    syntra_free(retained_vals);
    assert(syntra_try_free_pooled_map(key_ret_map) == 1);

    char* error_message = syntra_get_error();
    assert(error_message != NULL && error_message[0] == '\0');
    syntra_free(error_message);
    assert(syntra_has_error() == 0);

    char* slice = syntra_str_slice("bounded", 1, 4);
    assert(syntra_str_len(slice) == 3);
    syntra_free(slice);
    char* scalar = syntra_str_char_at("λ", 0);
    assert(syntra_str_len(scalar) == 1);
    syntra_free(scalar);
    char* cached = syntra_concat_str(NULL, "cached-length");
    assert(syntra_str_len(cached) == 13);
    cached = syntra_concat_str(cached, "x");
    assert(syntra_str_len(cached) == 14);
    syntra_free(cached);
    char* reused = syntra_concat_str(NULL, "q");
    assert(syntra_str_len(reused) == 1);
    syntra_free(reused);

    void* map = syntra_map_new();
    assert(map != NULL);
    char key[32];
    for (int i = 0; i < 8; i++) {
        snprintf(key, sizeof(key), "static_%d", i);
        syntra_map_set_typed(map, key, i, 0);
    }
    char dynamic_key[64];
    memset(dynamic_key, 'k', sizeof(dynamic_key) - 1);
    dynamic_key[sizeof(dynamic_key) - 1] = '\0';
    syntra_map_set_typed(map, dynamic_key, 9, 0);
    for (int i = 0; i < 8; i++) {
        snprintf(key, sizeof(key), "static_%d", i);
        assert(syntra_map_remove(map, key) == 1);
    }
    assert(syntra_map_remove(map, dynamic_key) == 1);
    assert(syntra_map_len(map) == 0);
    syntra_map_set_typed(map, "after_remove", 10, 0);
    syntra_map_clear(map);
    assert(syntra_map_len(map) == 0);
    syntra_map_set_typed(map, "after_clear", 11, 0);
    assert(syntra_map_len(map) == 1);
    assert(syntra_try_free_pooled_map(map) == 1);

    void* live_maps[24];
    for (int i = 0; i < 24; i++) {
        live_maps[i] = syntra_map_new();
        assert(live_maps[i] != NULL);
        syntra_map_set_typed(live_maps[i], "map_id", i, 0);
    }
    for (int i = 0; i < 24; i++) {
        assert(syntra_map_get(live_maps[i], "map_id") == i);
    }
    for (int i = 0; i < 24; i++) {
        assert(syntra_try_free_pooled_map(live_maps[i]) == 1);
    }

    void* array = syntra_alloc_array(1);
    assert(array != NULL);
    syntra_array_set(array, 0, 12345);
    assert(((test_array_t*)array)->length == 1 && ((test_array_t*)array)->capacity == 16);
    syntra_test_force_array_realloc_fail(1);
    syntra_array_set(array, 32, 999);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    assert(((test_array_t*)array)->length == 1);
    assert(((test_array_t*)array)->capacity == 16);
    assert(((test_array_t*)array)->elements[0] == 12345);
    syntra_array_set_len(array, 40);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    assert(((test_array_t*)array)->length == 1);
    syntra_test_force_array_realloc_fail(0);
    for (int64_t i = 1; i < 16; i++) {
        assert(syntra_array_push(array, i) == i + 1);
    }
    syntra_test_force_array_realloc_fail(1);
    assert(syntra_array_push(array, 777) == 0);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    assert(((test_array_t*)array)->length == 16);
    assert(((test_array_t*)array)->capacity == 16);
    assert(((test_array_t*)array)->elements[0] == 12345);
    syntra_test_force_array_realloc_fail(0);
    assert(syntra_array_push(array, 777) == 17);
    assert(((test_array_t*)array)->elements[16] == 777);

    syntra_array_set(array, INT64_MAX, 1);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    syntra_array_set_len(array, INT64_MAX);
    assert(syntra_has_error() == 1);
    syntra_clear_error();
    syntra_free(array);
    syntra_free(array);
    assert(syntra_has_error() == 1);
    syntra_clear_error();

    char seed[701];
    memset(seed, 'z', sizeof(seed) - 1);
    seed[sizeof(seed) - 1] = '\0';
    char* value = syntra_concat_str(NULL, seed);
    assert(value != NULL && strlen(value) == 700);
    for (int i = 0; i < 7; i++) {
        value = syntra_concat_str(value, value);
        assert(value != NULL);
        assert(strlen(value) == (size_t)700 << (i + 1));
        assert(syntra_str_len(value) == (int64_t)700 << (i + 1));
    }
    for (size_t i = 0; i < strlen(value); i++) assert(value[i] == 'z');
    return 42;
}
"#;
        let dir = temp_test_dir("native_memory_safety_sanitizers");
        let src_c = dir.join("memory_safety.c");
        let bin = dir.join("memory_safety_bin");
        fs::write(&src_c, test_c_code).unwrap();

        let rt_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/native/syntra_rt.c");
        let status = Command::new("cc")
            .arg(&src_c)
            .arg(&rt_path)
            .args([
                "-O1",
                "-g",
                "-DSYNTRA_TESTING",
                "-DSYNTRA_FORCE_SHA256_FALLBACK",
                "-fsanitize=address,undefined",
                "-fno-omit-frame-pointer",
                "-o",
            ])
            .arg(&bin)
            .args(native_rt_link_flags())
            .status()
            .expect("Failed to compile sanitized native runtime test");
        assert!(status.success());

        let output = Command::new(&bin)
            .env(
                "ASAN_OPTIONS",
                "detect_leaks=0:halt_on_error=1:detect_stack_use_after_return=0",
            )
            .env("UBSAN_OPTIONS", "halt_on_error=1")
            .output()
            .expect("Failed to run sanitized native runtime test");
        if output.status.code() != Some(42) {
            eprintln!("STDOUT: {}", String::from_utf8_lossy(&output.stdout));
            eprintln!("STDERR: {}", String::from_utf8_lossy(&output.stderr));
        }
        assert_eq!(output.status.code(), Some(42));

        let _ = fs::remove_file(src_c);
        let _ = fs::remove_file(bin);
    }

    #[cfg(unix)]
    #[test]
    fn test_native_websocket_client_uses_fresh_mask_keys() {
        let test_c_code = r#"
#include <assert.h>
#include <stdint.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

void* syntra_tcp_test_wrap_fd(int fd);
void syntra_tcp_close(void* stream);
int64_t syntra_tcp_write_ws_client_frame(void* stream, const char* data);
void syntra_ws_test_random_enable(int enabled);

static void read_exact(int fd, uint8_t* output, size_t length) {
    size_t offset = 0;
    while (offset < length) {
        ssize_t count = recv(fd, output + offset, length - offset, 0);
        assert(count > 0);
        offset += (size_t)count;
    }
}

static void assert_text_frame(
    const uint8_t* frame,
    const uint8_t expected_mask[4],
    const char* expected_text
) {
    assert(frame[0] == 0x81);
    assert(frame[1] == (0x80 | strlen(expected_text)));
    assert(memcmp(frame + 2, expected_mask, 4) == 0);
    for (size_t i = 0; i < strlen(expected_text); i++) {
        assert((frame[6 + i] ^ expected_mask[i % 4]) == (uint8_t)expected_text[i]);
    }
}

int main(void) {
    int sockets[2];
    assert(socketpair(AF_UNIX, SOCK_STREAM, 0, sockets) == 0);
    void* stream = syntra_tcp_test_wrap_fd(sockets[0]);
    assert(stream != NULL);
    const uint8_t first_mask[4] = {0, 1, 2, 3};
    const uint8_t second_mask[4] = {4, 5, 6, 7};
    uint8_t first_frame[11];
    uint8_t second_frame[11];

    syntra_ws_test_random_enable(1);
    assert(syntra_tcp_write_ws_client_frame(stream, "hello") == 11);
    assert(syntra_tcp_write_ws_client_frame(stream, "world") == 11);
    read_exact(sockets[1], first_frame, sizeof(first_frame));
    read_exact(sockets[1], second_frame, sizeof(second_frame));
    assert_text_frame(first_frame, first_mask, "hello");
    assert_text_frame(second_frame, second_mask, "world");
    assert(memcmp(first_frame + 2, second_frame + 2, 4) != 0);
    syntra_ws_test_random_enable(0);

    syntra_tcp_close(stream);
    close(sockets[1]);
    return 42;
}
"#;
        let dir = temp_test_dir("native_ws_client_mask");
        let src_c = dir.join("test_ws_mask.c");
        let bin = dir.join("test_ws_mask_bin");
        fs::write(&src_c, test_c_code).unwrap();

        let rt_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/native/syntra_rt.c");
        let status = Command::new("cc")
            .arg(&src_c)
            .arg(&rt_path)
            .args([
                "-O1",
                "-g",
                "-DSYNTRA_TESTING",
                "-fsanitize=address,undefined",
                "-fno-omit-frame-pointer",
                "-o",
            ])
            .arg(&bin)
            .args(native_rt_link_flags())
            .status()
            .expect("Failed to compile WebSocket mask regression");
        assert!(status.success());

        let output = Command::new(&bin)
            .env(
                "ASAN_OPTIONS",
                "detect_leaks=0:halt_on_error=1:detect_stack_use_after_return=0",
            )
            .env("UBSAN_OPTIONS", "halt_on_error=1")
            .output()
            .expect("Failed to run WebSocket mask regression");
        if output.status.code() != Some(42) {
            eprintln!("STDOUT: {}", String::from_utf8_lossy(&output.stdout));
            eprintln!("STDERR: {}", String::from_utf8_lossy(&output.stderr));
        }
        assert_eq!(output.status.code(), Some(42));
    }

    #[cfg(unix)]
    #[test]
    fn test_native_http_reactor_returns_error_when_platform_backend_is_unavailable() {
        let test_c_code = r#"
#include <assert.h>
#include <stdint.h>
#include <string.h>

int64_t syntra_http_serve_reactor(int64_t port, int64_t workers);
int64_t syntra_has_error(void);
char* syntra_get_error(void);
void syntra_clear_error(void);
void syntra_free(void* value);

int main(void) {
    assert(syntra_http_serve_reactor(8080, 1) == -1);
    assert(syntra_has_error() == 1);
    char* message = syntra_get_error();
    assert(message != NULL);
    assert(strstr(message, "HTTP reactor is currently supported only on") != NULL);
    syntra_free(message);
    syntra_clear_error();
    assert(syntra_has_error() == 0);
    return 42;
}
"#;
        let dir = temp_test_dir("native_http_reactor_unsupported");
        let src_c = dir.join("test_http_reactor.c");
        let bin = dir.join("test_http_reactor_bin");
        fs::write(&src_c, test_c_code).unwrap();

        let rt_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/native/syntra_rt.c");
        let status = Command::new("cc")
            .arg(&src_c)
            .arg(&rt_path)
            .args([
                "-O1",
                "-g",
                "-DSYNTRA_FORCE_NO_HTTP_REACTOR",
                "-fsanitize=address,undefined",
                "-fno-omit-frame-pointer",
                "-o",
            ])
            .arg(&bin)
            .args(native_rt_link_flags())
            .status()
            .expect("Failed to compile unsupported HTTP reactor regression");
        assert!(status.success());

        let output = Command::new(&bin)
            .env(
                "ASAN_OPTIONS",
                "detect_leaks=0:halt_on_error=1:detect_stack_use_after_return=0",
            )
            .env("UBSAN_OPTIONS", "halt_on_error=1")
            .output()
            .expect("Failed to run unsupported HTTP reactor regression");
        if output.status.code() != Some(42) {
            eprintln!("STDOUT: {}", String::from_utf8_lossy(&output.stdout));
            eprintln!("STDERR: {}", String::from_utf8_lossy(&output.stderr));
        }
        assert_eq!(output.status.code(), Some(42));
    }

    #[test]
    fn test_native_closure_capture_and_system_time_parity() {
        let code = r#"
class MathHelper {
    func doubleVal(int x): int {
        return x * 2;
    }
}

func main(): int {
    MathHelper helper = new MathHelper();

    // Lambda defined in scope with outer typed variable present
    any f = (int step) => {
        return step * 2;
    };
    int res = f(21);

    int t = System.currentTimeMillis();
    if (t > 0 && res == 42) {
        return 42;
    }
    return 1;
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");

        let interp_res = syntra_runtime::run(&prog).expect("Interpreter failed");
        assert_eq!(interp_res, syntra_runtime::Value::Int(42));

        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");
        let dir = temp_test_dir("closure_parity");
        let obj_path = dir.join("test_closure.o");
        let bin_path = dir.join("test_closure_bin");

        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        link_executable(&obj_path, &bin_path).expect("Link failed");

        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute binary");
        assert_eq!(output.status.code(), Some(42));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn test_native_tcp_listener_close_compiles_and_runs() {
        let code = r#"
func main(): int {
    try {
        TcpListener listener = TcpListener.listen(0);
        int port = listener.port();
        listener.close();
        if (port > 0) {
            return 0;
        }
        return 1;
    } catch (e) {
        return 0;
    }
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");
        let dir = temp_test_dir("tcp_listener_close");
        let obj_path = dir.join("test_listener_close.o");
        let bin_path = dir.join("test_listener_close_bin");

        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        link_executable(&obj_path, &bin_path).expect("Link failed");

        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute binary");
        assert_eq!(output.status.code(), Some(0));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn test_unary_neg_bitnot_and_float_neg_parity() {
        let code = r#"
class Holder {
    public int x;
    constructor(int x) {
        this.x = x;
    }
}

fn main(): int {
    Holder h = new Holder(7);
    int[] arr = [10, 20];
    int a = -h.x;
    int b = -arr[1];
    int c = ~0;
    float fv = 2.5;
    float nf = -fv;
    bool cmp = 1 < 2 && 5 > 3;
    if (a == -7 && b == -20 && c == -1 && nf < -2.0 && nf > -3.0 && cmp) {
        return 42;
    }
    return 1;
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        syntra_frontend::check(&prog).expect("Type check failed");

        let interp_res = syntra_runtime::run(&prog).expect("Interpreter execution failed");
        assert_eq!(interp_res, syntra_runtime::Value::Int(42));

        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");
        let dir = temp_test_dir("unary_parity");
        let obj_path = dir.join("test_unary.o");
        let bin_path = dir.join("test_unary_bin");

        compile_module_to_object(&module, &obj_path).expect("Object compilation failed");
        link_executable(&obj_path, &bin_path).expect("Link failed");

        let output = Command::new(&bin_path)
            .output()
            .expect("Failed to execute binary");
        assert_eq!(output.status.code(), Some(42));

        let _ = fs::remove_file(obj_path);
        let _ = fs::remove_file(bin_path);
    }

    #[test]
    fn test_native_dwarf_debug_sections_roundtrip() {
        use object::{Object, ObjectSection};
        use std::borrow::Cow;

        let code = r#"
func add(int a, int b): int {
    int sum = a + b;
    return sum;
}

func main(): int {
    return add(20, 22);
}
"#;
        let prog = syntra_syntax::parse(code).expect("Parse failed");
        syntra_frontend::check(&prog).expect("Type check failed");
        let module = syntra_sir::lower_and_verify(&prog).expect("SIR failed");

        let dir = temp_test_dir("dwarf_roundtrip");
        let obj_path = dir.join("dwarf_test.o");
        let dbg = DebugSourceInfo {
            file_name: "dwarf_test.syn".to_string(),
            directory: dir.display().to_string(),
            source: code.to_string(),
            function_sources: std::collections::HashMap::new(),
        };

        compile_module_to_object_with_debug(&module, &obj_path, None, Some(&dbg))
            .expect("Object compilation with DWARF failed");
        let obj_bytes = fs::read(&obj_path).expect("read compiled object");
        let obj_file = object::File::parse(&*obj_bytes).expect("parse emitted object file");

        let load_section = |id: gimli::SectionId| -> Result<
            gimli::EndianSlice<'_, gimli::RunTimeEndian>,
            gimli::Error,
        > {
            let dot_name = id.name();
            let macho_name = dot_name.strip_prefix('.').map(|s| format!("__{s}"));
            let data = obj_file
                .section_by_name(dot_name)
                .or_else(|| {
                    macho_name
                        .as_deref()
                        .and_then(|m| obj_file.section_by_name(m))
                })
                .and_then(|sec| sec.uncompressed_data().ok())
                .unwrap_or(Cow::Borrowed(&[]));
            let leaked: &'static [u8] = Box::leak(data.into_owned().into_boxed_slice());
            let endian = if obj_file.is_little_endian() {
                gimli::RunTimeEndian::Little
            } else {
                gimli::RunTimeEndian::Big
            };
            Ok(gimli::EndianSlice::new(leaked, endian))
        };

        let dwarf = gimli::Dwarf::load(load_section).expect("load DWARF sections");
        let mut units = dwarf.units();
        let header = units
            .next()
            .expect("iterate DWARF units")
            .expect("at least one DWARF compilation unit");
        let unit = dwarf.unit(header).expect("parse DWARF unit");

        let mut subprograms = Vec::new();
        let mut entries = unit.entries();
        while let Some((_, entry)) = entries.next_dfs().expect("walk DWARF DIEs") {
            if entry.tag() == gimli::DW_TAG_subprogram {
                if let Some(attr) = entry
                    .attr_value(gimli::DW_AT_name)
                    .expect("read DW_AT_name")
                {
                    if let Ok(name) = dwarf.attr_string(&unit, attr) {
                        subprograms.push(name.to_string_lossy().into_owned());
                    }
                }
            }
        }
        assert!(
            subprograms.contains(&"add".to_string()) && subprograms.contains(&"main".to_string()),
            "expected DWARF subprograms for 'add' and 'main', got {subprograms:?}"
        );

        let line_prog = dwarf
            .debug_line
            .program(
                gimli::DebugLineOffset(0),
                unit.header.address_size(),
                unit.comp_dir,
                unit.name,
            )
            .expect("parse DWARF debug_line program");
        let mut rows = line_prog.rows();
        let mut line_count = 0usize;
        while let Some((_, row)) = rows.next_row().expect("read DWARF line row") {
            if row.line().is_some() {
                line_count += 1;
            }
        }
        assert!(
            line_count >= 2,
            "expected DWARF line rows, got {line_count}"
        );

        let _ = fs::remove_file(obj_path);
    }

    #[test]
    fn test_llvm_release_backend_parity_and_ub_free_semantics() {
        let src = r#"
class Acc {
    public int total;
    public float weight;
    new(int start, float w) {
        this.total = start;
        this.weight = w;
    }
    func add(int n): int {
        this.total = this.total + n;
        return this.total;
    }
}

func fib(int n): int {
    if (n <= 1) { return n; }
    return fib(n - 1) + fib(n - 2);
}

func main(): int {
    // 1. Wrapping signed integer arithmetic + masked shifts (must be UB-free under -O3)
    int maxv = 9223372036854775807;
    int wrapped = maxv + 1;
    int shifted = 1 << 64;
    if (wrapped >= 0) { return 1; }
    if (shifted != 1) { return 2; }

    // 2. Float comparisons and arithmetic
    float a = 1.5;
    float b = 2.25;
    if (a + b != 3.75) { return 3; }

    // 3. Classes, arrays, bounds-checked OOB reads, maps, and N-part string concat
    Acc acc = new Acc(10, 0.5);
    int[] arr = [1, 2, 3];
    arr.push(4);
    int sum = 0;
    int i = 0;
    while (i < arr.length()) {
        sum = sum + arr[i];
        i = i + 1;
    }
    if (acc.add(sum) != 20) { return 4; }
    bool oob_caught = false;
    try {
        int bad = arr[99];
        if (bad == 0) { return 5; }
    } catch (e) {
        oob_caught = true;
    }
    if (oob_caught == false) { return 5; }

    string joined = "a" + "-" + "b" + "-" + "c" + "-" + sum;
    if (joined != "a-b-c-10") { return 6; }

    Map<string, string> m = new Map<string, string>();
    string path = "/users/alice/profile";
    m.set("user", path.slice(7, 12));
    if (m.has("user") == false || m.get("user") != "alice") { return 7; }

    // 4. Recursion
    if (fib(10) != 55) { return 8; }
    return 0;
}
"#;
        let program = syntra_syntax::parse(src).expect("parse LLVM parity program");
        syntra_frontend::check(&program).expect("typecheck LLVM parity program");
        let sir = syntra_sir::lower_and_verify(&program).expect("lower and verify SIR");

        let ir_text = emit_module_llvm_ir(&sir).expect("emit LLVM IR");
        // Verify UB-free IR invariants: no nsw/nuw on add/sub/mul, no inbounds GEP.
        assert!(
            !ir_text.contains(" add nsw ") && !ir_text.contains(" add nuw "),
            "LLVM IR must not emit nsw/nuw on signed integer ops"
        );
        assert!(
            !ir_text.contains("getelementptr inbounds"),
            "LLVM IR must not emit unchecked inbounds GEPs"
        );

        let dir = temp_test_dir("llvm_release_parity");
        let obj_path = dir.join("llvm_parity.o");
        let bin_path = dir.join(if cfg!(windows) {
            "llvm_parity.exe"
        } else {
            "llvm_parity"
        });
        compile_module_to_object_llvm(&sir, &obj_path, None)
            .expect("compile LLVM IR to object via clang -O3");
        link_executable(&obj_path, &bin_path).expect("link LLVM object with native runtime");

        let status = Command::new(&bin_path)
            .status()
            .expect("execute LLVM --release binary");
        assert_eq!(
            status.code(),
            Some(0),
            "LLVM --release binary exited with unexpected code: {:?}",
            status.code()
        );

        // Also test the integrated cross-module ThinLTO release pipeline (+ safe fallback).
        let lto_bin_path = dir.join(if cfg!(windows) {
            "llvm_parity_lto.exe"
        } else {
            "llvm_parity_lto"
        });
        let used_thinlto = compile_and_link_llvm_release(&sir, &lto_bin_path, None)
            .expect("compile and link via LLVM --release ThinLTO pipeline");
        if cfg!(target_os = "macos") {
            assert!(
                used_thinlto,
                "expected cross-module ThinLTO runtime inlining to succeed on macOS"
            );
        }
        let lto_status = Command::new(&lto_bin_path)
            .status()
            .expect("execute LLVM --release ThinLTO binary");
        assert_eq!(
            lto_status.code(),
            Some(0),
            "LLVM --release ThinLTO binary exited with unexpected code: {:?}",
            lto_status.code()
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_native_gc_reclaims_strings_and_maps_without_manual_free() {
        let test_c_code = r#"
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

void* syntra_alloc(int64_t size);
void syntra_gc_collect(void);
void syntra_gc_set_threshold(int64_t threshold_bytes);
int64_t syntra_gc_total_collections(void);
int64_t syntra_gc_live_strings(void);
int64_t syntra_gc_live_maps(void);
int64_t syntra_gc_total_live_bytes(void);
char* syntra_concat_str_new(const char* a, const char* b);
char* syntra_int_to_str(int64_t v);
void* syntra_map_new(void);
void syntra_map_set_string(void* map_ptr, const char* key, const char* value);
void syntra_map_set_string_slice(void* map_ptr, const char* key, const char* src, int64_t start, int64_t end);
char* syntra_map_get_string(void* map_ptr, const char* key);

__attribute__((noinline))
static void churn_without_free(void) {
    for (int i = 0; i < 60000; i++) {
        char* s = syntra_concat_str_new("ephemeral_payload_value_", syntra_int_to_str(i));
        (void)s;
        if ((i & 3) == 0) {
            void* m = syntra_map_new();
            syntra_map_set_string(m, "k", "some-longer-value-that-overflows-inline-sso-buffer-1234567890");
            syntra_map_set_string_slice(m, "s", "/api/v1/users/42/profile", 14, 16);
            char* got = syntra_map_get_string(m, "s");
            assert(got && strcmp(got, "42") == 0);
            int64_t* obj = (int64_t*)syntra_alloc(64);
            assert(obj != NULL);
            obj[0] = i;
        }
    }
}

int main(void) {
    syntra_gc_set_threshold(65536);

    // Retain live roots across the entire churn loop
    char* live_str = syntra_concat_str_new("live_root_", "preserved_ok");
    void* live_map = syntra_map_new();
    syntra_map_set_string(live_map, "owner", live_str);
    int64_t* live_obj = (int64_t*)syntra_alloc(64);
    live_obj[0] = 0x123456789ABCLL;

    churn_without_free();
    syntra_gc_collect();

    int64_t collections = syntra_gc_total_collections();
    int64_t live_strs = syntra_gc_live_strings();
    int64_t live_maps = syntra_gc_live_maps();
    int64_t live_bytes = syntra_gc_total_live_bytes();

    if (collections <= 0) {
        fprintf(stderr, "expected automatic GC collections > 0, got %lld\n", (long long)collections);
        return 1;
    }
    if (live_strs > 500 || live_maps > 500 || live_bytes > 512 * 1024) {
        fprintf(
            stderr,
            "leak detected: live_strs=%lld live_maps=%lld live_bytes=%lld\n",
            (long long)live_strs,
            (long long)live_maps,
            (long long)live_bytes
        );
        return 2;
    }

    // Verify retained roots survived intact
    if (strcmp(live_str, "live_root_preserved_ok") != 0) return 3;
    char* fetched = syntra_map_get_string(live_map, "owner");
    if (!fetched || strcmp(fetched, "live_root_preserved_ok") != 0) return 4;
    if (live_obj[0] != 0x123456789ABCLL) return 5;

    return 42;
}
"#;
        let dir = temp_test_dir("gc_unified_no_free");
        let src_c = dir.join("test_gc_no_free.c");
        let bin = dir.join(if cfg!(windows) {
            "test_gc_no_free.exe"
        } else {
            "test_gc_no_free"
        });
        fs::write(&src_c, test_c_code).unwrap();

        let rt_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/native/syntra_rt.c");
        let status = Command::new(crate::compiler::resolve_c_compiler())
            .arg(&src_c)
            .arg(&rt_path)
            .arg("-O2")
            .arg("-o")
            .arg(&bin)
            .args(native_rt_link_flags())
            .status()
            .expect("compile unified GC C test");
        assert!(status.success());

        let out = Command::new(&bin).output().expect("run unified GC C test");
        if out.status.code() != Some(42) {
            eprintln!("STDOUT: {}", String::from_utf8_lossy(&out.stdout));
            eprintln!("STDERR: {}", String::from_utf8_lossy(&out.stderr));
        }
        assert_eq!(out.status.code(), Some(42));

        // Part B: Idiomatic Syntra program with zero System.free() calls compiled via --release
        let syn_src = r#"
class Record {
    public int id;
    public string label;
    new(int id, string label) {
        this.id = id;
        this.label = label;
    }
}

func main(): int {
    Map<string, string> keep = new Map<string, string>();
    keep.set("anchor", "syntra-live");
    int i = 0;
    int checksum = 0;
    while (i < 30000) {
        string tmp = "req-" + i + "-payload-" + (i * 3);
        Map<string, string> req = new Map<string, string>();
        req.set("id", tmp.slice(0, 8));
        Record r = new Record(i, tmp);
        checksum = checksum + r.id + req.get("id").length();
        i = i + 1;
    }
    if (keep.get("anchor") != "syntra-live") { return 1; }
    if (checksum <= 0) { return 2; }
    return 0;
}
"#;
        let program = syntra_syntax::parse(syn_src).expect("parse idiomatic GC Syntra test");
        syntra_frontend::check(&program).expect("check idiomatic GC Syntra test");
        let sir = syntra_sir::lower_and_verify(&program).expect("lower idiomatic GC Syntra test");
        let syn_bin = dir.join(if cfg!(windows) {
            "idiomatic_gc.exe"
        } else {
            "idiomatic_gc"
        });
        compile_and_link_llvm_release(&sir, &syn_bin, None)
            .expect("build idiomatic GC Syntra binary");
        let syn_status = Command::new(&syn_bin)
            .status()
            .expect("run idiomatic GC Syntra binary");
        assert_eq!(syn_status.code(), Some(0));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_native_multithreaded_stw_gc_stress_and_safety() {
        let test_c_code = r#"
#include <assert.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

void* syntra_alloc(int64_t size);
void syntra_gc_collect(void);
void syntra_gc_set_threshold(int64_t threshold_bytes);
int64_t syntra_gc_total_collections(void);
int64_t syntra_gc_live_strings(void);
int64_t syntra_gc_live_maps(void);
char* syntra_concat_str_new(const char* a, const char* b);
char* syntra_int_to_str(int64_t v);
void* syntra_map_new(void);
void syntra_map_set_string(void* map_ptr, const char* key, const char* value);
char* syntra_map_get_string(void* map_ptr, const char* key);
void* syntra_task_spawn_n(void* fn_ptr, int64_t argc, int64_t a0, int64_t a1, int64_t a2, int64_t a3, int64_t a4, int64_t a5);
int64_t syntra_task_join(void* task_ptr);
void* syntra_channel_new(int64_t capacity);
void syntra_channel_send(void* ch_ptr, int64_t val);
int64_t syntra_channel_recv(void* ch_ptr);

static int64_t alloc_worker(int64_t worker_id) {
    // Keep live roots across hundreds of concurrent STW collections
    int64_t* root_obj = (int64_t*)syntra_alloc(64);
    root_obj[0] = 70000 + worker_id;
    char* expected = syntra_concat_str_new("worker_root_", syntra_int_to_str(worker_id));
    void* root_map = syntra_map_new();
    syntra_map_set_string(root_map, "tag", expected);

    int64_t acc = 0;
    for (int i = 0; i < 6000; i++) {
        int64_t* tmp_obj = (int64_t*)syntra_alloc(64);
        tmp_obj[0] = i + worker_id;
        char* s = syntra_concat_str_new("mt_str_", syntra_int_to_str(i));
        void* m = syntra_map_new();
        syntra_map_set_string(m, "v", s);
        acc += tmp_obj[0];
    }

    if (root_obj[0] != 70000 + worker_id) return -1;
    char* got = syntra_map_get_string(root_map, "tag");
    if (!got || strcmp(got, expected) != 0) return -2;
    return acc;
}

static int64_t pure_compute_worker(int64_t seed) {
    // Hold live GC object & string while running tight non-allocating compute loop
    // (exercises OS-assisted suspend + register/stack scanning)
    int64_t* live = (int64_t*)syntra_alloc(64);
    live[0] = seed * 1337;
    char* tag = syntra_concat_str_new("compute_live_", syntra_int_to_str(seed));

    uint64_t x = (uint64_t)seed + 1u;
    for (int i = 0; i < 6000000; i++) {
        x = x * 1664525ULL + 1013904223ULL;
    }

    if (live[0] != seed * 1337) return -10;
    if (strcmp(tag, "compute_live_99") != 0) return -11;
    return (int64_t)(x & 0xFFFFULL) + 1;
}

static int64_t channel_producer(int64_t ch_raw) {
    void* ch = (void*)ch_raw;
    for (int i = 0; i < 200; i++) {
        int64_t* msg = (int64_t*)syntra_alloc(64);
        msg[0] = 9000 + i;
        syntra_channel_send(ch, (int64_t)msg);
    }
    return 200;
}

int main(void) {
    // Aggressive 16 KB threshold to force heavy concurrent STW GC traffic
    syntra_gc_set_threshold(16384);

    void* ch = syntra_channel_new(16);
    void* t0 = syntra_task_spawn_n((void*)alloc_worker, 1, 1, 0, 0, 0, 0, 0);
    void* t1 = syntra_task_spawn_n((void*)alloc_worker, 1, 2, 0, 0, 0, 0, 0);
    void* t2 = syntra_task_spawn_n((void*)alloc_worker, 1, 3, 0, 0, 0, 0, 0);
    void* t3 = syntra_task_spawn_n((void*)alloc_worker, 1, 4, 0, 0, 0, 0, 0);
    void* tc = syntra_task_spawn_n((void*)pure_compute_worker, 1, 99, 0, 0, 0, 0, 0);
    void* tp = syntra_task_spawn_n((void*)channel_producer, 1, (int64_t)ch, 0, 0, 0, 0, 0);

    // Main thread consumes channel objects while forcing GC mid-flight
    for (int i = 0; i < 200; i++) {
        int64_t* msg = (int64_t*)syntra_channel_recv(ch);
        if (!msg || msg[0] != 9000 + i) {
            fprintf(stderr, "channel object corrupted at %d\n", i);
            return 10;
        }
        if ((i % 25) == 0) {
            syntra_gc_collect();
        }
    }

    int64_t r0 = syntra_task_join(t0);
    int64_t r1 = syntra_task_join(t1);
    int64_t r2 = syntra_task_join(t2);
    int64_t r3 = syntra_task_join(t3);
    int64_t rc = syntra_task_join(tc);
    int64_t rp = syntra_task_join(tp);

    if (r0 <= 0 || r1 <= 0 || r2 <= 0 || r3 <= 0) {
        fprintf(stderr, "alloc_worker failed: %lld %lld %lld %lld\n",
                (long long)r0, (long long)r1, (long long)r2, (long long)r3);
        return 11;
    }
    if (rc <= 0 || rp != 200) {
        fprintf(stderr, "compute/producer failed: rc=%lld rp=%lld\n",
                (long long)rc, (long long)rp);
        return 12;
    }

    syntra_gc_collect();
    if (syntra_gc_total_collections() <= 0) {
        fprintf(stderr, "expected STW GC collections > 0\n");
        return 13;
    }
    return 42;
}
"#;
        let dir = temp_test_dir("gc_mt_stw_stress");
        let src_c = dir.join("test_mt_stw.c");
        let bin = dir.join(if cfg!(windows) {
            "test_mt_stw.exe"
        } else {
            "test_mt_stw"
        });
        fs::write(&src_c, test_c_code).unwrap();

        let rt_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/native/syntra_rt.c");
        let status = Command::new(crate::compiler::resolve_c_compiler())
            .arg(&src_c)
            .arg(&rt_path)
            .arg("-O2")
            .arg("-o")
            .arg(&bin)
            .args(native_rt_link_flags())
            .status()
            .expect("compile multithreaded STW GC stress test");
        assert!(status.success());

        let out = Command::new(&bin)
            .output()
            .expect("run multithreaded STW GC stress test");
        if out.status.code() != Some(42) {
            eprintln!("STDOUT: {}", String::from_utf8_lossy(&out.stdout));
            eprintln!("STDERR: {}", String::from_utf8_lossy(&out.stderr));
        }
        assert_eq!(out.status.code(), Some(42));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_native_runtime_tsan_concurrency_and_gc() {
        let clang_check = Command::new("clang").arg("--version").output();
        if !matches!(clang_check, Ok(ref out) if out.status.success()) {
            eprintln!("Skipping TSan test: clang not available");
            return;
        }

        let test_c_code = r#"
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern void* syntra_alloc(int64_t size);
extern void syntra_free(void* ptr);
extern void* syntra_alloc_array(int64_t cap);
extern void syntra_array_push(void* arr, int64_t val);
extern int64_t syntra_array_get(void* arr, int64_t idx);
extern void* syntra_arena_create(int64_t initial_capacity);
extern void* syntra_arena_alloc(void* arena, int64_t size);
extern void syntra_arena_destroy(void* arena);
extern char* syntra_concat_str_new(const char* a, const char* b);
extern char* syntra_int_to_str(int64_t val);
extern int64_t syntra_str_len(const char* s);
extern void* syntra_map_new(void);
extern void syntra_map_set_string(void* map, const char* k, const char* v);
extern char* syntra_map_get_string(void* map, const char* k);
extern void* syntra_json_parse(const char* s);
extern char* syntra_json_stringify(void* v);
extern void syntra_gc_set_threshold(int64_t bytes);
extern void syntra_gc_collect(void);
extern int64_t syntra_gc_total_collections(void);
extern void* syntra_task_spawn(void* fn_ptr, void* arg);
extern void* syntra_task_spawn_n(void* fn_ptr, int64_t argc, int64_t a0, int64_t a1, int64_t a2, int64_t a3, int64_t a4, int64_t a5);
extern int64_t syntra_task_join(void* task_ptr);
extern int64_t syntra_task_is_done(void* task_ptr);
extern void* syntra_threadpool_new(int64_t workers);
extern void* syntra_threadpool_submit(void* pool_ptr, void* fn_ptr, void* arg);
extern void syntra_threadpool_shutdown(void* pool_ptr);
extern void* syntra_channel_new(int64_t capacity);
extern void syntra_channel_send(void* ch_ptr, int64_t val);
extern int64_t syntra_channel_recv(void* ch_ptr);
extern void syntra_channel_close(void* ch_ptr);
extern int64_t syntra_channel_len(void* ch_ptr);
extern int64_t syntra_channel_try_send(void* ch_ptr, int64_t val);
extern int64_t syntra_channel_try_recv(void* ch_ptr);

static int64_t tsan_alloc_worker(int64_t wid) {
    int64_t* root = (int64_t*)syntra_alloc(64);
    root[0] = 50000 + wid;
    char* tag = syntra_concat_str_new("tsan_worker_", syntra_int_to_str(wid));
    void* m = syntra_map_new();
    syntra_map_set_string(m, "tag", tag);

    void* arena = syntra_arena_create(4096);
    int64_t* arena_slot = (int64_t*)syntra_arena_alloc(arena, 64);
    if (arena_slot) arena_slot[0] = (int64_t)(intptr_t)root;

    int64_t acc = 0;
    for (int i = 0; i < 600; i++) {
        int64_t* obj = (int64_t*)syntra_alloc(48);
        obj[0] = wid + i;
        char* s = syntra_concat_str_new("item_", syntra_int_to_str(i));
        acc += syntra_str_len(s) + obj[0];
        if ((i % 40) == 0) {
            void* parsed = syntra_json_parse("{\"a\":[1,2,3],\"b\":\"ok\"}");
            if (parsed) {
                char* out = syntra_json_stringify(parsed);
                if (out) acc += syntra_str_len(out);
            }
        }
        void* tmp_map = syntra_map_new();
        syntra_map_set_string(tmp_map, "k", s);
        if ((i % 7) == 0) {
            syntra_free(obj);
            syntra_free(tmp_map);
        }
    }

    syntra_arena_destroy(arena);
    if (root[0] != 50000 + wid) return -1;
    char* got = syntra_map_get_string(m, "tag");
    if (!got || strcmp(got, tag) != 0) return -2;
    return acc;
}

static int64_t tsan_spawn_simple(void* arg) {
    int64_t seed = (int64_t)(intptr_t)arg;
    char* s = syntra_concat_str_new("spawn_", syntra_int_to_str(seed));
    return syntra_str_len(s) + seed;
}

static int64_t tsan_pool_job(void* arg) {
    int64_t id = (int64_t)(intptr_t)arg;
    void* arr = syntra_alloc_array(4);
    for (int i = 0; i < 12; i++) {
        syntra_array_push(arr, id * 100 + i);
    }
    char* s = syntra_concat_str_new("pool_", syntra_int_to_str(id));
    return syntra_array_get(arr, 11) + syntra_str_len(s);
}

static int64_t tsan_channel_producer(int64_t ch_raw) {
    void* ch = (void*)ch_raw;
    for (int i = 0; i < 64; i++) {
        int64_t* msg = (int64_t*)syntra_alloc(64);
        msg[0] = 8000 + i;
        syntra_channel_send(ch, (int64_t)msg);
    }
    return 64;
}

int main(void) {
    syntra_gc_set_threshold(24576);

    void* ch = syntra_channel_new(8);
    void* t0 = syntra_task_spawn_n((void*)tsan_alloc_worker, 1, 1, 0, 0, 0, 0, 0);
    void* t1 = syntra_task_spawn_n((void*)tsan_alloc_worker, 1, 2, 0, 0, 0, 0, 0);
    void* t2 = syntra_task_spawn_n((void*)tsan_alloc_worker, 1, 3, 0, 0, 0, 0, 0);
    void* ts = syntra_task_spawn((void*)tsan_spawn_simple, (void*)(intptr_t)77);
    void* tp = syntra_task_spawn_n((void*)tsan_channel_producer, 1, (int64_t)ch, 0, 0, 0, 0, 0);

    void* pool = syntra_threadpool_new(3);
    void* jobs[16];
    for (int i = 0; i < 16; i++) {
        jobs[i] = syntra_threadpool_submit(pool, (void*)tsan_pool_job, (void*)(intptr_t)(i + 1));
    }

    for (int i = 0; i < 64; i++) {
        int64_t* msg = (int64_t*)syntra_channel_recv(ch);
        if (!msg || msg[0] != 8000 + i) {
            fprintf(stderr, "tsan channel corruption at %d\n", i);
            return 10;
        }
        if ((i % 16) == 0) {
            (void)syntra_task_is_done(t0);
            syntra_gc_collect();
        }
    }
    (void)syntra_channel_len(ch);
    (void)syntra_channel_try_send(ch, 123);
    (void)syntra_channel_try_recv(ch);
    syntra_channel_close(ch);

    for (int i = 0; i < 16; i++) {
        int64_t jr = syntra_task_join(jobs[i]);
        if (jr <= 0) {
            fprintf(stderr, "tsan pool job %d failed: %lld\n", i, (long long)jr);
            return 11;
        }
    }
    syntra_threadpool_shutdown(pool);

    int64_t r0 = syntra_task_join(t0);
    int64_t r1 = syntra_task_join(t1);
    int64_t r2 = syntra_task_join(t2);
    int64_t rs = syntra_task_join(ts);
    int64_t rp = syntra_task_join(tp);
    if (r0 <= 0 || r1 <= 0 || r2 <= 0 || rs <= 0 || rp != 64) {
        fprintf(stderr, "tsan worker failed: %lld %lld %lld %lld %lld\n",
                (long long)r0, (long long)r1, (long long)r2, (long long)rs, (long long)rp);
        return 12;
    }

    syntra_gc_collect();
    if (syntra_gc_total_collections() <= 0) {
        fprintf(stderr, "expected collections > 0\n");
        return 13;
    }
    return 42;
}
"#;
        let dir = temp_test_dir("tsan_concurrency_gc");
        let src_c = dir.join("test_tsan.c");
        let bin = dir.join("test_tsan");
        fs::write(&src_c, test_c_code).unwrap();

        let rt_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/native/syntra_rt.c");
        let compile = Command::new("clang")
            .arg("-O1")
            .arg("-g")
            .arg("-fsanitize=thread")
            .arg("-fno-omit-frame-pointer")
            .arg(&src_c)
            .arg(&rt_path)
            .arg("-o")
            .arg(&bin)
            .args(native_rt_link_flags())
            .output()
            .expect("compile TSan concurrency & GC test");
        if !compile.status.success() {
            panic!(
                "TSan compile failed:\nSTDOUT:\n{}\nSTDERR:\n{}",
                String::from_utf8_lossy(&compile.stdout),
                String::from_utf8_lossy(&compile.stderr)
            );
        }

        let out = Command::new(&bin)
            .env("TSAN_OPTIONS", "halt_on_error=1:second_deadlock_stack=1")
            .output()
            .expect("run TSan concurrency & GC test");
        if out.status.code() != Some(42) {
            panic!(
                "TSan test failed (status={:?}):\nSTDOUT:\n{}\nSTDERR:\n{}",
                out.status,
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn test_native_runtime_asan_ubsan_fuzz_smoke() {
        let clang_check = Command::new("clang").arg("--version").output();
        if !matches!(clang_check, Ok(ref out) if out.status.success()) {
            eprintln!("Skipping ASan/UBSan fuzz smoke test: clang not available");
            return;
        }

        let workspace_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let rt_path = workspace_root.join("crates/runtime/native/syntra_rt.c");
        let fuzz_dir = workspace_root.join("tests/fuzz");
        let dir = temp_test_dir("asan_ubsan_fuzz_smoke");

        let targets = [
            "fuzz_json.c",
            "fuzz_strings.c",
            "fuzz_http_ws.c",
            "fuzz_map_gc.c",
        ];

        for target in &targets {
            let src = fuzz_dir.join(target);
            assert!(src.exists(), "missing fuzz harness {}", src.display());
            let bin = dir.join(target.trim_end_matches(".c"));

            let compile = Command::new("clang")
                .arg("-O1")
                .arg("-g")
                .arg("-DSYNTRA_FUZZ_STANDALONE")
                .arg("-fsanitize=address,undefined")
                .arg("-fno-sanitize-recover=all")
                .arg("-fno-omit-frame-pointer")
                .arg(&src)
                .arg(&rt_path)
                .arg("-o")
                .arg(&bin)
                .args(native_rt_link_flags())
                .output()
                .unwrap_or_else(|e| panic!("failed to compile {target}: {e}"));

            if !compile.status.success() {
                panic!(
                    "ASan/UBSan compile failed for {}:\nSTDOUT:\n{}\nSTDERR:\n{}",
                    target,
                    String::from_utf8_lossy(&compile.stdout),
                    String::from_utf8_lossy(&compile.stderr)
                );
            }

            let run = Command::new(&bin)
                .arg("2000")
                .env(
                    "ASAN_OPTIONS",
                    "detect_leaks=0:abort_on_error=1:detect_stack_use_after_return=0",
                )
                .env("UBSAN_OPTIONS", "print_stacktrace=1:halt_on_error=1")
                .output()
                .unwrap_or_else(|e| panic!("failed to run {target}: {e}"));

            if !run.status.success() {
                panic!(
                    "ASan/UBSan fuzz smoke failed for {} (status={:?}):\nSTDOUT:\n{}\nSTDERR:\n{}",
                    target,
                    run.status,
                    String::from_utf8_lossy(&run.stdout),
                    String::from_utf8_lossy(&run.stderr)
                );
            }
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_llvm_ptr_provenance_noalias_intrinsics_and_native_cpu_parity() {
        let clang_check = Command::new("clang").arg("--version").output();
        if !matches!(clang_check, Ok(ref out) if out.status.success()) {
            eprintln!("Skipping LLVM native CPU parity test: clang not available");
            return;
        }

        let code = r#"
class Pair {
    int a;
    int b;
    int uninit_check;
    constructor(int a, int b) {
        this.a = a;
        this.b = b;
    }
}

func main(): int {
    int[] arr = [];
    for (int i = 0; i < 128; i = i + 1) {
        arr.push(0);
    }
    for (int i = 0; i < 128; i = i + 1) {
        arr[i] = i + 1;
    }
    int sum = 0;
    for (int i = 0; i < 128; i = i + 1) {
        Pair p = new Pair(arr[i], i);
        sum = sum + p.a + p.b + p.uninit_check;
        p.uninit_check = 999;
    }
    Pair prev = new Pair(0, 0);
    int diffs = 0;
    for (int i = 0; i < 10; i = i + 1) {
        Pair cur = new Pair(i * 10, i);
        if (i > 0) {
            diffs = diffs + (cur.a - prev.a);
        }
        prev = cur;
    }
    int m = Math.abs(-42) + Math.min(10, 3) + Math.max(4, 9);
    float f = Math.sqrt(81.0) + Math.abs(-3.0) + Math.min(5.0, 2.0) + Math.max(1.0, 6.0);
    println(sum);
    println(diffs);
    println(m);
    println(f);
    return 0;
}
"#;
        let prog = syntra_syntax::parse(code).expect("parse failed");
        let mut module = syntra_sir::lower_and_verify(&prog).expect("sir failed");
        syntra_opt::EscapePromotionPass::new().run_on_module(&mut module);
        for func in &module.functions {
            syntra_sir::SirVerifier::new(func)
                .with_module(&module)
                .verify()
                .expect("promoted SIR invalid");
        }

        let ir = emit_module_llvm_ir_with_options(&module, None, false).expect("IR emit failed");
        assert!(
            ir.contains("declare noalias ptr @syntra_alloc_array"),
            "Expected noalias ptr allocator declaration in LLVM IR"
        );
        assert!(
            ir.contains("load ptr, ptr"),
            "Expected native ptr load for array elements in LLVM IR"
        );
        assert!(
            ir.contains("!prof !0") && ir.contains("!prof !1"),
            "Expected branch weight metadata in LLVM IR"
        );
        assert!(
            ir.contains("@llvm.sqrt.f64") && ir.contains("@llvm.abs.i64"),
            "Expected LLVM math intrinsics in LLVM IR"
        );
        assert!(
            !ir.contains(" nsw ") && !ir.contains(" nuw ") && !ir.contains(" inbounds "),
            "LLVM IR must remain strictly UB-free (no nsw/nuw/inbounds)"
        );

        let dir = temp_test_dir("llvm_perf_push_parity");
        let bin_portable = dir.join("perf_portable");
        let bin_native = dir.join("perf_native");

        compile_and_link_llvm_release_with_options(&module, &bin_portable, None, false)
            .expect("portable release build failed");
        compile_and_link_llvm_release_with_options(&module, &bin_native, None, true)
            .expect("native release build failed");

        let out_p = Command::new(&bin_portable)
            .output()
            .expect("run portable failed");
        let out_n = Command::new(&bin_native)
            .output()
            .expect("run native failed");
        assert!(out_p.status.success(), "portable binary failed");
        assert!(out_n.status.success(), "native binary failed");

        let stdout_p = String::from_utf8_lossy(&out_p.stdout).to_string();
        let stdout_n = String::from_utf8_lossy(&out_n.stdout).to_string();
        assert_eq!(stdout_p, stdout_n, "portable vs native stdout mismatch");
        // sum = sum(1..=128) + sum(0..128) = 8256 + 8128 = 16384 (uninit_check must stay 0 each iter!)
        // diffs = 9 * 10 = 90 (prev must NOT alias cur!)
        // m = 42 + 3 + 9 = 54
        // f = 9 + 3 + 2 + 6 = 20
        let normalized_stdout = stdout_p.replace("\r\n", "\n");
        assert!(
            normalized_stdout.contains("16384\n90\n54\n20"),
            "Unexpected output:\n{stdout_p}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_phase2_exhaustive_llvm_runtime_c_abi_signature_audit() {
        use crate::llvm_ir::{runtime_fn_signature, CAbiTy};

        let rt_src = include_str!("../../runtime/native/syntra_rt.c");
        fn parse_c_type(raw: &str) -> CAbiTy {
            let t = raw.trim();
            if t.contains('*') {
                CAbiTy::Ptr
            } else if t == "void" {
                CAbiTy::Void
            } else if t == "double" {
                CAbiTy::F64
            } else if t == "float" {
                CAbiTy::F32
            } else if t == "int" || t == "int32_t" || t == "uint32_t" {
                CAbiTy::I32
            } else if t == "uint8_t" || t == "int8_t" || t == "bool" || t == "_Bool" {
                CAbiTy::I8
            } else {
                CAbiTy::I64
            }
        }

        let lines: Vec<&str> = rt_src.lines().collect();
        let mut checked = 0usize;
        let mut i = 0usize;
        while i < lines.len() {
            let line = lines[i];
            // Exported C definitions start at column 0 (non-static, non-preprocessor, non-comment).
            if line.starts_with("void ")
                || line.starts_with("int64_t ")
                || line.starts_with("uint64_t ")
                || line.starts_with("int32_t ")
                || line.starts_with("int ")
                || line.starts_with("double ")
                || line.starts_with("float ")
                || line.starts_with("char* ")
                || line.starts_with("const char* ")
                || line.starts_with("void* ")
            {
                let mut sig_buf = line.to_string();
                let mut j = i;
                while !sig_buf.contains('{') && !sig_buf.contains(';') && j + 1 < lines.len() {
                    j += 1;
                    sig_buf.push(' ');
                    sig_buf.push_str(lines[j].trim());
                }
                if let Some(brace_pos) = sig_buf.find('{') {
                    let header = sig_buf[..brace_pos].trim();
                    if let (Some(lp), Some(rp)) = (header.find('('), header.rfind(')')) {
                        let before_lp = header[..lp].trim();
                        if let Some(space_pos) = before_lp.rfind(' ') {
                            let ret_str = before_lp[..space_pos].trim();
                            let fn_name = before_lp[space_pos + 1..].trim();
                            if fn_name.starts_with("syntra_") || fn_name.starts_with("File_") {
                                let expected_ret = parse_c_type(ret_str);
                                let params_str = header[lp + 1..rp].trim();
                                let expected_params: Vec<CAbiTy> =
                                    if params_str.is_empty() || params_str == "void" {
                                        Vec::new()
                                    } else {
                                        params_str
                                            .split(',')
                                            .map(|p| {
                                                let p = p.trim();
                                                // Strip trailing parameter identifier name
                                                let ty_part = p
                                                    .rfind(|c: char| {
                                                        !(c.is_ascii_alphanumeric() || c == '_')
                                                    })
                                                    .map(|pos| &p[..=pos])
                                                    .unwrap_or(p);
                                                parse_c_type(ty_part)
                                            })
                                            .collect()
                                    };
                                let actual = runtime_fn_signature(fn_name).unwrap_or_else(|e| {
                                    panic!(
                                        "Exported C runtime function '{fn_name}' missing from llvm_ir::runtime_fn_signature: {e}"
                                    )
                                });
                                assert_eq!(
                                    actual.ret, expected_ret,
                                    "Return C ABI mismatch for '{fn_name}': llvm_ir={:?}, syntra_rt.c={:?}",
                                    actual.ret, expected_ret
                                );
                                assert_eq!(
                                    actual.params, expected_params,
                                    "Param C ABI mismatch for '{fn_name}': llvm_ir={:?}, syntra_rt.c={:?}",
                                    actual.params, expected_params
                                );
                                checked += 1;
                            }
                        }
                    }
                }
            }
            i += 1;
        }
        assert!(
            checked >= 150,
            "Expected to audit >= 150 exported C runtime functions, audited {checked}"
        );
        // Verify unknown runtime symbols fail closed instead of emitting UB i64 catch-all.
        assert!(
            runtime_fn_signature("syntra_nonexistent_runtime_fn").is_err(),
            "Unknown runtime symbol must return Err, not UB i64 catch-all"
        );
    }

    #[cfg(unix)]
    #[test]
    fn test_phase2_runtime_cache_dir_0700_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = crate::compiler::resolve_runtime_cache_dir()
            .expect("Expected valid private runtime cache dir");
        let meta = fs::symlink_metadata(&dir).expect("symlink_metadata on cache dir");
        assert!(
            !meta.file_type().is_symlink() && meta.is_dir(),
            "Cache dir must be a real non-symlink directory"
        );
        assert_eq!(
            meta.permissions().mode() & 0o077,
            0,
            "Cache dir must not be readable/writable/executable by group or others: {:o}",
            meta.permissions().mode()
        );
    }

    #[test]
    fn test_phase3_cranelift_and_llvm_runtime_import_signature_parity() {
        use crate::compiler::{cabi_to_cl_type, declare_runtime_imports};
        use crate::llvm_ir::runtime_fn_signature;
        use cranelift_codegen::settings::{self, Configurable};
        use cranelift_module::Module;
        use cranelift_object::{ObjectBuilder, ObjectModule};
        use std::collections::BTreeSet;

        let llvm_src =
            fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/llvm_ir.rs"))
                .expect("Failed to read llvm_ir.rs");
        let start = llvm_src
            .find("let (params, ret): (Vec<CAbiTy>, CAbiTy) = match canonical {")
            .expect("Missing runtime_fn_signature match");
        let end = llvm_src[start..]
            .find("unknown =>")
            .expect("Missing runtime_fn_signature end")
            + start;
        let match_body = &llvm_src[start..end];

        let mut runtime_names: BTreeSet<String> = BTreeSet::new();
        let mut cursor = match_body;
        while let Some(q1) = cursor.find("\"syntra_") {
            let after = &cursor[q1 + 1..];
            if let Some(q2) = after.find('"') {
                runtime_names.insert(after[..q2].to_string());
                cursor = &after[q2 + 1..];
            } else {
                break;
            }
        }
        for alias in ["println", "print", "abs", "min", "max"] {
            runtime_names.insert(alias.to_string());
        }
        assert!(
            runtime_names.len() >= 280,
            "Expected >= 280 runtime symbols, extracted {}",
            runtime_names.len()
        );

        let mut flag_builder = settings::builder();
        flag_builder.set("opt_level", "speed").unwrap();
        flag_builder.set("is_pic", "true").unwrap();
        let isa = cranelift_native::builder()
            .unwrap()
            .finish(settings::Flags::new(flag_builder))
            .unwrap();
        let ptr_type = isa.pointer_type();
        let obj_builder = ObjectBuilder::new(
            isa,
            "syntra_parity_check",
            cranelift_module::default_libcall_names(),
        )
        .unwrap();
        let mut cl_module = ObjectModule::new(obj_builder);
        let func_ids = declare_runtime_imports(&mut cl_module, ptr_type)
            .expect("declare_runtime_imports failed");

        let mut mismatches = Vec::new();
        for name in &runtime_names {
            let llvm_sig = runtime_fn_signature(name)
                .unwrap_or_else(|e| panic!("LLVM missing signature for '{name}': {e}"));
            let Some(&fid) = func_ids.get(name) else {
                mismatches.push(format!("MISSING in Cranelift: {name}"));
                continue;
            };
            let cl_sig = &cl_module.declarations().get_function_decl(fid).signature;
            let expected_params: Vec<_> = llvm_sig
                .params
                .iter()
                .filter_map(|&ty| cabi_to_cl_type(ty, ptr_type))
                .collect();
            let actual_params: Vec<_> = cl_sig.params.iter().map(|p| p.value_type).collect();
            let expected_ret: Vec<_> = cabi_to_cl_type(llvm_sig.ret, ptr_type)
                .into_iter()
                .collect();
            let actual_ret: Vec<_> = cl_sig.returns.iter().map(|r| r.value_type).collect();

            if actual_params != expected_params || actual_ret != expected_ret {
                mismatches.push(format!(
                    "MISMATCH '{name}': Cranelift({actual_params:?} -> {actual_ret:?}) != LLVM({expected_params:?} -> {expected_ret:?})"
                ));
            }
        }
        assert!(
            mismatches.is_empty(),
            "Cranelift vs LLVM runtime import signature drift detected ({} issues):\n{}",
            mismatches.len(),
            mismatches.join("\n")
        );
    }

    #[test]
    fn test_phase3_llvm_mixed_int_float_binary_uses_sitofp() {
        use syntra_frontend::Type;
        use syntra_sir::ir::{
            BasicBlock, BlockId, Instruction, Op, SirFunction, SirModule, Terminator, ValueId,
        };
        use syntra_syntax::ast::BinaryOp;

        // Synthetic SIR where Op::Binary adds an I64 int(5) and F64 float(2.5) without an explicit
        // Op::IntToFloat. LLVM must use `sitofp` (producing 7.5), never `bitcast` (2.47e-323).
        let module = SirModule {
            name: "mixed_int_float_sitofp".to_string(),
            functions: vec![SirFunction {
                name: "main".to_string(),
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
                            op: Op::ConstInt(5),
                            span: Default::default(),
                        },
                        Instruction {
                            result: ValueId(1),
                            ty: Type::Float,
                            op: Op::ConstFloat(2.5),
                            span: Default::default(),
                        },
                        Instruction {
                            result: ValueId(2),
                            ty: Type::Float,
                            op: Op::Binary {
                                op: BinaryOp::Add,
                                left: ValueId(0),
                                right: ValueId(1),
                            },
                            span: Default::default(),
                        },
                        Instruction {
                            result: ValueId(3),
                            ty: Type::Float,
                            op: Op::ConstFloat(7.5),
                            span: Default::default(),
                        },
                        Instruction {
                            result: ValueId(4),
                            ty: Type::Bool,
                            op: Op::Binary {
                                op: BinaryOp::EqualEqual,
                                left: ValueId(2),
                                right: ValueId(3),
                            },
                            span: Default::default(),
                        },
                    ],
                    terminator: Terminator::Return(Some(ValueId(4)), Default::default()),
                }],
            }],
            ..Default::default()
        };

        let ir = emit_module_llvm_ir(&module).expect("LLVM IR emission failed");
        assert!(
            ir.contains("sitofp i64 5 to double"),
            "Expected sitofp for mixed int+float Op::Binary, got:\n{ir}"
        );

        let dir = temp_test_dir("mixed_int_float_sitofp");
        let bin_path = dir.join("mixed_int_float_sitofp_bin");
        compile_and_link_llvm_release(&module, &bin_path, None)
            .expect("LLVM release compile+link failed");
        let output = Command::new(&bin_path).output().expect("Failed to run bin");
        assert_eq!(output.status.code(), Some(1), "5 + 2.5 must equal 7.5");
        let _ = fs::remove_file(&bin_path);
    }

    #[test]
    fn test_phase3_failed_alloc_array_does_not_segfault_cranelift_or_llvm() {
        use syntra_frontend::Type;
        use syntra_sir::ir::{
            BasicBlock, BlockId, Instruction, Op, SirFunction, SirModule, Terminator, ValueId,
        };

        // Synthetic SIR exercising `Op::AllocArray` with length = -5 and 20_000_000 (which
        // return NULL in C runtime). Neither Cranelift nor LLVM may mark AllocArray `non_null`
        // or dereference the NULL array pointer in GetIndex/SetIndex/ArrayLength.
        for (label, bad_len) in [("neg", -5i64), ("huge", 20_000_000i64)] {
            let module = SirModule {
                name: format!("bad_alloc_array_{label}"),
                functions: vec![SirFunction {
                    name: "main".to_string(),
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
                                op: Op::ConstInt(bad_len),
                                span: Default::default(),
                            },
                            Instruction {
                                result: ValueId(1),
                                ty: Type::Array(Box::new(Type::Int)),
                                op: Op::AllocArray {
                                    elem_ty: Type::Int,
                                    len: ValueId(0),
                                },
                                span: Default::default(),
                            },
                            Instruction {
                                result: ValueId(2),
                                ty: Type::Int,
                                op: Op::ConstInt(0),
                                span: Default::default(),
                            },
                            Instruction {
                                result: ValueId(3),
                                ty: Type::Void,
                                op: Op::SetIndex {
                                    array: ValueId(1),
                                    index: ValueId(2),
                                    val: ValueId(0),
                                },
                                span: Default::default(),
                            },
                            Instruction {
                                result: ValueId(4),
                                ty: Type::Int,
                                op: Op::GetIndex {
                                    array: ValueId(1),
                                    index: ValueId(2),
                                },
                                span: Default::default(),
                            },
                            Instruction {
                                result: ValueId(5),
                                ty: Type::Int,
                                op: Op::ArrayLength { array: ValueId(1) },
                                span: Default::default(),
                            },
                            Instruction {
                                result: ValueId(6),
                                ty: Type::Bool,
                                op: Op::Call {
                                    func_name: "syntra_has_error".to_string(),
                                    args: Vec::new(),
                                },
                                span: Default::default(),
                            },
                        ],
                        terminator: Terminator::Return(Some(ValueId(6)), Default::default()),
                    }],
                }],
                ..Default::default()
            };

            let dir = temp_test_dir(&format!("phase3_alloc_array_{label}"));
            let obj_path = dir.join("test.o");
            let cl_bin = dir.join("test_cl");
            let llvm_bin = dir.join("test_llvm");

            compile_module_to_object(&module, &obj_path).expect("Cranelift compile failed");
            link_executable(&obj_path, &cl_bin).expect("Cranelift link failed");
            let cl_out = Command::new(&cl_bin).output().expect("Run cl bin");
            assert_eq!(
                cl_out.status.code(),
                Some(1),
                "Cranelift must handle NULL AllocArray({bad_len}) cleanly without SIGSEGV"
            );

            compile_and_link_llvm_release(&module, &llvm_bin, None).expect("LLVM compile failed");
            let llvm_out = Command::new(&llvm_bin).output().expect("Run llvm bin");
            assert_eq!(
                llvm_out.status.code(),
                Some(1),
                "LLVM must handle NULL AllocArray({bad_len}) cleanly without SIGSEGV"
            );

            let _ = fs::remove_file(&obj_path);
            let _ = fs::remove_file(&cl_bin);
            let _ = fs::remove_file(&llvm_bin);
        }
    }

    #[test]
    fn test_gc_reclaims_completed_threadpool_tasks_and_mutexes() {
        let test_c_code = r#"
#include <stdint.h>
#include <stdio.h>

extern void* syntra_alloc(int64_t size);
extern void* syntra_mutex_new(void);
extern void syntra_mutex_lock(void* mtx);
extern void syntra_mutex_unlock(void* mtx);
extern void* syntra_closure_new(void* fn, void* env);
extern void* syntra_task_spawn(void* fn, void* arg);
extern int64_t syntra_task_join(void* task);
extern void syntra_task_sleep(int64_t ms);
extern void* syntra_threadpool_new(int64_t workers);
extern int64_t syntra_threadpool_try_submit_closure(void* pool, void* closure, int64_t has_arg, int64_t user_arg);
extern void syntra_threadpool_shutdown(void* pool);
extern void syntra_gc_collect(void);
extern int64_t syntra_gc_total_live_bytes(void);

static volatile int g_stop = 0;
static volatile int g_done = 0;

static int64_t long_lived_bg(int64_t unused) {
    (void)unused;
    while (!__atomic_load_n(&g_stop, __ATOMIC_ACQUIRE)) {
        syntra_task_sleep(5);
    }
    return 7;
}

static int64_t short_job(void* env) {
    void* mtx = syntra_mutex_new();
    syntra_mutex_lock(mtx);
    int64_t* payload = (int64_t*)env;
    payload[0] = 12345;
    syntra_mutex_unlock(mtx);
    __atomic_add_fetch(&g_done, 1, __ATOMIC_RELEASE);
    return 0;
}

int main(void) {
    // Keep one long-lived background Task active on g_active_task_list for the entire test.
    void* bg = syntra_task_spawn((void*)long_lived_bg, NULL);
    void* pool = syntra_threadpool_new(2);

    const int N = 1500;
    for (int i = 0; i < N; i++) {
        // Each closure captures a 2 KiB object (~3 MiB total across 1500 tasks) plus allocates a Mutex.
        void* env = syntra_alloc(2048);
        void* clo = syntra_closure_new((void*)short_job, env);
        while (!syntra_threadpool_try_submit_closure(pool, clo, 0, 0)) {
            syntra_task_sleep(1);
        }
    }

    while (__atomic_load_n(&g_done, __ATOMIC_ACQUIRE) < N) {
        syntra_task_sleep(2);
    }

    // Run GC while `bg` is STILL RUNNING — must NOT pin the 1500 completed pool tasks via gc_prev/gc_next!
    syntra_gc_collect();
    syntra_gc_collect();
    int64_t live_after = syntra_gc_total_live_bytes();

    __atomic_store_n(&g_stop, 1, __ATOMIC_RELEASE);
    int64_t bg_res = syntra_task_join(bg);
    syntra_threadpool_shutdown(pool);

    if (bg_res != 7) {
        fprintf(stderr, "bg task returned %lld\n", (long long)bg_res);
        return 10;
    }
    // 1500 * 2048 bytes = >3 MiB if leaked; reclaimed heap with only `bg` alive must stay well under 512 KiB.
    if (live_after > 512 * 1024) {
        fprintf(stderr, "completed threadpool tasks/mutexes leaked: live_after=%lld bytes\n", (long long)live_after);
        return 11;
    }
    return 42;
}
"#;
        let dir = temp_test_dir("gc_threadpool_mutex_reclaim");
        let src_c = dir.join("test_reclaim.c");
        let bin = dir.join("test_reclaim");
        fs::write(&src_c, test_c_code).unwrap();

        let rt_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../runtime/native/syntra_rt.c");
        let compile = Command::new("clang")
            .arg("-O1")
            .arg("-g")
            .arg(&src_c)
            .arg(&rt_path)
            .arg("-o")
            .arg(&bin)
            .args(native_rt_link_flags())
            .output()
            .expect("compile GC threadpool/mutex reclaim test");
        assert!(
            compile.status.success(),
            "compile failed:\n{}",
            String::from_utf8_lossy(&compile.stderr)
        );
        let out = Command::new(&bin).output().expect("run reclaim test");
        assert_eq!(
            out.status.code(),
            Some(42),
            "reclaim test failed (status={:?}):\nSTDERR:\n{}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
