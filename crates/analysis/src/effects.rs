use crate::callgraph::CallGraph;
use std::collections::{HashMap, HashSet};
use syntra_sir::ir::{MemoryDomain, Op, SirFunction, SirModule};

/// Distinct observable side-effects of an SIR function
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EffectSet {
    /// Reads from heap memory or object fields
    pub reads_memory: bool,
    /// Mutates heap memory or object fields
    pub writes_memory: bool,
    /// Allocates heap or arena memory
    pub allocates: bool,
    /// Performs console, filesystem, network, or OS I/O
    pub io: bool,
    /// Spawns worker threads, sends/receives over channels
    pub concurrency: bool,
    /// Contains speculative guards that may trigger deoptimisation
    pub can_deopt: bool,
}

impl EffectSet {
    pub const PURE: Self = Self {
        reads_memory: false,
        writes_memory: false,
        allocates: false,
        io: false,
        concurrency: false,
        can_deopt: false,
    };

    /// Conservative summary for unknown/external or non-converged functions.
    pub const fn effectful() -> Self {
        Self {
            reads_memory: true,
            writes_memory: true,
            allocates: true,
            io: true,
            concurrency: true,
            can_deopt: true,
        }
    }

    pub fn is_pure(&self) -> bool {
        !self.reads_memory
            && !self.writes_memory
            && !self.allocates
            && !self.io
            && !self.concurrency
            && !self.can_deopt
    }

    pub fn is_read_only(&self) -> bool {
        !self.writes_memory && !self.io && !self.concurrency
    }

    pub fn union(&self, other: &Self) -> Self {
        Self {
            reads_memory: self.reads_memory || other.reads_memory,
            writes_memory: self.writes_memory || other.writes_memory,
            allocates: self.allocates || other.allocates,
            io: self.io || other.io,
            concurrency: self.concurrency || other.concurrency,
            can_deopt: self.can_deopt || other.can_deopt,
        }
    }

    pub fn summary_tag(&self) -> String {
        if self.is_pure() {
            if self.allocates {
                "PURE (Allocating)".to_string()
            } else {
                "PURE (Deterministic)".to_string()
            }
        } else {
            let mut parts = Vec::new();
            if self.io {
                parts.push("IO");
            }
            if self.concurrency {
                parts.push("CONCURRENCY");
            }
            if self.writes_memory {
                parts.push("MUTATES");
            } else if self.reads_memory {
                parts.push("READS");
            }
            if self.allocates {
                parts.push("ALLOC");
            }
            if self.can_deopt {
                parts.push("DEOPT-GUARDED");
            }
            parts.join(" | ")
        }
    }
}

/// Interprocedural side-effect analysis engine
#[derive(Debug, Clone, Default)]
pub struct EffectReport {
    pub function_effects: HashMap<String, EffectSet>,
    pub pure_functions: Vec<String>,
    pub io_functions: Vec<String>,
    pub concurrent_functions: Vec<String>,
}

impl EffectReport {
    pub fn is_function_pure(&self, name: &str) -> bool {
        self.function_effects
            .get(name)
            .map(|e| e.is_pure())
            .unwrap_or(false)
    }

    pub fn get_effects(&self, name: &str) -> EffectSet {
        self.function_effects
            .get(name)
            .copied()
            .unwrap_or_else(EffectSet::effectful)
    }
}

pub struct EffectAnalyzer;

impl EffectAnalyzer {
    pub fn analyze_module(module: &SirModule, call_graph: &CallGraph) -> EffectReport {
        let mut effects: HashMap<String, EffectSet> = HashMap::new();
        let module_functions: HashSet<&str> = module
            .functions
            .iter()
            .map(|function| function.name.as_str())
            .collect();

        // 1. Initial base effects per function from local instructions & CFG cycles
        for func in &module.functions {
            let mut base = Self::analyze_function_base(func, &module_functions);
            if Self::has_cfg_cycle(func) {
                // Functions with loops may diverge (infinite loop is observable behavior);
                // mark non-eliminable so DCE never deletes potentially non-terminating calls.
                base.can_deopt = true;
            }
            effects.insert(func.name.clone(), base);
        }

        // 1.5 Call-graph recursion/cycles may also diverge -> mark participating functions non-pure.
        for func in &module.functions {
            if Self::can_reach_self_in_call_graph(&func.name, call_graph) {
                if let Some(eff) = effects.get_mut(&func.name) {
                    eff.can_deopt = true;
                }
            }
        }

        // 2. Fixed-point interprocedural propagation along call graph edges
        let mut changed = true;
        let mut iterations = 0;
        let max_iterations = module.functions.len() * 2 + 10;

        while changed && iterations < max_iterations {
            changed = false;
            iterations += 1;

            for func in &module.functions {
                let current_effect = effects.get(&func.name).copied().unwrap_or_default();
                let mut combined = current_effect;

                if let Some(node) = call_graph.nodes.get(&func.name) {
                    for callee in &node.callees {
                        if let Some(callee_effect) = effects.get(callee) {
                            combined = combined.union(callee_effect);
                        } else {
                            // Foreign or runtime intrinsic function
                            combined = combined.union(&Self::intrinsic_effect(callee));
                        }
                    }
                }

                if combined != current_effect {
                    effects.insert(func.name.clone(), combined);
                    changed = true;
                }
            }
        }

        // If fixpoint did not converge, mark all functions conservatively effectful.
        if changed {
            for func in &module.functions {
                effects.insert(func.name.clone(), EffectSet::effectful());
            }
        }

        let mut pure_functions = Vec::new();
        let mut io_functions = Vec::new();
        let mut concurrent_functions = Vec::new();

        for (name, eff) in &effects {
            if eff.is_pure() {
                pure_functions.push(name.clone());
            }
            if eff.io {
                io_functions.push(name.clone());
            }
            if eff.concurrency {
                concurrent_functions.push(name.clone());
            }
        }

        pure_functions.sort();
        io_functions.sort();
        concurrent_functions.sort();

        EffectReport {
            function_effects: effects,
            pure_functions,
            io_functions,
            concurrent_functions,
        }
    }

    fn analyze_function_base(func: &SirFunction, module_functions: &HashSet<&str>) -> EffectSet {
        let mut eff = EffectSet::default();
        let mut stack_slots = HashSet::new();

        // 1. Identify local stack slots
        for block in &func.blocks {
            for inst in &block.instructions {
                if let Op::Alloc {
                    domain: MemoryDomain::Stack,
                    ..
                } = &inst.op
                {
                    stack_slots.insert(inst.result);
                }
            }
        }

        // 2. Classify instructions
        for block in &func.blocks {
            for inst in &block.instructions {
                match &inst.op {
                    Op::Alloc { domain, .. } if *domain != MemoryDomain::Stack => {
                        eff.allocates = true;
                    }
                    Op::AllocArray { .. } => {
                        eff.allocates = true;
                        eff.can_deopt = true;
                    }
                    Op::NewObject { .. } => {
                        eff.allocates = true;
                        eff.writes_memory = true;
                    }
                    Op::Binary {
                        op: syntra_syntax::ast::BinaryOp::Div | syntra_syntax::ast::BinaryOp::Mod,
                        ..
                    } => {
                        eff.can_deopt = true;
                    }
                    Op::Load { ptr } if !stack_slots.contains(ptr) => {
                        eff.reads_memory = true;
                    }
                    Op::Store { ptr, .. } if !stack_slots.contains(ptr) => {
                        eff.writes_memory = true;
                    }
                    Op::GetField { .. } | Op::ArrayLength { .. } => {
                        eff.reads_memory = true;
                    }
                    Op::GetIndex { .. } => {
                        eff.reads_memory = true;
                        eff.can_deopt = true;
                    }
                    Op::SetField { .. } => {
                        eff.writes_memory = true;
                    }
                    Op::SetIndex { .. } => {
                        eff.writes_memory = true;
                        eff.can_deopt = true;
                    }
                    Op::Guard { .. } => {
                        eff.can_deopt = true;
                    }
                    Op::Call { func_name, .. }
                        if !module_functions.contains(func_name.as_str()) =>
                    {
                        eff = eff.union(&Self::intrinsic_effect(func_name));
                    }
                    _ => {}
                }
            }
        }

        eff
    }

    fn has_cfg_cycle(func: &SirFunction) -> bool {
        use syntra_sir::ir::{BlockId, Terminator};
        let mut adj: HashMap<BlockId, Vec<BlockId>> = HashMap::with_capacity(func.blocks.len());
        for blk in &func.blocks {
            let mut succs = Vec::new();
            match &blk.terminator {
                Terminator::Branch(t, _, _) => succs.push(*t),
                Terminator::CondBranch {
                    then_block,
                    else_block,
                    ..
                } => {
                    succs.push(*then_block);
                    succs.push(*else_block);
                }
                Terminator::Return(_, _) => {}
            }
            for inst in &blk.instructions {
                if let Op::Guard { deopt_target, .. } = &inst.op {
                    succs.push(*deopt_target);
                }
            }
            adj.insert(blk.id, succs);
        }
        // Standard 3-color DFS (0 = unvisited, 1 = on stack, 2 = done)
        let mut color: HashMap<BlockId, u8> = HashMap::with_capacity(func.blocks.len());
        for blk in &func.blocks {
            if color.get(&blk.id).copied().unwrap_or(0) != 0 {
                continue;
            }
            let mut stack: Vec<(BlockId, usize)> = vec![(blk.id, 0)];
            color.insert(blk.id, 1);
            while let Some((cur, idx)) = stack.last_mut() {
                let succs = adj.get(cur).map(|v| v.as_slice()).unwrap_or(&[]);
                if *idx < succs.len() {
                    let next = succs[*idx];
                    *idx += 1;
                    match color.get(&next).copied().unwrap_or(0) {
                        1 => return true,
                        0 => {
                            color.insert(next, 1);
                            stack.push((next, 0));
                        }
                        _ => {}
                    }
                } else {
                    color.insert(*cur, 2);
                    stack.pop();
                }
            }
        }
        false
    }

    fn can_reach_self_in_call_graph(start: &str, call_graph: &CallGraph) -> bool {
        let mut visited: HashSet<&str> = HashSet::new();
        let mut stack: Vec<&str> = Vec::new();
        if let Some(node) = call_graph.nodes.get(start) {
            for callee in &node.callees {
                stack.push(callee.as_str());
            }
        }
        while let Some(cur) = stack.pop() {
            if cur == start {
                return true;
            }
            if !visited.insert(cur) {
                continue;
            }
            if let Some(node) = call_graph.nodes.get(cur) {
                for callee in &node.callees {
                    stack.push(callee.as_str());
                }
            }
        }
        false
    }

    fn intrinsic_effect(name: &str) -> EffectSet {
        fn effect(
            reads_memory: bool,
            writes_memory: bool,
            allocates: bool,
            io: bool,
            concurrency: bool,
        ) -> EffectSet {
            EffectSet {
                reads_memory,
                writes_memory,
                allocates,
                io,
                concurrency,
                can_deopt: false,
            }
        }

        const PURE: EffectSet = EffectSet::PURE;
        const MAY_THROW: EffectSet = EffectSet {
            reads_memory: true,
            writes_memory: false,
            allocates: false,
            io: false,
            concurrency: false,
            can_deopt: true,
        };
        match name {
            // Deterministic total scalar operations (never set runtime error / trap).
            "syntra_math_abs"
            | "syntra_math_abs_f64"
            | "syntra_math_min"
            | "syntra_math_min_f64"
            | "syntra_math_max"
            | "syntra_math_max_f64"
            | "syntra_math_clamp"
            | "syntra_math_clamp_f64"
            | "syntra_str_eq"
            | "syntra_str_contains"
            | "syntra_str_ends_with"
            | "syntra_str_index_of"
            | "syntra_str_is_empty"
            | "syntra_str_len"
            | "syntra_str_scalar_len"
            | "syntra_str_byte_len"
            | "syntra_str_starts_with"
            | "syntra_f64_to_bits"
            | "syntra_bits_to_f64"
            | "syntra_bool_to_i64" => PURE,

            // Operations that may set a catchable runtime error (OOB, invalid parse, negative sqrt/pow).
            "syntra_str_index"
            | "syntra_str_char_code_at"
            | "syntra_str_to_int"
            | "syntra_math_sqrt"
            | "syntra_math_sqrt_f64"
            | "syntra_math_pow"
            | "syntra_math_pow_f64" => MAY_THROW,

            // Console, filesystem, process, environment, clock and entropy effects.
            "syntra_println_int" | "syntra_println_str" | "syntra_print_str" | "syntra_readln" => {
                effect(true, true, true, true, false)
            }
            "syntra_file_read_text"
            | "syntra_file_read_lines"
            | "File_readText"
            | "File_readLines" => effect(true, false, true, true, false),
            "syntra_file_write_text" | "syntra_file_append_text" | "syntra_file_delete" => {
                effect(true, true, false, true, false)
            }
            "syntra_file_exists" | "syntra_file_size" => effect(true, false, false, true, false),
            "syntra_file_canonical_path" => effect(true, false, true, true, false),
            "syntra_system_args" | "syntra_system_getenv" | "syntra_system_getenv_or_null" => {
                effect(true, false, true, true, false)
            }
            "syntra_system_time_ms"
            | "syntra_system_monotonic_ms"
            | "syntra_system_exec"
            | "syntra_system_exec_args"
            | "syntra_system_exit"
            | "syntra_crypto_secure_random" => effect(true, true, true, true, false),

            // Network and server operations may block, mutate connection state, or create workers.
            "syntra_http_serve_reactor"
            | "syntra_tcp_accept"
            | "syntra_tcp_accept_raw"
            | "syntra_tcp_try_accept"
            | "syntra_tcp_listener_set_nonblocking"
            | "syntra_tcp_set_nonblocking"
            | "syntra_tcp_try_read_bytes"
            | "syntra_tcp_try_write_bytes"
            | "syntra_tcp_try_write"
            | "syntra_tcp_start_accept_tls"
            | "syntra_tcp_step_tls_handshake"
            | "syntra_tcp_tls_pending_interest"
            | "syntra_iopoller_new"
            | "syntra_iopoller_backend"
            | "syntra_iopoller_register_listener"
            | "syntra_iopoller_register_stream"
            | "syntra_iopoller_modify_stream"
            | "syntra_iopoller_deregister_listener"
            | "syntra_iopoller_deregister_stream"
            | "syntra_iopoller_poll"
            | "syntra_iopoller_wake"
            | "syntra_iopoller_close"
            | "syntra_tcp_close"
            | "syntra_tcp_listener_close"
            | "syntra_tcp_connect"
            | "syntra_tcp_connect_tls"
            | "syntra_tcp_connect_tls_ca"
            | "syntra_tcp_start_tls"
            | "syntra_tcp_start_tls_ca"
            | "syntra_tcp_accept_tls"
            | "syntra_tcp_listen"
            | "syntra_tcp_listen_tls"
            | "syntra_tcp_listener_port"
            | "syntra_tcp_read"
            | "syntra_tcp_read_bytes"
            | "syntra_tcp_read_ws_frame"
            | "syntra_tcp_read_ws_client_frame"
            | "syntra_tcp_read_ws_binary_frame"
            | "syntra_tcp_read_ws_client_binary_frame"
            | "syntra_tcp_write"
            | "syntra_tcp_write_bytes"
            | "syntra_tcp_write_ws_client_frame"
            | "syntra_tcp_write_ws_frame"
            | "syntra_tcp_write_ws_binary_frame"
            | "syntra_tcp_write_ws_client_binary_frame"
            | "syntra_tcp_write_ws_ping"
            | "syntra_tcp_write_ws_pong"
            | "syntra_tcp_write_ws_close" => effect(true, true, true, true, true),

            // Tasks, channels and thread pools have synchronization and scheduling effects.
            "syntra_task_spawn"
            | "syntra_task_spawn_closure"
            | "syntra_task_spawn_n"
            | "syntra_task_join"
            | "syntra_task_sleep"
            | "syntra_channel_close"
            | "syntra_channel_len"
            | "syntra_channel_new"
            | "syntra_channel_recv"
            | "syntra_channel_select"
            | "syntra_channel_send"
            | "syntra_channel_try_recv"
            | "syntra_channel_try_send"
            | "syntra_threadpool_new"
            | "syntra_threadpool_shutdown"
            | "syntra_threadpool_submit"
            | "syntra_threadpool_submit_closure" => effect(true, true, true, false, true),

            "syntra_closure_new" => effect(false, false, true, false, false),
            "syntra_invoke_fn0"
            | "syntra_invoke_fn1"
            | "syntra_invoke_fn2"
            | "syntra_invoke_fn3"
            | "syntra_invoke_fn4"
            | "syntra_invoke_fn5"
            | "syntra_invoke_fn6"
            | "syntra_invoke_fn_var" => effect(true, true, true, true, true),
            "syntra_static_get" => effect(true, false, false, false, false),
            "syntra_static_set" => effect(false, true, false, false, false),
            "syntra_obj_get_type" | "syntra_any_str_eq" => effect(true, false, false, false, false),
            "syntra_obj_to_str" | "syntra_str_to_chars" => effect(true, false, true, false, false),

            // Mutable collections and arena management.
            "syntra_array_join"
            | "syntra_array_min"
            | "syntra_array_min_f64"
            | "syntra_array_max"
            | "syntra_array_max_f64"
            | "syntra_map_has"
            | "syntra_map_get"
            | "syntra_map_get_float"
            | "syntra_map_get_string"
            | "syntra_map_keys"
            | "syntra_map_len"
            | "syntra_map_values" => effect(true, false, true, false, false),
            "syntra_array_push"
            | "syntra_array_set_len"
            | "syntra_map_clear"
            | "syntra_map_remove"
            | "syntra_map_set"
            | "syntra_map_set_string"
            | "syntra_map_set_string_slice"
            | "syntra_map_set_float"
            | "syntra_map_set_bool"
            | "syntra_map_set_map"
            | "syntra_map_set_array"
            | "syntra_map_set_reference" => effect(true, true, true, false, false),
            "syntra_map_new" | "syntra_arena_create" => effect(true, true, true, false, false),
            "syntra_arena_alloc"
            | "syntra_arena_bytes_allocated"
            | "syntra_arena_destroy"
            | "syntra_arena_reset" => effect(true, true, true, false, false),

            // Runtime error state is shared mutable state; formatting and parsing allocate strings.
            "syntra_clear_error" => effect(true, true, false, false, false),
            "syntra_set_error"
            | "syntra_set_typed_error"
            | "syntra_throw_error"
            | "syntra_rethrow_error"
            | "syntra_trace_push"
            | "syntra_error_with_code"
            | "syntra_error_with_cause" => effect(true, true, true, false, false),
            "syntra_get_error"
            | "syntra_get_error_obj"
            | "syntra_has_error"
            | "syntra_error_has_cause"
            | "syntra_obj_is_instance" => effect(true, false, false, false, false),
            "syntra_error_new"
            | "syntra_error_wrap"
            | "syntra_error_to_string"
            | "syntra_stack_frame_to_string" => effect(true, false, true, false, false),
            "syntra_print_unhandled_error" => effect(true, false, false, true, false),
            "syntra_any_to_str"
            | "syntra_bool_to_str"
            | "syntra_concat_str"
            | "syntra_concat_str_new"
            | "syntra_concat_str3"
            | "syntra_concat_str4"
            | "syntra_concat_str_n"
            | "syntra_concat_str_append3"
            | "syntra_concat_str_append4"
            | "syntra_float_to_str"
            | "syntra_int_to_str"
            | "syntra_str_char_at"
            | "syntra_str_replace"
            | "syntra_str_slice"
            | "syntra_str_split"
            | "syntra_str_to_lower"
            | "syntra_str_to_upper"
            | "syntra_str_trim"
            | "syntra_string_from_char_code"
            | "syntra_json_parse"
            | "syntra_json_parse_array_root"
            | "syntra_json_parse_value_root"
            | "syntra_json_stringify"
            | "syntra_json_stringify_int"
            | "syntra_json_stringify_float"
            | "syntra_json_stringify_bool"
            | "syntra_json_stringify_str"
            | "syntra_json_stringify_array"
            | "syntra_json_stringify_object"
            | "syntra_json_stringify_unsupported"
            | "syntra_schema_describe"
            | "syntra_system_arch"
            | "syntra_ws_compute_accept"
            | "syntra_crypto_sha256" => effect(true, false, true, false, false),
            "syntra_free" => effect(true, true, false, false, false),
            "syntra_schema_register"
            | "syntra_class_layout_register"
            | "syntra_class_register_parent"
            | "syntra_obj_set_type" => effect(true, true, true, false, false),

            // Unknown foreign/runtime calls are conservatively effectful. This prevents a new
            // intrinsic from being reported as deterministic pure before its contract is added.
            _ => Self::unknown_effect(),
        }
    }

    fn unknown_effect() -> EffectSet {
        EffectSet {
            reads_memory: true,
            writes_memory: true,
            allocates: true,
            io: true,
            concurrency: true,
            can_deopt: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::EffectAnalyzer;
    use crate::CallGraph;
    use syntra_sir::lower_and_verify;
    use syntra_syntax::parse;

    #[test]
    fn classifies_clock_network_file_and_concurrency_intrinsics_explicitly() {
        let source = r#"
func clock(): int { return System.timeMs(); }
func network(): int {
    TcpStream stream = TcpStream.connect("127.0.0.1", 80);
    stream.close();
    return 0;
}
func file_read(): string { return File.readText("missing.txt"); }
func spawn_work(): Task { return Task.spawn(() => { return 1; }); }
"#;
        let program = parse(source).expect("test source should parse");
        let module = lower_and_verify(&program).expect("test source should lower");
        let report = EffectAnalyzer::analyze_module(&module, &CallGraph::build(&module));

        assert!(report.get_effects("clock").io);
        assert!(!report.is_function_pure("clock"));
        assert!(report.get_effects("network").io);
        assert!(report.get_effects("network").concurrency);
        assert!(report.get_effects("file_read").io);
        assert!(report.get_effects("spawn_work").concurrency);
    }

    #[test]
    fn unknown_external_calls_are_conservatively_effectful() {
        let effect = EffectAnalyzer::intrinsic_effect("future_runtime_intrinsic");
        assert!(!effect.is_pure());
        assert!(effect.io);
        assert!(effect.concurrency);
        assert!(effect.writes_memory);
    }
}
