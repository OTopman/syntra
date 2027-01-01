use std::collections::{HashMap, HashSet};
use syntra_diagnostics::{Diagnostic, Span};
use syntra_syntax::ast::*;

#[derive(Debug, Clone, PartialEq, Eq)]
enum ValueOrigin {
    General,
    ArenaHandle {
        id: u64,
    },
    ArenaAlloc {
        arena_id: u64,
        arena_var: String,
    },
    ScopedArenaAlloc {
        scope_depth: usize,
    },
    OwnedHandle {
        kind: &'static str,
        id: u64,
    },
    /// Closure value that captured one or more non-Send values (arenas, arena refs, or owned handles).
    ClosureCaptures {
        non_send_vars: Vec<String>,
        captured_arena: Option<Box<ValueOrigin>>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum VarState {
    Live(ValueOrigin),
    Invalidated(String),
}

#[derive(Debug, Clone)]
struct ScopeEnv {
    vars: HashMap<String, VarState>,
    decl_depth: HashMap<String, usize>,
    arena_decl_depth: HashMap<u64, usize>,
    scope_depth: usize,
    scoped_arena_params: HashMap<u64, usize>,
    concurrent_capture_forbidden: bool,
}

impl ScopeEnv {
    fn new() -> Self {
        Self {
            vars: HashMap::new(),
            decl_depth: HashMap::new(),
            arena_decl_depth: HashMap::new(),
            scope_depth: 0,
            scoped_arena_params: HashMap::new(),
            concurrent_capture_forbidden: false,
        }
    }

    fn declare(&mut self, name: String, state: VarState) {
        if let VarState::Live(ValueOrigin::ArenaHandle { id }) = &state {
            self.arena_decl_depth.entry(*id).or_insert(self.scope_depth);
        }
        self.decl_depth.insert(name.clone(), self.scope_depth);
        self.vars.insert(name, state);
    }

    fn arena_depth(&self, arena_id: u64, arena_var: &str) -> usize {
        self.arena_decl_depth
            .get(&arena_id)
            .copied()
            .or_else(|| self.decl_depth.get(arena_var).copied())
            .unwrap_or(0)
    }

    fn merge_branches(before: &Self, a: &Self, b: &Self) -> Self {
        let mut merged = before.clone();
        for (id, depth) in &a.arena_decl_depth {
            merged.arena_decl_depth.entry(*id).or_insert(*depth);
        }
        for (id, depth) in &b.arena_decl_depth {
            merged.arena_decl_depth.entry(*id).or_insert(*depth);
        }
        for key in before.vars.keys() {
            let sa = a.vars.get(key);
            let sb = b.vars.get(key);
            let state = match (sa, sb) {
                (Some(VarState::Invalidated(r)), _) => VarState::Invalidated(r.clone()),
                (_, Some(VarState::Invalidated(r))) => VarState::Invalidated(r.clone()),
                (Some(VarState::Live(oa)), Some(VarState::Live(ob))) => {
                    VarState::Live(combine_origin(oa, ob, &merged))
                }
                (Some(s), None) | (None, Some(s)) => s.clone(),
                (None, None) => VarState::Live(ValueOrigin::General),
            };
            merged.vars.insert(key.clone(), state);
        }
        merged
    }
}

fn origin_priority(origin: &ValueOrigin, env: &ScopeEnv) -> (u8, usize) {
    match origin {
        ValueOrigin::ScopedArenaAlloc { scope_depth } => (4, *scope_depth),
        ValueOrigin::ArenaAlloc {
            arena_id,
            arena_var,
        } => (3, env.arena_depth(*arena_id, arena_var)),
        ValueOrigin::ClosureCaptures {
            captured_arena: Some(arena),
            ..
        } => origin_priority(arena, env),
        ValueOrigin::ClosureCaptures { non_send_vars, .. } if !non_send_vars.is_empty() => (2, 0),
        ValueOrigin::ArenaHandle { .. } | ValueOrigin::OwnedHandle { .. } => (1, 0),
        ValueOrigin::ClosureCaptures { .. } | ValueOrigin::General => (0, 0),
    }
}

fn combine_origin(a: &ValueOrigin, b: &ValueOrigin, env: &ScopeEnv) -> ValueOrigin {
    if a == b {
        return a.clone();
    }
    if let (
        ValueOrigin::ClosureCaptures {
            non_send_vars: va,
            captured_arena: aa,
        },
        ValueOrigin::ClosureCaptures {
            non_send_vars: vb,
            captured_arena: ab,
        },
    ) = (a, b)
    {
        let mut merged = va.clone();
        for v in vb {
            if !merged.contains(v) {
                merged.push(v.clone());
            }
        }
        let merged_arena = match (aa, ab) {
            (Some(x), Some(y)) => Some(Box::new(combine_origin(x, y, env))),
            (Some(x), None) => Some(x.clone()),
            (None, Some(y)) => Some(y.clone()),
            (None, None) => None,
        };
        return ValueOrigin::ClosureCaptures {
            non_send_vars: merged,
            captured_arena: merged_arena,
        };
    }
    if origin_priority(a, env) >= origin_priority(b, env) {
        a.clone()
    } else {
        b.clone()
    }
}

fn extract_arena_origin(origin: &ValueOrigin) -> Option<&ValueOrigin> {
    match origin {
        ValueOrigin::ArenaAlloc { .. } | ValueOrigin::ScopedArenaAlloc { .. } => Some(origin),
        ValueOrigin::ClosureCaptures {
            captured_arena: Some(inner),
            ..
        } => Some(inner.as_ref()),
        _ => None,
    }
}

fn combine_arena_taint<'a>(
    origins: impl IntoIterator<Item = &'a ValueOrigin>,
    env: &ScopeEnv,
) -> ValueOrigin {
    let mut best = ValueOrigin::General;
    for origin in origins {
        if let Some(arena_origin) = extract_arena_origin(origin) {
            best = combine_origin(&best, arena_origin, env);
        }
    }
    best
}

fn is_primitive_type_ref(ty: &TypeRef) -> bool {
    !ty.is_array
        && ty.array_dims == 0
        && ty.fn_params.is_none()
        && matches!(
            ty.name.as_str(),
            "int"
                | "float"
                | "bool"
                | "void"
                | "i32"
                | "u32"
                | "f32"
                | "c_int"
                | "c_uint"
                | "c_bool"
        )
}

struct DomainVerifier {
    diagnostics: Vec<Diagnostic>,
    emitted_keys: HashSet<(&'static str, usize, usize, String)>,
    next_handle_id: u64,
    /// Functions whose declared return type is a pure primitive (cannot carry an arena object ref).
    primitive_return_fns: HashSet<String>,
    /// Method names known to ALWAYS return a primitive across all declarations in the program.
    primitive_return_methods: HashMap<String, bool>,
    /// Field names known to ALWAYS have a primitive type across all class declarations.
    primitive_fields: HashMap<String, bool>,
}

impl DomainVerifier {
    fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
            emitted_keys: HashSet::new(),
            next_handle_id: 1,
            primitive_return_fns: HashSet::new(),
            primitive_return_methods: HashMap::new(),
            primitive_fields: HashMap::new(),
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_handle_id;
        self.next_handle_id += 1;
        id
    }

    fn emit(&mut self, code: &'static str, message: impl Into<String>, span: Span) {
        let msg = message.into();
        let key = (code, span.start, span.end, msg.clone());
        if self.emitted_keys.insert(key) {
            self.diagnostics.push(Diagnostic::error(code, msg, span));
        }
    }

    fn collect_signatures(&mut self, items: &[Item], ns_prefix: Option<&str>) {
        for item in items {
            match item {
                Item::Function(f) => {
                    let is_prim = f
                        .return_type
                        .as_ref()
                        .map(is_primitive_type_ref)
                        .unwrap_or(true);
                    if is_prim {
                        let full = match ns_prefix {
                            Some(p) => format!("{p}_{}", f.name),
                            None => f.name.clone(),
                        };
                        self.primitive_return_fns.insert(full);
                    }
                }
                Item::Class(cls) => {
                    for member in &cls.members {
                        match member {
                            ClassMember::Method(m) => {
                                let is_prim = m
                                    .func
                                    .return_type
                                    .as_ref()
                                    .map(is_primitive_type_ref)
                                    .unwrap_or(true);
                                self.primitive_return_methods
                                    .entry(m.func.name.clone())
                                    .and_modify(|prev| *prev = *prev && is_prim)
                                    .or_insert(is_prim);
                            }
                            ClassMember::Field(f) => {
                                let is_prim = is_primitive_type_ref(&f.ty);
                                self.primitive_fields
                                    .entry(f.name.clone())
                                    .and_modify(|prev| *prev = *prev && is_prim)
                                    .or_insert(is_prim);
                            }
                            ClassMember::Constructor(_) => {}
                        }
                    }
                }
                Item::Enum(en) => {
                    for m in &en.methods {
                        let is_prim = m
                            .func
                            .return_type
                            .as_ref()
                            .map(is_primitive_type_ref)
                            .unwrap_or(true);
                        self.primitive_return_methods
                            .entry(m.func.name.clone())
                            .and_modify(|prev| *prev = *prev && is_prim)
                            .or_insert(is_prim);
                    }
                }
                Item::Namespace(ns) => {
                    let next = match ns_prefix {
                        Some(p) => format!("{p}_{}", ns.name),
                        None => ns.name.clone(),
                    };
                    self.collect_signatures(&ns.items, Some(&next));
                }
                Item::Import(_) | Item::Interface(_) | Item::ExternFunc(_) => {}
            }
        }
    }

    fn verify_program(&mut self, program: &Program) {
        self.collect_signatures(&program.items, None);
        self.verify_items(&program.items);
    }

    fn verify_items(&mut self, items: &[Item]) {
        for item in items {
            match item {
                Item::Function(f) => self.verify_function(f, false),
                Item::Namespace(ns) => self.verify_items(&ns.items),
                Item::Class(cls) => {
                    for member in &cls.members {
                        match member {
                            ClassMember::Constructor(ctor) => {
                                let mut env = ScopeEnv::new();
                                for p in &ctor.params {
                                    let st = self.param_state(&p.ty);
                                    env.declare(p.name.clone(), st);
                                }
                                self.verify_block(&ctor.body, &mut env);
                            }
                            ClassMember::Method(m) => self.verify_function(&m.func, true),
                            ClassMember::Field(f) => {
                                if let Some(init) = &f.init {
                                    let mut env = ScopeEnv::new();
                                    let origin = self.verify_expr(init, &mut env);
                                    if matches!(
                                        origin,
                                        ValueOrigin::ArenaAlloc { .. }
                                            | ValueOrigin::ScopedArenaAlloc { .. }
                                    ) {
                                        self.emit(
                                            "MEM-023",
                                            format!(
                                                "Arena-allocated value cannot initialize escaping field '{}'",
                                                f.name
                                            ),
                                            f.span,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
                Item::Enum(en) => {
                    for m in &en.methods {
                        self.verify_function(&m.func, true);
                    }
                }
                Item::Import(_) | Item::Interface(_) | Item::ExternFunc(_) => {}
            }
        }
    }

    fn param_state(&mut self, ty: &TypeRef) -> VarState {
        match ty.name.as_str() {
            "Arena" if !ty.is_array && ty.array_dims == 0 => {
                VarState::Live(ValueOrigin::ArenaHandle {
                    id: self.alloc_id(),
                })
            }
            "TcpStream" if !ty.is_array && ty.array_dims == 0 => {
                VarState::Live(ValueOrigin::OwnedHandle {
                    kind: "TcpStream",
                    id: self.alloc_id(),
                })
            }
            "TcpListener" if !ty.is_array && ty.array_dims == 0 => {
                VarState::Live(ValueOrigin::OwnedHandle {
                    kind: "TcpListener",
                    id: self.alloc_id(),
                })
            }
            "File" if !ty.is_array && ty.array_dims == 0 => {
                VarState::Live(ValueOrigin::OwnedHandle {
                    kind: "File",
                    id: self.alloc_id(),
                })
            }
            _ => VarState::Live(ValueOrigin::General),
        }
    }

    fn verify_function(&mut self, func: &FunctionDecl, _is_method: bool) {
        let mut env = ScopeEnv::new();
        env.concurrent_capture_forbidden = func.is_async;
        for p in &func.params {
            let st = self.param_state(&p.ty);
            if func.is_async {
                if let VarState::Live(ref origin) = st {
                    self.check_concurrent_origin(
                        origin,
                        &format!("async fn {}", func.name),
                        p.span,
                    );
                }
            }
            env.declare(p.name.clone(), st);
        }
        self.verify_block(&func.body, &mut env);
    }

    fn verify_block(&mut self, block: &Block, env: &mut ScopeEnv) {
        let saved_keys: HashSet<String> = env.vars.keys().cloned().collect();
        env.scope_depth += 1;
        for stmt in &block.statements {
            self.verify_stmt(stmt, env);
        }
        env.scope_depth -= 1;
        env.vars.retain(|k, _| saved_keys.contains(k));
        env.decl_depth.retain(|k, _| saved_keys.contains(k));
    }

    fn invalidate_arena_allocations(&mut self, env: &mut ScopeEnv, arena_id: u64, reason: &str) {
        let keys: Vec<String> = env.vars.keys().cloned().collect();
        for key in keys {
            if let Some(VarState::Live(ValueOrigin::ArenaAlloc { arena_id: aid, .. })) =
                env.vars.get(&key)
            {
                if *aid == arena_id {
                    env.vars
                        .insert(key, VarState::Invalidated(reason.to_string()));
                }
            }
        }
    }

    fn invalidate_arena_handle_aliases(&mut self, env: &mut ScopeEnv, arena_id: u64, reason: &str) {
        let keys: Vec<String> = env.vars.keys().cloned().collect();
        for key in keys {
            if let Some(VarState::Live(ValueOrigin::ArenaHandle { id })) = env.vars.get(&key) {
                if *id == arena_id {
                    env.vars
                        .insert(key, VarState::Invalidated(reason.to_string()));
                }
            }
        }
    }

    fn invalidate_owned_handle_aliases(
        &mut self,
        env: &mut ScopeEnv,
        handle_id: u64,
        reason: &str,
    ) {
        let keys: Vec<String> = env.vars.keys().cloned().collect();
        for key in keys {
            if let Some(VarState::Live(ValueOrigin::OwnedHandle { id, .. })) = env.vars.get(&key) {
                if *id == handle_id {
                    env.vars
                        .insert(key, VarState::Invalidated(reason.to_string()));
                }
            }
        }
    }

    fn check_concurrent_origin(&mut self, origin: &ValueOrigin, label: &str, span: Span) {
        match origin {
            ValueOrigin::ArenaHandle { .. }
            | ValueOrigin::ArenaAlloc { .. }
            | ValueOrigin::ScopedArenaAlloc { .. } => {
                self.emit(
                    "MEM-002",
                    format!(
                        "Arena or arena-allocated reference cannot cross asynchronous or channel boundary via '{label}' under strict memory domains"
                    ),
                    span,
                );
            }
            ValueOrigin::OwnedHandle { kind, .. } => {
                self.emit(
                    "MEM-002",
                    format!(
                        "Owned {kind} handle cannot cross asynchronous or channel boundary via '{label}' under strict memory domains"
                    ),
                    span,
                );
            }
            ValueOrigin::ClosureCaptures { non_send_vars, .. } if !non_send_vars.is_empty() => {
                self.emit(
                    "MEM-002",
                    format!(
                        "Closure capturing non-thread-safe reference(s) [{}] cannot cross asynchronous or channel boundary via '{label}' under strict memory domains",
                        non_send_vars.join(", ")
                    ),
                    span,
                );
            }
            _ => {}
        }
    }

    fn verify_stmt(&mut self, stmt: &Stmt, env: &mut ScopeEnv) {
        match stmt {
            Stmt::VarDecl {
                ty,
                name,
                init,
                span,
                is_const: _,
            } => {
                let mut init_origin = self.verify_expr(init, env);
                if ty.name == "Arena"
                    && !ty.is_array
                    && ty.array_dims == 0
                    && matches!(init_origin, ValueOrigin::General)
                {
                    init_origin = ValueOrigin::ArenaHandle {
                        id: self.alloc_id(),
                    };
                } else if matches!(ty.name.as_str(), "TcpStream" | "TcpListener" | "File")
                    && !ty.is_array
                    && ty.array_dims == 0
                    && matches!(init_origin, ValueOrigin::General)
                {
                    let kind = match ty.name.as_str() {
                        "TcpStream" => "TcpStream",
                        "TcpListener" => "TcpListener",
                        _ => "File",
                    };
                    init_origin = ValueOrigin::OwnedHandle {
                        kind,
                        id: self.alloc_id(),
                    };
                }
                if matches!(init_origin, ValueOrigin::ScopedArenaAlloc { .. })
                    && env.scoped_arena_params.is_empty()
                {
                    self.emit(
                        "MEM-023",
                        format!(
                            "Variable '{name}' cannot hold a scoped arena value outside its region"
                        ),
                        *span,
                    );
                }
                env.declare(name.clone(), VarState::Live(init_origin));
            }
            Stmt::Assignment {
                target,
                value,
                span,
            } => {
                let rhs_origin = self.verify_expr(value, env);
                match target {
                    Expr::Variable(name, tspan) => {
                        let outer_depth = env.decl_depth.get(name).copied().unwrap_or(0);
                        match extract_arena_origin(&rhs_origin) {
                            Some(ValueOrigin::ScopedArenaAlloc { scope_depth })
                                if outer_depth < *scope_depth =>
                            {
                                self.emit(
                                    "MEM-023",
                                    format!(
                                        "Scoped arena allocation cannot escape into outer variable '{name}'"
                                    ),
                                    *span,
                                );
                            }
                            Some(ValueOrigin::ArenaAlloc {
                                arena_id,
                                arena_var,
                            }) => {
                                let arena_depth = env.arena_depth(*arena_id, arena_var);
                                if outer_depth < arena_depth {
                                    self.emit(
                                        "MEM-023",
                                        format!(
                                            "Allocation from arena '{arena_var}' cannot escape into longer-lived variable '{name}'"
                                        ),
                                        *span,
                                    );
                                }
                            }
                            _ => {}
                        }
                        if env.vars.contains_key(name) {
                            env.vars.insert(name.clone(), VarState::Live(rhs_origin));
                        } else {
                            let _ = tspan;
                        }
                    }
                    Expr::MemberAccess { object, member, .. } => {
                        let _ = self.verify_expr(object, env);
                        if extract_arena_origin(&rhs_origin).is_some() {
                            self.emit(
                                "MEM-023",
                                format!(
                                    "Arena-allocated value cannot be stored into escaping field '.{member}'"
                                ),
                                *span,
                            );
                        }
                    }
                    Expr::Index { array, index, .. } => {
                        let _ = self.verify_expr(array, env);
                        let _ = self.verify_expr(index, env);
                        if let Some(arena_origin) = extract_arena_origin(&rhs_origin).cloned() {
                            if let Expr::Variable(arr_name, _) = array.as_ref() {
                                let arr_depth = env.decl_depth.get(arr_name).copied().unwrap_or(0);
                                match &arena_origin {
                                    ValueOrigin::ScopedArenaAlloc { scope_depth }
                                        if arr_depth < *scope_depth =>
                                    {
                                        self.emit(
                                            "MEM-023",
                                            format!(
                                                "Scoped arena allocation cannot be stored into outer container '{arr_name}'"
                                            ),
                                            *span,
                                        );
                                    }
                                    ValueOrigin::ArenaAlloc {
                                        arena_id,
                                        arena_var,
                                    } if arr_depth < env.arena_depth(*arena_id, arena_var) => {
                                        self.emit(
                                            "MEM-023",
                                            format!(
                                                "Allocation from '{arena_var}' cannot be stored into longer-lived container '{arr_name}'"
                                            ),
                                            *span,
                                        );
                                    }
                                    _ => {}
                                }
                                // Taint same-scope container so returning/sending/post-reset use is caught!
                                if let Some(VarState::Live(cur)) = env.vars.get(arr_name).cloned() {
                                    let combined = combine_origin(&cur, &arena_origin, env);
                                    env.vars.insert(arr_name.clone(), VarState::Live(combined));
                                }
                            } else {
                                // Storing arena ref into a field/expression container escapes!
                                self.emit(
                                    "MEM-023",
                                    "Arena-allocated value cannot be stored into non-local container",
                                    *span,
                                );
                            }
                        }
                    }
                    other => {
                        let _ = self.verify_expr(other, env);
                    }
                }
            }
            Stmt::CompoundAssign { target, value, .. } => {
                let _ = self.verify_expr(target, env);
                let _ = self.verify_expr(value, env);
            }
            Stmt::Break { .. } | Stmt::Continue { .. } => {}
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                let _ = self.verify_expr(condition, env);
                let before = env.clone();
                let mut then_env = env.clone();
                self.verify_block(then_branch, &mut then_env);
                if let Some(eb) = else_branch {
                    let mut else_env = before.clone();
                    self.verify_block(eb, &mut else_env);
                    *env = ScopeEnv::merge_branches(&before, &then_env, &else_env);
                } else {
                    *env = ScopeEnv::merge_branches(&before, &then_env, &before);
                }
            }
            Stmt::While {
                condition, body, ..
            } => {
                // 2-pass fixpoint analysis: detects cross-iteration use-after-reset/destroy/close.
                let _ = self.verify_expr(condition, env);
                let before = env.clone();
                let mut iter1_env = before.clone();
                self.verify_block(body, &mut iter1_env);
                let merged1 = ScopeEnv::merge_branches(&before, &iter1_env, &before);
                if merged1.vars != before.vars {
                    let mut iter2_env = merged1.clone();
                    let _ = self.verify_expr(condition, &mut iter2_env);
                    self.verify_block(body, &mut iter2_env);
                    *env = ScopeEnv::merge_branches(&before, &iter2_env, &merged1);
                } else {
                    *env = merged1;
                }
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                ..
            } => {
                let saved_keys: HashSet<String> = env.vars.keys().cloned().collect();
                env.scope_depth += 1;
                if let Some(i) = init {
                    self.verify_stmt(i, env);
                }
                if let Some(c) = condition {
                    let _ = self.verify_expr(c, env);
                }
                let before = env.clone();
                let mut iter1_env = before.clone();
                self.verify_block(body, &mut iter1_env);
                if let Some(u) = update {
                    self.verify_stmt(u, &mut iter1_env);
                }
                let merged1 = ScopeEnv::merge_branches(&before, &iter1_env, &before);
                if merged1.vars != before.vars {
                    let mut iter2_env = merged1.clone();
                    if let Some(c) = condition {
                        let _ = self.verify_expr(c, &mut iter2_env);
                    }
                    self.verify_block(body, &mut iter2_env);
                    if let Some(u) = update {
                        self.verify_stmt(u, &mut iter2_env);
                    }
                    *env = ScopeEnv::merge_branches(&before, &iter2_env, &merged1);
                } else {
                    *env = merged1;
                }
                env.scope_depth -= 1;
                env.vars.retain(|k, _| saved_keys.contains(k));
                env.decl_depth.retain(|k, _| saved_keys.contains(k));
            }
            Stmt::ForIn {
                item_name,
                iterable,
                body,
                ..
            } => {
                let iter_origin = self.verify_expr(iterable, env);
                let saved_keys: HashSet<String> = env.vars.keys().cloned().collect();
                env.scope_depth += 1;
                let item_origin = match iter_origin {
                    ValueOrigin::ArenaAlloc { .. } | ValueOrigin::ScopedArenaAlloc { .. } => {
                        iter_origin
                    }
                    _ => ValueOrigin::General,
                };
                env.declare(item_name.clone(), VarState::Live(item_origin));
                let before = env.clone();
                let mut iter1_env = before.clone();
                self.verify_block(body, &mut iter1_env);
                let merged1 = ScopeEnv::merge_branches(&before, &iter1_env, &before);
                if merged1.vars != before.vars {
                    let mut iter2_env = merged1.clone();
                    self.verify_block(body, &mut iter2_env);
                    *env = ScopeEnv::merge_branches(&before, &iter2_env, &merged1);
                } else {
                    *env = merged1;
                }
                env.scope_depth -= 1;
                env.vars.retain(|k, _| saved_keys.contains(k));
                env.decl_depth.retain(|k, _| saved_keys.contains(k));
            }
            Stmt::Return { value, span } => {
                if let Some(v) = value {
                    let origin = self.verify_expr(v, env);
                    if extract_arena_origin(&origin).is_some() {
                        self.emit(
                            "MEM-023",
                            "Arena-allocated reference (or closure capturing one) cannot escape via 'return' under strict memory domains",
                            *span,
                        );
                    }
                }
            }
            Stmt::TryCatch {
                try_block,
                catches,
                finally_block,
                ..
            } => {
                let before = env.clone();
                let mut try_env = env.clone();
                self.verify_block(try_block, &mut try_env);
                if !catches.is_empty() {
                    // Any invalidation or arena taint that occurred before a throw in `try_block`
                    // may already be in effect upon entering any `catch` block.
                    let mut merged = try_env.clone();
                    for clause in catches {
                        let mut catch_env = ScopeEnv::merge_branches(&before, &try_env, &before);
                        if let Some(cp) = &clause.param {
                            catch_env.declare(cp.clone(), VarState::Live(ValueOrigin::General));
                        }
                        self.verify_block(&clause.body, &mut catch_env);
                        merged = ScopeEnv::merge_branches(&before, &merged, &catch_env);
                    }
                    *env = merged;
                } else {
                    *env = try_env;
                }
                if let Some(fb) = finally_block {
                    self.verify_block(fb, env);
                }
            }
            Stmt::Throw { expr, span } => {
                if let Some(e) = expr {
                    let origin = self.verify_expr(e, env);
                    if extract_arena_origin(&origin).is_some() {
                        self.emit(
                            "MEM-023",
                            "Arena-allocated reference cannot escape via 'throw' under strict memory domains",
                            *span,
                        );
                    }
                }
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                let _ = self.verify_match(scrutinee, arms, env);
            }
            Stmt::Expr { expr, .. } => {
                let _ = self.verify_expr(expr, env);
            }
        }
    }

    fn verify_expr(&mut self, expr: &Expr, env: &mut ScopeEnv) -> ValueOrigin {
        match expr {
            Expr::Integer(_, _)
            | Expr::Float(_, _)
            | Expr::StringLit(_, _)
            | Expr::BoolLit(_, _)
            | Expr::Null(_)
            | Expr::GenericMember { .. }
            | Expr::This(_)
            | Expr::Super(_) => ValueOrigin::General,
            Expr::Variable(name, span) => match env.vars.get(name).cloned() {
                Some(VarState::Invalidated(reason)) => {
                    self.emit(
                        "MEM-014",
                        format!("Use of invalidated reference or handle '{name}' ({reason})"),
                        *span,
                    );
                    ValueOrigin::General
                }
                Some(VarState::Live(origin)) => origin,
                None => ValueOrigin::General,
            },
            Expr::Binary { left, right, .. } => {
                let _ = self.verify_expr(left, env);
                let _ = self.verify_expr(right, env);
                ValueOrigin::General
            }
            Expr::Unary { expr: inner, .. } => {
                let _ = self.verify_expr(inner, env);
                ValueOrigin::General
            }
            Expr::MemberAccess { object, member, .. }
            | Expr::SafeMemberAccess { object, member, .. } => {
                let obj_origin = self.verify_expr(object, env);
                let is_prim = self.primitive_fields.get(member).copied().unwrap_or(false)
                    || matches!(member.as_str(), "length" | "len" | "size");
                if is_prim {
                    ValueOrigin::General
                } else if let Some(arena_origin) = extract_arena_origin(&obj_origin) {
                    arena_origin.clone()
                } else {
                    ValueOrigin::General
                }
            }
            Expr::SafeCall {
                object,
                member,
                args,
                ..
            } => {
                let obj_origin = self.verify_expr(object, env);
                let arg_origins: Vec<ValueOrigin> =
                    args.iter().map(|a| self.verify_expr(a, env)).collect();
                let is_prim = self
                    .primitive_return_methods
                    .get(member)
                    .copied()
                    .unwrap_or(false);
                if is_prim {
                    ValueOrigin::General
                } else {
                    combine_arena_taint(std::iter::once(&obj_origin).chain(arg_origins.iter()), env)
                }
            }
            Expr::SafeIndex { array, index, .. } => {
                let arr_origin = self.verify_expr(array, env);
                let _ = self.verify_expr(index, env);
                if matches!(
                    arr_origin,
                    ValueOrigin::ArenaAlloc { .. } | ValueOrigin::ScopedArenaAlloc { .. }
                ) {
                    arr_origin
                } else {
                    ValueOrigin::General
                }
            }
            Expr::NullCoalesce { left, right, .. } => {
                let lo = self.verify_expr(left, env);
                let ro = self.verify_expr(right, env);
                combine_origin(&lo, &ro, env)
            }
            Expr::NonNullAssert { expr: inner, .. } => self.verify_expr(inner, env),
            Expr::Match {
                scrutinee, arms, ..
            } => self.verify_match(scrutinee, arms, env),
            Expr::ArrayLit { elements, .. } => {
                let origins: Vec<ValueOrigin> = elements
                    .iter()
                    .map(|el| self.verify_expr(el, env))
                    .collect();
                combine_arena_taint(origins.iter(), env)
            }
            Expr::Index { array, index, .. } => {
                let arr_origin = self.verify_expr(array, env);
                let _ = self.verify_expr(index, env);
                if matches!(
                    arr_origin,
                    ValueOrigin::ArenaAlloc { .. } | ValueOrigin::ScopedArenaAlloc { .. }
                ) {
                    arr_origin
                } else {
                    ValueOrigin::General
                }
            }
            Expr::Await { expr: inner, .. } => {
                let _ = self.verify_expr(inner, env);
                ValueOrigin::General
            }
            Expr::New {
                class_name, args, ..
            } => {
                let arg_origins: Vec<ValueOrigin> =
                    args.iter().map(|a| self.verify_expr(a, env)).collect();
                match class_name.as_str() {
                    "Arena" => ValueOrigin::ArenaHandle {
                        id: self.alloc_id(),
                    },
                    "TcpStream" => ValueOrigin::OwnedHandle {
                        kind: "TcpStream",
                        id: self.alloc_id(),
                    },
                    "TcpListener" => ValueOrigin::OwnedHandle {
                        kind: "TcpListener",
                        id: self.alloc_id(),
                    },
                    "File" => ValueOrigin::OwnedHandle {
                        kind: "File",
                        id: self.alloc_id(),
                    },
                    _ => combine_arena_taint(arg_origins.iter(), env),
                }
            }
            Expr::Lambda {
                params,
                body_expr,
                body_block,
                span,
            } => self.verify_lambda(
                params,
                body_expr.as_deref(),
                body_block.as_ref(),
                env,
                false,
                None,
                *span,
            ),
            Expr::Call { callee, args, span } => {
                // Static Arena.create / Arena.scoped / Task.spawn* / TcpStream.connect* / TcpListener.listen
                if let Expr::MemberAccess { object, member, .. } = callee.as_ref() {
                    if let Expr::Variable(cls, _) = object.as_ref() {
                        if cls == "System" && member == "free" {
                            for a in args {
                                let ao = self.verify_expr(a, env);
                                if extract_arena_origin(&ao).is_some()
                                    || matches!(ao, ValueOrigin::ArenaHandle { .. })
                                {
                                    self.emit(
                                        "MEM-024",
                                        "Cannot call System.free on an arena or arena-allocated reference under strict memory domains",
                                        a.span(),
                                    );
                                }
                                if let Expr::Variable(vname, _) = a {
                                    if env.vars.contains_key(vname) {
                                        env.vars.insert(
                                            vname.clone(),
                                            VarState::Invalidated(
                                                "reference was explicitly freed via System.free"
                                                    .to_string(),
                                            ),
                                        );
                                    }
                                }
                            }
                            return ValueOrigin::General;
                        }
                        if cls == "Arena" && member == "create" {
                            for a in args {
                                let _ = self.verify_expr(a, env);
                            }
                            return ValueOrigin::ArenaHandle {
                                id: self.alloc_id(),
                            };
                        }
                        if cls == "Arena" && member == "scoped" {
                            if let Some(Expr::Lambda {
                                params,
                                body_expr,
                                body_block,
                                span: lspan,
                            }) = args.first()
                            {
                                let arena_param = params.first().map(|p| p.name.clone());
                                let _ = self.verify_lambda(
                                    params,
                                    body_expr.as_deref(),
                                    body_block.as_ref(),
                                    env,
                                    false,
                                    arena_param.as_deref(),
                                    *lspan,
                                );
                                return ValueOrigin::General;
                            }
                        }
                        if cls == "Task" && member.starts_with("spawn") {
                            for (idx, a) in args.iter().enumerate() {
                                if idx == 0 {
                                    if let Expr::Lambda {
                                        params,
                                        body_expr,
                                        body_block,
                                        span: lspan,
                                    } = a
                                    {
                                        let _ = self.verify_lambda(
                                            params,
                                            body_expr.as_deref(),
                                            body_block.as_ref(),
                                            env,
                                            true,
                                            None,
                                            *lspan,
                                        );
                                        continue;
                                    }
                                }
                                let ao = self.verify_expr(a, env);
                                self.check_concurrent_origin(
                                    &ao,
                                    &format!("Task.{member}"),
                                    a.span(),
                                );
                            }
                            return ValueOrigin::General;
                        }
                        if cls == "TcpStream"
                            && matches!(
                                member.as_str(),
                                "connect" | "connectTls" | "connectTlsWithCa"
                            )
                        {
                            for a in args {
                                let _ = self.verify_expr(a, env);
                            }
                            return ValueOrigin::OwnedHandle {
                                kind: "TcpStream",
                                id: self.alloc_id(),
                            };
                        }
                        if cls == "TcpListener" && matches!(member.as_str(), "listen" | "listenTls")
                        {
                            for a in args {
                                let _ = self.verify_expr(a, env);
                            }
                            return ValueOrigin::OwnedHandle {
                                kind: "TcpListener",
                                id: self.alloc_id(),
                            };
                        }
                    }

                    // Instance calls on arena handles / containers / owned handles
                    let obj_name = if let Expr::Variable(name, _) = object.as_ref() {
                        Some(name.clone())
                    } else {
                        None
                    };
                    let obj_origin = self.verify_expr(object, env);

                    if member == "submit" {
                        for (idx, a) in args.iter().enumerate() {
                            if idx == 0 {
                                if let Expr::Lambda {
                                    params,
                                    body_expr,
                                    body_block,
                                    span: lspan,
                                } = a
                                {
                                    let _ = self.verify_lambda(
                                        params,
                                        body_expr.as_deref(),
                                        body_block.as_ref(),
                                        env,
                                        true,
                                        None,
                                        *lspan,
                                    );
                                    continue;
                                }
                            }
                            let ao = self.verify_expr(a, env);
                            self.check_concurrent_origin(&ao, "ThreadPool.submit", a.span());
                        }
                        return ValueOrigin::General;
                    }

                    let arg_origins: Vec<ValueOrigin> =
                        args.iter().map(|a| self.verify_expr(a, env)).collect();

                    if matches!(member.as_str(), "send" | "trySend") {
                        for (a, ao) in args.iter().zip(arg_origins.iter()) {
                            self.check_concurrent_origin(
                                ao,
                                &format!("Channel.{member}"),
                                a.span(),
                            );
                        }
                    }

                    if member == "alloc" {
                        if let ValueOrigin::ArenaHandle { id } = obj_origin {
                            if let Some(&depth) = env.scoped_arena_params.get(&id) {
                                return ValueOrigin::ScopedArenaAlloc { scope_depth: depth };
                            }
                            return ValueOrigin::ArenaAlloc {
                                arena_id: id,
                                arena_var: obj_name.unwrap_or_else(|| "arena".to_string()),
                            };
                        }
                    }

                    if member == "reset" {
                        if let ValueOrigin::ArenaHandle { id } = obj_origin {
                            self.invalidate_arena_allocations(
                                env,
                                id,
                                "arena allocations were reset",
                            );
                        }
                    }

                    if member == "destroy" {
                        if let ValueOrigin::ArenaHandle { id } = obj_origin {
                            self.invalidate_arena_allocations(
                                env,
                                id,
                                "parent arena was destroyed",
                            );
                            self.invalidate_arena_handle_aliases(env, id, "arena was destroyed");
                        }
                    }

                    if member == "close" {
                        if let ValueOrigin::OwnedHandle { kind, id } = obj_origin {
                            self.invalidate_owned_handle_aliases(
                                env,
                                id,
                                &format!("{kind} handle was closed"),
                            );
                        }
                    }

                    if matches!(member.as_str(), "push" | "set") {
                        for ao in &arg_origins {
                            if let Some(arena_origin) = extract_arena_origin(ao).cloned() {
                                if let Some(ref container_name) = obj_name {
                                    let container_depth =
                                        env.decl_depth.get(container_name).copied().unwrap_or(0);
                                    match &arena_origin {
                                        ValueOrigin::ScopedArenaAlloc { scope_depth }
                                            if container_depth < *scope_depth =>
                                        {
                                            self.emit(
                                                "MEM-023",
                                                format!(
                                                    "Scoped arena allocation cannot escape into outer container '{container_name}'"
                                                ),
                                                *span,
                                            );
                                        }
                                        ValueOrigin::ArenaAlloc {
                                            arena_id,
                                            arena_var,
                                        } if container_depth
                                            < env.arena_depth(*arena_id, arena_var) =>
                                        {
                                            self.emit(
                                                "MEM-023",
                                                format!(
                                                    "Allocation from '{arena_var}' cannot escape into longer-lived container '{container_name}'"
                                                ),
                                                *span,
                                            );
                                        }
                                        _ => {}
                                    }
                                    // Propagate arena taint into same-scope container!
                                    if let Some(VarState::Live(cur)) =
                                        env.vars.get(container_name).cloned()
                                    {
                                        let combined = combine_origin(&cur, &arena_origin, env);
                                        env.vars.insert(
                                            container_name.clone(),
                                            VarState::Live(combined),
                                        );
                                    }
                                } else {
                                    self.emit(
                                        "MEM-023",
                                        "Arena-allocated value cannot be inserted into non-local container",
                                        *span,
                                    );
                                }
                            }
                        }
                    }

                    // Built-in & known primitive-returning methods cannot return arena object refs.
                    let is_known_primitive_method = matches!(
                        member.as_str(),
                        "allocatedBytes"
                            | "length"
                            | "len"
                            | "size"
                            | "isEmpty"
                            | "has"
                            | "contains"
                            | "indexOf"
                            | "startsWith"
                            | "endsWith"
                            | "charCodeAt"
                            | "byteLength"
                            | "toInt"
                            | "push"
                            | "set"
                            | "reset"
                            | "destroy"
                            | "close"
                            | "clear"
                            | "write"
                            | "writeBytes"
                    ) || self
                        .primitive_return_methods
                        .get(member)
                        .copied()
                        .unwrap_or(false);

                    if !is_known_primitive_method {
                        let taint = combine_arena_taint(
                            std::iter::once(&obj_origin).chain(arg_origins.iter()),
                            env,
                        );
                        if !matches!(taint, ValueOrigin::General) {
                            return taint;
                        }
                    }

                    return ValueOrigin::General;
                }

                let callee_origin = self.verify_expr(callee, env);
                let arg_origins: Vec<ValueOrigin> =
                    args.iter().map(|a| self.verify_expr(a, env)).collect();

                let fn_is_primitive = if let Expr::Variable(fn_name, _) = callee.as_ref() {
                    matches!(
                        fn_name.as_str(),
                        "println" | "print" | "abs" | "min" | "max"
                    ) || self.primitive_return_fns.contains(fn_name)
                } else {
                    false
                };

                if !fn_is_primitive {
                    let taint = combine_arena_taint(
                        std::iter::once(&callee_origin).chain(arg_origins.iter()),
                        env,
                    );
                    if !matches!(taint, ValueOrigin::General) {
                        return taint;
                    }
                }
                ValueOrigin::General
            }
        }
    }

    fn bind_pattern_origins(pat: &Pattern, scrut_origin: &ValueOrigin, env: &mut ScopeEnv) {
        match pat {
            Pattern::Binding(name, _) => {
                env.declare(name.clone(), VarState::Live(scrut_origin.clone()));
            }
            Pattern::EnumVariant { bindings, .. } => {
                let payload_origin = extract_arena_origin(scrut_origin)
                    .cloned()
                    .unwrap_or(ValueOrigin::General);
                for b in bindings {
                    if let PatternBinding::Ident(name, _) = b {
                        env.declare(name.clone(), VarState::Live(payload_origin.clone()));
                    }
                }
            }
            _ => {}
        }
    }

    fn verify_match(
        &mut self,
        scrutinee: &Expr,
        arms: &[MatchArm],
        env: &mut ScopeEnv,
    ) -> ValueOrigin {
        let scrut_origin = self.verify_expr(scrutinee, env);
        let before = env.clone();
        let mut merged_env: Option<ScopeEnv> = None;
        let mut combined_result = ValueOrigin::General;

        for arm in arms {
            let mut arm_env = before.clone();
            arm_env.scope_depth += 1;
            for pat in &arm.patterns {
                Self::bind_pattern_origins(pat, &scrut_origin, &mut arm_env);
            }
            if let Some(guard) = &arm.guard {
                let _ = self.verify_expr(guard, &mut arm_env);
            }
            let arm_origin = match &arm.body {
                MatchArmBody::Expr(e) => self.verify_expr(e, &mut arm_env),
                MatchArmBody::Block {
                    stmts, tail_expr, ..
                } => {
                    for s in stmts {
                        self.verify_stmt(s, &mut arm_env);
                    }
                    if let Some(tail) = tail_expr {
                        self.verify_expr(tail, &mut arm_env)
                    } else {
                        ValueOrigin::General
                    }
                }
            };
            combined_result = combine_origin(&combined_result, &arm_origin, &arm_env);
            merged_env = Some(match merged_env {
                None => ScopeEnv::merge_branches(&before, &arm_env, &before),
                Some(prev) => ScopeEnv::merge_branches(&before, &prev, &arm_env),
            });
        }

        if let Some(m) = merged_env {
            *env = m;
        }
        combined_result
    }

    #[allow(clippy::too_many_arguments)]
    fn verify_lambda(
        &mut self,
        params: &[Param],
        body_expr: Option<&Expr>,
        body_block: Option<&Block>,
        outer_env: &mut ScopeEnv,
        is_concurrent: bool,
        scoped_arena_param: Option<&str>,
        span: Span,
    ) -> ValueOrigin {
        let effective_concurrent = is_concurrent || outer_env.concurrent_capture_forbidden;
        let mut lambda_env = outer_env.clone();
        lambda_env.concurrent_capture_forbidden = effective_concurrent;
        lambda_env.scope_depth += 1;
        let closure_depth = lambda_env.scope_depth;
        for p in params {
            let st = if Some(p.name.as_str()) == scoped_arena_param {
                let id = self.alloc_id();
                lambda_env.scoped_arena_params.insert(id, closure_depth);
                VarState::Live(ValueOrigin::ArenaHandle { id })
            } else {
                self.param_state(&p.ty)
            };
            lambda_env.declare(p.name.clone(), st);
        }

        let mut free_vars = HashSet::new();
        let bound: HashSet<String> = params.iter().map(|p| p.name.clone()).collect();
        if let Some(e) = body_expr {
            Self::collect_free_vars_expr(e, &bound, &mut free_vars);
        }
        if let Some(b) = body_block {
            Self::collect_free_vars_block(b, &bound, &mut free_vars);
        }

        let mut captured_non_send = Vec::new();
        let mut captured_arena: Option<ValueOrigin> = None;
        for fv in &free_vars {
            match outer_env.vars.get(fv) {
                Some(VarState::Live(origin @ ValueOrigin::ArenaHandle { id })) => {
                    captured_non_send.push(fv.clone());
                    let arena_taint = if let Some(&d) = outer_env.scoped_arena_params.get(id) {
                        ValueOrigin::ScopedArenaAlloc { scope_depth: d }
                    } else {
                        ValueOrigin::ArenaAlloc {
                            arena_id: *id,
                            arena_var: fv.clone(),
                        }
                    };
                    captured_arena = Some(match captured_arena {
                        Some(prev) => combine_origin(&prev, &arena_taint, outer_env),
                        None => arena_taint,
                    });
                    let _ = origin;
                    if effective_concurrent {
                        self.emit(
                            "MEM-002",
                            format!(
                                "Arena or arena-allocated reference '{fv}' cannot cross asynchronous task boundaries under strict memory domains"
                            ),
                            span,
                        );
                    }
                }
                Some(VarState::Live(origin @ ValueOrigin::ArenaAlloc { .. }))
                | Some(VarState::Live(origin @ ValueOrigin::ScopedArenaAlloc { .. })) => {
                    captured_non_send.push(fv.clone());
                    captured_arena = Some(match captured_arena {
                        Some(prev) => combine_origin(&prev, origin, outer_env),
                        None => origin.clone(),
                    });
                    if effective_concurrent {
                        self.emit(
                            "MEM-002",
                            format!(
                                "Arena or arena-allocated reference '{fv}' cannot cross asynchronous task boundaries under strict memory domains"
                            ),
                            span,
                        );
                    }
                }
                Some(VarState::Live(ValueOrigin::OwnedHandle { kind, .. })) => {
                    captured_non_send.push(fv.clone());
                    if effective_concurrent {
                        self.emit(
                            "MEM-002",
                            format!(
                                "Owned {kind} handle '{fv}' cannot cross asynchronous task boundaries under strict memory domains"
                            ),
                            span,
                        );
                    }
                }
                Some(VarState::Live(ValueOrigin::ClosureCaptures {
                    non_send_vars,
                    captured_arena: inner_arena,
                })) if !non_send_vars.is_empty() || inner_arena.is_some() => {
                    for inner in non_send_vars {
                        if !captured_non_send.contains(inner) {
                            captured_non_send.push(inner.clone());
                        }
                    }
                    if let Some(ia) = inner_arena {
                        captured_arena = Some(match captured_arena {
                            Some(prev) => combine_origin(&prev, ia, outer_env),
                            None => ia.as_ref().clone(),
                        });
                    }
                    if effective_concurrent {
                        self.emit(
                            "MEM-002",
                            format!(
                                "Closure '{fv}' capturing non-thread-safe reference(s) [{}] cannot cross asynchronous task boundaries under strict memory domains",
                                non_send_vars.join(", ")
                            ),
                            span,
                        );
                    }
                }
                Some(VarState::Invalidated(reason)) if effective_concurrent => {
                    self.emit(
                        "MEM-014",
                        format!("Cannot capture invalidated reference '{fv}' ({reason})"),
                        span,
                    );
                }
                _ => {}
            }
        }

        if let Some(e) = body_expr {
            let origin = self.verify_expr(e, &mut lambda_env);
            if extract_arena_origin(&origin).is_some() {
                self.emit(
                    "MEM-023",
                    "Arena-allocated reference cannot escape lambda return under strict memory domains",
                    span,
                );
            }
        }
        if let Some(b) = body_block {
            self.verify_block(b, &mut lambda_env);
        }

        if captured_non_send.is_empty() && captured_arena.is_none() {
            ValueOrigin::General
        } else {
            captured_non_send.sort();
            ValueOrigin::ClosureCaptures {
                non_send_vars: captured_non_send,
                captured_arena: captured_arena.map(Box::new),
            }
        }
    }

    fn collect_free_vars_expr(expr: &Expr, bound: &HashSet<String>, out: &mut HashSet<String>) {
        match expr {
            Expr::Variable(name, _) => {
                if !bound.contains(name) {
                    out.insert(name.clone());
                }
            }
            Expr::Binary { left, right, .. } | Expr::NullCoalesce { left, right, .. } => {
                Self::collect_free_vars_expr(left, bound, out);
                Self::collect_free_vars_expr(right, bound, out);
            }
            Expr::Call { callee, args, .. } => {
                Self::collect_free_vars_expr(callee, bound, out);
                for a in args {
                    Self::collect_free_vars_expr(a, bound, out);
                }
            }
            Expr::SafeCall { object, args, .. } => {
                Self::collect_free_vars_expr(object, bound, out);
                for a in args {
                    Self::collect_free_vars_expr(a, bound, out);
                }
            }
            Expr::MemberAccess { object, .. } | Expr::SafeMemberAccess { object, .. } => {
                Self::collect_free_vars_expr(object, bound, out);
            }
            Expr::New { args, .. } | Expr::ArrayLit { elements: args, .. } => {
                for a in args {
                    Self::collect_free_vars_expr(a, bound, out);
                }
            }
            Expr::Index { array, index, .. } | Expr::SafeIndex { array, index, .. } => {
                Self::collect_free_vars_expr(array, bound, out);
                Self::collect_free_vars_expr(index, bound, out);
            }
            Expr::Await { expr: inner, .. }
            | Expr::Unary { expr: inner, .. }
            | Expr::NonNullAssert { expr: inner, .. } => {
                Self::collect_free_vars_expr(inner, bound, out)
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                Self::collect_free_vars_expr(scrutinee, bound, out);
                Self::collect_free_vars_match_arms(arms, bound, out);
            }
            Expr::Lambda {
                params,
                body_expr,
                body_block,
                ..
            } => {
                let mut sub_bound = bound.clone();
                for p in params {
                    sub_bound.insert(p.name.clone());
                }
                if let Some(e) = body_expr {
                    Self::collect_free_vars_expr(e, &sub_bound, out);
                }
                if let Some(b) = body_block {
                    Self::collect_free_vars_block(b, &sub_bound, out);
                }
            }
            _ => {}
        }
    }

    fn collect_free_vars_block(block: &Block, bound: &HashSet<String>, out: &mut HashSet<String>) {
        let mut local_bound = bound.clone();
        for stmt in &block.statements {
            match stmt {
                Stmt::VarDecl { name, init, .. } => {
                    Self::collect_free_vars_expr(init, &local_bound, out);
                    local_bound.insert(name.clone());
                }
                Stmt::Assignment { target, value, .. }
                | Stmt::CompoundAssign { target, value, .. } => {
                    Self::collect_free_vars_expr(target, &local_bound, out);
                    Self::collect_free_vars_expr(value, &local_bound, out);
                }
                Stmt::Break { .. } | Stmt::Continue { .. } => {}
                Stmt::If {
                    condition,
                    then_branch,
                    else_branch,
                    ..
                } => {
                    Self::collect_free_vars_expr(condition, &local_bound, out);
                    Self::collect_free_vars_block(then_branch, &local_bound, out);
                    if let Some(eb) = else_branch {
                        Self::collect_free_vars_block(eb, &local_bound, out);
                    }
                }
                Stmt::While {
                    condition, body, ..
                } => {
                    Self::collect_free_vars_expr(condition, &local_bound, out);
                    Self::collect_free_vars_block(body, &local_bound, out);
                }
                Stmt::For {
                    init,
                    condition,
                    update,
                    body,
                    ..
                } => {
                    let mut for_bound = local_bound.clone();
                    if let Some(i) = init {
                        match i.as_ref() {
                            Stmt::VarDecl { name, init: ie, .. } => {
                                Self::collect_free_vars_expr(ie, &for_bound, out);
                                for_bound.insert(name.clone());
                            }
                            Stmt::Assignment { target, value, .. }
                            | Stmt::CompoundAssign { target, value, .. } => {
                                Self::collect_free_vars_expr(target, &for_bound, out);
                                Self::collect_free_vars_expr(value, &for_bound, out);
                            }
                            _ => {}
                        }
                    }
                    if let Some(c) = condition {
                        Self::collect_free_vars_expr(c, &for_bound, out);
                    }
                    if let Some(u) = update {
                        match u.as_ref() {
                            Stmt::Assignment { target, value, .. }
                            | Stmt::CompoundAssign { target, value, .. } => {
                                Self::collect_free_vars_expr(target, &for_bound, out);
                                Self::collect_free_vars_expr(value, &for_bound, out);
                            }
                            Stmt::Expr { expr, .. } => {
                                Self::collect_free_vars_expr(expr, &for_bound, out);
                            }
                            _ => {}
                        }
                    }
                    Self::collect_free_vars_block(body, &for_bound, out);
                }
                Stmt::ForIn {
                    item_name,
                    iterable,
                    body,
                    ..
                } => {
                    Self::collect_free_vars_expr(iterable, &local_bound, out);
                    let mut sub = local_bound.clone();
                    sub.insert(item_name.clone());
                    Self::collect_free_vars_block(body, &sub, out);
                }
                Stmt::Return { value, .. } => {
                    if let Some(v) = value {
                        Self::collect_free_vars_expr(v, &local_bound, out);
                    }
                }
                Stmt::TryCatch {
                    try_block,
                    catches,
                    finally_block,
                    ..
                } => {
                    Self::collect_free_vars_block(try_block, &local_bound, out);
                    for clause in catches {
                        let mut sub = local_bound.clone();
                        if let Some(cp) = &clause.param {
                            sub.insert(cp.clone());
                        }
                        Self::collect_free_vars_block(&clause.body, &sub, out);
                    }
                    if let Some(fb) = finally_block {
                        Self::collect_free_vars_block(fb, &local_bound, out);
                    }
                }
                Stmt::Throw { expr, .. } => {
                    if let Some(e) = expr {
                        Self::collect_free_vars_expr(e, &local_bound, out);
                    }
                }
                Stmt::Match {
                    scrutinee, arms, ..
                } => {
                    Self::collect_free_vars_expr(scrutinee, &local_bound, out);
                    Self::collect_free_vars_match_arms(arms, &local_bound, out);
                }
                Stmt::Expr { expr, .. } => {
                    Self::collect_free_vars_expr(expr, &local_bound, out);
                }
            }
        }
    }

    fn collect_free_vars_match_arms(
        arms: &[MatchArm],
        bound: &HashSet<String>,
        out: &mut HashSet<String>,
    ) {
        for arm in arms {
            let mut sub_bound = bound.clone();
            for pat in &arm.patterns {
                match pat {
                    Pattern::Binding(name, _) => {
                        sub_bound.insert(name.clone());
                    }
                    Pattern::EnumVariant { bindings, .. } => {
                        for b in bindings {
                            if let PatternBinding::Ident(name, _) = b {
                                sub_bound.insert(name.clone());
                            }
                        }
                    }
                    _ => {}
                }
            }
            if let Some(g) = &arm.guard {
                Self::collect_free_vars_expr(g, &sub_bound, out);
            }
            match &arm.body {
                MatchArmBody::Expr(e) => Self::collect_free_vars_expr(e, &sub_bound, out),
                MatchArmBody::Block {
                    stmts, tail_expr, ..
                } => {
                    let block = Block {
                        statements: stmts.clone(),
                        span: arm.span,
                    };
                    let mut arm_bound = sub_bound.clone();
                    Self::collect_free_vars_block(&block, &arm_bound, out);
                    for s in stmts {
                        if let Stmt::VarDecl { name, .. } = s {
                            arm_bound.insert(name.clone());
                        }
                    }
                    if let Some(tail) = tail_expr {
                        Self::collect_free_vars_expr(tail, &arm_bound, out);
                    }
                }
            }
        }
    }
}

/// Verifies strict memory-domain isolation, arena/region escape prevention, and
/// handle/arena use-after-invalidation safety across the AST (`SYNTRA-CR-FE-007`).
pub fn verify_strict_memory_domains(program: &Program) -> Result<(), Vec<Diagnostic>> {
    let mut verifier = DomainVerifier::new();
    verifier.verify_program(program);
    if verifier.diagnostics.is_empty() {
        Ok(())
    } else {
        Err(verifier.diagnostics)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verify_strict(src: &str) -> Result<(), Vec<Diagnostic>> {
        let prog = syntra_syntax::parse(src).expect("parse program");
        crate::check_with_domains(&prog, true)
    }

    #[test]
    fn strict_domains_accepts_scoped_arena_and_clean_reallocation() {
        let ok_src = r#"
            class Node {
                public int id;
                new(int id) { this.id = id; }
            }

            func main(): int {
                Arena a = Arena.create(4096);
                Node n1 = a.alloc(new Node(10));
                int v1 = n1.id;
                a.reset();
                Node n2 = a.alloc(new Node(20));
                int v2 = n2.id;
                a.destroy();

                int scoped = Arena.scoped((Arena localArena) => {
                    Node tmp = localArena.alloc(new Node(5));
                    return tmp.id + v1 + v2;
                });
                return scoped;
            }
        "#;
        assert!(verify_strict(ok_src).is_ok());
    }

    #[test]
    fn strict_domains_rejects_use_after_reset_destroy_and_close() {
        let use_after_reset = r#"
            class Node { public int id; new(int id) { this.id = id; } }
            func main(): int {
                Arena a = Arena.create(4096);
                Node n = a.alloc(new Node(1));
                a.reset();
                return n.id;
            }
        "#;
        let errs = verify_strict(use_after_reset).expect_err("use after reset must fail");
        assert!(errs.iter().any(|d| d.code == "MEM-014"));

        let use_after_destroy = r#"
            func main(): int {
                Arena a = Arena.create(4096);
                a.destroy();
                return a.allocatedBytes();
            }
        "#;
        let errs2 = verify_strict(use_after_destroy).expect_err("use after destroy must fail");
        assert!(errs2.iter().any(|d| d.code == "MEM-014"));

        let double_close = r#"
            func main(): void {
                TcpStream s = TcpStream.connect("127.0.0.1", 8080);
                s.close();
                s.close();
            }
        "#;
        let errs3 = verify_strict(double_close).expect_err("double close must fail");
        assert!(errs3.iter().any(|d| d.code == "MEM-014"));

        let cond_invalidate = r#"
            class Node { public int id; new(int id) { this.id = id; } }
            func test_cond(bool flag): int {
                Arena a = Arena.create(4096);
                Node n = a.alloc(new Node(7));
                if (flag) {
                    a.reset();
                }
                return n.id;
            }
        "#;
        let errs4 = verify_strict(cond_invalidate).expect_err("conditional invalidation must fail");
        assert!(errs4.iter().any(|d| d.code == "MEM-014"));
    }

    #[test]
    fn strict_domains_rejects_arena_escape_and_cross_thread_capture() {
        let escape_return = r#"
            class Node { public int id; new(int id) { this.id = id; } }
            func leak(): Node {
                Arena a = Arena.create(4096);
                Node n = a.alloc(new Node(1));
                return n;
            }
        "#;
        let errs1 = verify_strict(escape_return).expect_err("returning arena alloc must fail");
        assert!(errs1.iter().any(|d| d.code == "MEM-023"));

        let escape_scoped = r#"
            class Node { public int id; new(int id) { this.id = id; } }
            func main(): void {
                Node[] outer = [];
                int x = Arena.scoped((Arena localArena) => {
                    Node n = localArena.alloc(new Node(2));
                    outer.push(n);
                    return 1;
                });
            }
        "#;
        let errs2 = verify_strict(escape_scoped)
            .expect_err("pushing scoped alloc to outer array must fail");
        assert!(errs2.iter().any(|d| d.code == "MEM-023"));

        let thread_escape = r#"
            func main(): void {
                Arena a = Arena.create(4096);
                Task t = Task.spawn(() => a.allocatedBytes());
                t.join();
            }
        "#;
        let errs3 =
            verify_strict(thread_escape).expect_err("capturing arena in Task.spawn must fail");
        assert!(errs3.iter().any(|d| d.code == "MEM-002"));
    }

    #[test]
    fn strict_domains_closes_alias_array_loop_and_stored_lambda_bypasses() {
        // 1. Alias invalidation: Arena b = a; b.destroy(); use(n);
        let alias_arena = r#"
            class Node { public int id; new(int id) { this.id = id; } }
            func main(): int {
                Arena a = Arena.create(4096);
                Arena b = a;
                Node n = a.alloc(new Node(9));
                b.destroy();
                return n.id;
            }
        "#;
        let errs1 = verify_strict(alias_arena).expect_err("alias destroy must invalidate alloc");
        assert!(errs1.iter().any(|d| d.code == "MEM-014"));

        // 2. Owned handle alias close: TcpStream s2 = s1; s1.close(); s2.read();
        let alias_tcp = r#"
            func main(): void {
                TcpStream s1 = TcpStream.connect("127.0.0.1", 8080);
                TcpStream s2 = s1;
                s1.close();
                s2.read();
            }
        "#;
        let errs2 = verify_strict(alias_tcp).expect_err("alias close must invalidate handle");
        assert!(errs2.iter().any(|d| d.code == "MEM-014"));

        // 3. Array literal taint escape: return [n];
        let array_escape = r#"
            class Node { public int id; new(int id) { this.id = id; } }
            func leak_arr(): Node[] {
                Arena a = Arena.create(4096);
                Node n = a.alloc(new Node(3));
                return [n];
            }
        "#;
        let errs3 = verify_strict(array_escape).expect_err("array literal escape must fail");
        assert!(errs3.iter().any(|d| d.code == "MEM-023"));

        // 4. Cross-iteration loop use-after-reset
        let loop_uaf = r#"
            class Node { public int id; new(int id) { this.id = id; } }
            func loop_bad(bool cond): int {
                Arena a = Arena.create(4096);
                Node n = a.alloc(new Node(4));
                int acc = 0;
                while (cond) {
                    acc = acc + n.id;
                    a.reset();
                }
                return acc;
            }
        "#;
        let errs4 = verify_strict(loop_uaf).expect_err("loop use-after-reset must fail");
        assert!(errs4.iter().any(|d| d.code == "MEM-014"));

        // 5. Stored lambda capturing OwnedHandle passed to Task.spawn
        let stored_lambda_owned = r#"
            func main(): void {
                TcpStream s = TcpStream.connect("127.0.0.1", 8080);
                () => string cb = () => s.read();
                Task t = Task.spawn(cb);
                t.join();
            }
        "#;
        let errs5 =
            verify_strict(stored_lambda_owned).expect_err("stored lambda owned handle must fail");
        assert!(errs5.iter().any(|d| d.code == "MEM-002"));

        // 6. Nested namespace class method verified
        let nested_ns = r#"
            namespace Outer {
                namespace Inner {
                    class Holder {
                        public func bad(): int {
                            Arena a = Arena.create(4096);
                            a.destroy();
                            return a.allocatedBytes();
                        }
                    }
                }
            }
        "#;
        let errs6 = verify_strict(nested_ns).expect_err("nested namespace class must be checked");
        assert!(errs6.iter().any(|d| d.code == "MEM-014"));
    }
}
