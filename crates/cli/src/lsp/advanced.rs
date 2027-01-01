use super::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use syntra_diagnostics::Span;
use syntra_syntax::ast::{
    Block, ClassDecl, ClassMember, EnumDecl, Expr, FunctionDecl, InterfaceDecl, Item, MatchArmBody,
    Program, Stmt, TypeRef, Visibility,
};

#[derive(Debug, Clone)]
enum SymbolRefKind {
    Local(Span),
    Member {
        owner_types: HashSet<String>,
        member_name: String,
    },
    TopLevel {
        name: String,
    },
}

impl LspServer {
    /// Discovers and parses `.syn` files across workspace roots (cached via `parse_cached_file`),
    /// merging any currently open unsaved editor buffers.
    pub(super) fn collect_workspace_syn_files(
        &self,
        anchor_uri: Option<&str>,
        include_vendor: bool,
    ) -> Vec<(String, String, Program)> {
        const MAX_WORKSPACE_FILES: usize = 1000;
        let mut roots: Vec<PathBuf> = self.workspace_roots.clone();

        // If no explicit workspace root covers anchor_uri, infer project root from Package.syn or parent dir.
        if let Some(u) = anchor_uri {
            if let Some(doc_path) = uri_to_path(u) {
                let canon_doc = doc_path.canonicalize().unwrap_or_else(|_| doc_path.clone());
                let covered = roots.iter().any(|r| {
                    let cr = r.canonicalize().unwrap_or_else(|_| r.clone());
                    canon_doc.starts_with(&cr)
                });
                if !covered {
                    if let Ok(Some((mp, _))) =
                        crate::package::load_readonly_package_manifest(&doc_path)
                    {
                        if let Some(md) = mp.parent() {
                            roots.push(md.to_path_buf());
                        }
                    } else if let Some(parent) = doc_path.parent() {
                        roots.push(parent.to_path_buf());
                    }
                }
            }
        }

        let mut seen_uris: HashSet<String> = HashSet::new();
        let mut results: Vec<(String, String, Program)> = Vec::new();

        // 1. Always include open editor buffers first so unsaved edits win.
        for (doc_uri, doc_text) in &self.documents {
            if !include_vendor && Self::is_vendor_or_cache_uri(doc_uri) {
                continue;
            }
            if let Some(prog) = parse_with_recovery(doc_text, 0)
                .or_else(|| self.last_good_programs.get(doc_uri).cloned())
            {
                if seen_uris.insert(doc_uri.clone()) {
                    results.push((doc_uri.clone(), doc_text.clone(), prog));
                }
            }
        }

        // 2. Walk workspace roots for unopened `.syn` files.
        let mut disk_paths: Vec<PathBuf> = Vec::new();
        let mut visited_dirs: HashSet<PathBuf> = HashSet::new();
        for root in roots {
            if disk_paths.len() >= MAX_WORKSPACE_FILES {
                break;
            }
            Self::walk_syn_dir(
                &root,
                include_vendor,
                0,
                &mut visited_dirs,
                &mut disk_paths,
                MAX_WORKSPACE_FILES,
            );
        }

        for path in disk_paths {
            let canon = path.canonicalize().unwrap_or(path);
            let uri = path_to_uri(&canon);
            if !seen_uris.insert(uri.clone()) {
                continue;
            }
            if let Ok((src, prog)) = self.parse_cached_file(&canon) {
                results.push((uri, src, prog));
            }
        }

        results
    }

    fn walk_syn_dir(
        dir: &Path,
        include_vendor: bool,
        depth: usize,
        visited_dirs: &mut HashSet<PathBuf>,
        out: &mut Vec<PathBuf>,
        limit: usize,
    ) {
        if depth > 12 || out.len() >= limit {
            return;
        }
        let Ok(canon_dir) = dir.canonicalize() else {
            return;
        };
        if !visited_dirs.insert(canon_dir) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut subdirs = Vec::new();
        let mut files = Vec::new();
        for entry in entries.flatten() {
            let p = entry.path();
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if p.is_dir() {
                if name.starts_with('.')
                    || matches!(
                        name,
                        "target" | "node_modules" | "dist" | "out" | "__pycache__" | "build"
                    )
                    || (!include_vendor && name == "vendor")
                {
                    continue;
                }
                subdirs.push(p);
            } else if p.extension().and_then(|e| e.to_str()) == Some("syn") {
                files.push(p);
            }
        }
        files.sort();
        subdirs.sort();
        for f in files {
            if out.len() >= limit {
                return;
            }
            out.push(f);
        }
        for sd in subdirs {
            Self::walk_syn_dir(&sd, include_vendor, depth + 1, visited_dirs, out, limit);
        }
    }

    fn is_vendor_or_cache_uri(uri: &str) -> bool {
        uri.contains("/vendor/") || uri.contains("/.syntra/packages/")
    }

    pub(super) fn is_readonly_external_uri(&self, uri: &str) -> bool {
        if Self::is_vendor_or_cache_uri(uri) {
            return true;
        }
        if let Some(path) = uri_to_path(uri) {
            let canon = path.canonicalize().unwrap_or(path);
            let (_, stdlib_dirs) = Self::discover_stdlib_dirs(canon.parent());
            for sd in stdlib_dirs {
                let csd = sd.canonicalize().unwrap_or(sd);
                if canon.starts_with(&csd) {
                    return true;
                }
            }
        }
        false
    }

    /// Workspace-wide symbol search (`Cmd+T`) across open and unopened `.syn` files.
    pub(super) fn compute_workspace_symbols_indexed(&self, query: &str) -> Vec<JsonValue> {
        let q = query.to_lowercase();
        let mut out = Vec::new();
        let files = self.collect_workspace_syn_files(None, false);

        for (uri, text, prog) in &files {
            self.collect_ws_symbols_in_items(uri, text, &prog.items, None, &q, &mut out);
            if out.len() >= 250 {
                break;
            }
        }
        out
    }

    fn collect_ws_symbols_in_items(
        &self,
        uri: &str,
        text: &str,
        items: &[Item],
        container: Option<&str>,
        query: &str,
        out: &mut Vec<JsonValue>,
    ) {
        for item in items {
            let push_sym = |out: &mut Vec<JsonValue>,
                            name: &str,
                            kind: i64,
                            span: Span,
                            cont: Option<&str>| {
                if out.len() >= 250 {
                    return;
                }
                if query.is_empty() || name.to_lowercase().contains(query) {
                    let mut sym = HashMap::new();
                    sym.insert("name".to_string(), JsonValue::String(name.to_string()));
                    sym.insert("kind".to_string(), JsonValue::Number(kind as f64));
                    if let Some(c) = cont {
                        sym.insert(
                            "containerName".to_string(),
                            JsonValue::String(c.to_string()),
                        );
                    }
                    sym.insert(
                        "location".to_string(),
                        self.create_location(uri, text, span.start, span.end),
                    );
                    out.push(JsonValue::Object(sym));
                }
            };
            match item {
                Item::Function(f) => push_sym(out, &f.name, 12, f.span, container),
                Item::ExternFunc(ext) => push_sym(out, &ext.name, 12, ext.span, container),
                Item::Class(c) => {
                    push_sym(out, &c.name, 5, c.span, container);
                    for m in &c.members {
                        match m {
                            ClassMember::Method(method) => {
                                push_sym(
                                    out,
                                    &method.func.name,
                                    6,
                                    method.func.span,
                                    Some(&c.name),
                                );
                            }
                            ClassMember::Field(field) => {
                                push_sym(out, &field.name, 8, field.span, Some(&c.name));
                            }
                            _ => {}
                        }
                    }
                }
                Item::Interface(i) => {
                    push_sym(out, &i.name, 11, i.span, container);
                    for sig in &i.methods {
                        push_sym(out, &sig.name, 6, sig.span, Some(&i.name));
                    }
                }
                Item::Enum(e) => {
                    push_sym(out, &e.name, 10, e.span, container);
                    for v in &e.variants {
                        push_sym(out, &v.name, 22, v.span, Some(&e.name));
                    }
                    for m in &e.methods {
                        push_sym(out, &m.func.name, 6, m.func.span, Some(&e.name));
                    }
                }
                Item::Namespace(n) => {
                    push_sym(out, &n.name, 3, n.span, container);
                    self.collect_ws_symbols_in_items(
                        uri,
                        text,
                        &n.items,
                        Some(&n.name),
                        query,
                        out,
                    );
                }
                _ => {}
            }
        }
    }

    /// Computes all types in the same inheritance/implementation family as `seed_type`.
    fn collect_type_family(seed_type: &str, programs: &[&Program]) -> HashSet<String> {
        let mut family = HashSet::new();
        family.insert(seed_type.to_string());
        let mut changed = true;
        while changed {
            changed = false;
            for prog in programs {
                Self::expand_type_family_in_items(&prog.items, &mut family, &mut changed);
            }
        }
        family
    }

    fn expand_type_family_in_items(
        items: &[Item],
        family: &mut HashSet<String>,
        changed: &mut bool,
    ) {
        for item in items {
            match item {
                Item::Class(cls) => {
                    let cls_in = family.contains(&cls.name);
                    let parent_in = cls.extends.as_ref().is_some_and(|p| family.contains(p));
                    let iface_in = cls.implements.iter().any(|i| family.contains(i));
                    if cls_in || parent_in || iface_in {
                        if family.insert(cls.name.clone()) {
                            *changed = true;
                        }
                        if let Some(ref p) = cls.extends {
                            if family.insert(p.clone()) {
                                *changed = true;
                            }
                        }
                        for iface in &cls.implements {
                            if family.insert(iface.clone()) {
                                *changed = true;
                            }
                        }
                    }
                }
                Item::Namespace(ns) => {
                    Self::expand_type_family_in_items(&ns.items, family, changed);
                }
                _ => {}
            }
        }
    }

    /// Classifies the symbol at `(uri, text, offset)` as Local, Member (with full type hierarchy),
    /// or TopLevel so References & Rename are semantically accurate across the whole workspace.
    fn classify_symbol_at(
        &self,
        uri: &str,
        text: &str,
        offset: usize,
        word_start: usize,
        word: &str,
        ws_files: &[(String, String, Program)],
    ) -> SymbolRefKind {
        let doc_ctx = self.resolve_document_context(Some(uri), text, offset);
        let mut all_progs = doc_ctx.all_progs();
        for (_, _, p) in ws_files {
            all_progs.push(p);
        }

        // 1. Dot-prefixed member access (`obj.member`, `obj!.member`, `Enum.Variant`, `alias.Class`)
        if let Some(chain) = extract_dot_chain_before(text, word_start) {
            // Check whether `chain` starts with an import alias (`import "pkg" as a;` -> `a.Client`)
            let is_import_alias = chain.len() == 1
                && doc_ctx.current.as_ref().is_some_and(|(_, _, p)| {
                    p.items.iter().any(|it| {
                        matches!(
                            it,
                            Item::Import(imp)
                                if matches!(&imp.kind, syntra_syntax::ast::ImportKind::Aliased(al) if al == &chain[0].name)
                        )
                    })
                });
            if is_import_alias {
                return SymbolRefKind::TopLevel {
                    name: word.to_string(),
                };
            }
            if let Some(resolved) = resolve_chain_type(
                &chain,
                doc_ctx.enclosing_class.as_deref(),
                &doc_ctx.locals,
                &all_progs,
            ) {
                // If receiver is a namespace, treat member as TopLevel within namespace
                let is_ns = all_progs.iter().any(|p| {
                    p.items.iter().any(
                        |it| matches!(it, Item::Namespace(ns) if ns.name == resolved.type_name),
                    )
                });
                if !is_ns && !resolved.type_name.is_empty() && resolved.type_name != "any" {
                    let owner_types = Self::collect_type_family(&resolved.type_name, &all_progs);
                    return SymbolRefKind::Member {
                        owner_types,
                        member_name: word.to_string(),
                    };
                }
            }
        }

        // 2. Cursor directly on a member declaration inside a Class / Interface / Enum
        if let Some((_, _, cur_prog)) = doc_ctx.current.as_ref() {
            if let Some(owner) = find_declaring_type_of_member(&cur_prog.items, offset, word) {
                let owner_types = Self::collect_type_family(&owner, &all_progs);
                return SymbolRefKind::Member {
                    owner_types,
                    member_name: word.to_string(),
                };
            }
        }

        // 3. Local variable / parameter / constant inside enclosing function/method/constructor
        if let Some(scope_span) = find_local_symbol_scope(text, offset, word) {
            return SymbolRefKind::Local(scope_span);
        }

        // 4. Bare member access inside its own class (`id` referring to `this.id` if not shadowed)
        if let Some(ref enc_cls) = doc_ctx.enclosing_class {
            let mut next_parent = None;
            let is_own_member = all_progs.iter().any(|p| {
                find_member_type_in_items(&p.items, enc_cls, &[], word, &mut next_parent).is_some()
            });
            if is_own_member {
                let owner_types = Self::collect_type_family(enc_cls, &all_progs);
                return SymbolRefKind::Member {
                    owner_types,
                    member_name: word.to_string(),
                };
            }
        }

        SymbolRefKind::TopLevel {
            name: word.to_string(),
        }
    }

    #[allow(clippy::type_complexity)]
    fn collect_semantic_occurrences(
        &self,
        uri: &str,
        text: &str,
        line: u32,
        col: u32,
        include_declaration: bool,
    ) -> Option<(SymbolRefKind, Vec<(String, String, usize, usize)>)> {
        let offset = position_to_offset(text, line, col);
        let (word_start, _word_end, word) = extract_word_span_at(text, offset)?;
        if is_keyword(word) {
            return None;
        }

        let ws_files = self.collect_workspace_syn_files(Some(uri), false);
        let kind = self.classify_symbol_at(uri, text, offset, word_start, word, &ws_files);
        let mut results: Vec<(String, String, usize, usize)> = Vec::new();
        let mut seen: HashSet<(String, usize, usize)> = HashSet::new();

        let mut push_occ = |f_uri: &str, f_text: &str, s: usize, e: usize| {
            if seen.insert((f_uri.to_string(), s, e)) {
                results.push((f_uri.to_string(), f_text.to_string(), s, e));
            }
        };

        match &kind {
            SymbolRefKind::Local(scope_span) => {
                for (s, e) in find_identifier_occurrences_in_range(
                    text,
                    word,
                    scope_span.start,
                    scope_span.end,
                    true,
                ) {
                    push_occ(uri, text, s, e);
                }
            }
            SymbolRefKind::Member {
                owner_types,
                member_name,
            } => {
                for (f_uri, f_text, f_prog) in &ws_files {
                    // Quick pre-filter: skip files that don't mention `member_name` at all.
                    if !f_text.contains(member_name.as_str()) {
                        continue;
                    }
                    // A. Member declarations inside any type in `owner_types`
                    let mut decl_spans: HashSet<(usize, usize)> = HashSet::new();
                    collect_member_decl_name_spans(
                        f_text,
                        &f_prog.items,
                        owner_types,
                        member_name,
                        &mut decl_spans,
                    );
                    if include_declaration {
                        for &(s, e) in &decl_spans {
                            push_occ(f_uri, f_text, s, e);
                        }
                    }

                    // B. Dot-prefixed & intra-class member usages verified against resolved receiver type
                    let all_occ = find_identifier_occurrences_in_range(
                        f_text,
                        member_name,
                        0,
                        f_text.len(),
                        false,
                    );
                    if all_occ.is_empty() {
                        continue;
                    }
                    // Resolve imports once per file via cached bundle
                    let base_ctx = self.resolve_document_context(Some(f_uri), f_text, 0);
                    let imported_progs: Vec<&Program> =
                        base_ctx.imported.iter().map(|(_, _, p)| p).collect();
                    let mut file_all_progs: Vec<&Program> =
                        Vec::with_capacity(imported_progs.len() + 1);
                    file_all_progs.push(f_prog);
                    file_all_progs.extend(imported_progs);

                    for (s, e) in all_occ {
                        if decl_spans.contains(&(s, e)) {
                            continue;
                        }
                        if let Some(chain) = extract_dot_chain_before(f_text, s) {
                            let (enc_cls, locals) =
                                collect_scope_at_offset(f_prog, s, &file_all_progs);
                            if let Some(resolved) = resolve_chain_type(
                                &chain,
                                enc_cls.as_deref(),
                                &locals,
                                &file_all_progs,
                            ) {
                                let matches_owner = owner_types.contains(&resolved.type_name)
                                    || resolved
                                        .type_name
                                        .rsplit_once('_')
                                        .is_some_and(|(_, tail)| owner_types.contains(tail));
                                if matches_owner {
                                    push_occ(f_uri, f_text, s, e);
                                }
                            }
                        } else {
                            // Bare member reference inside one of `owner_types` (when not shadowed by a local)
                            let (enc_cls, locals) =
                                collect_scope_at_offset(f_prog, s, &file_all_progs);
                            if enc_cls.as_deref().is_some_and(|c| owner_types.contains(c))
                                && !locals.iter().any(|l| l.name == *member_name)
                            {
                                push_occ(f_uri, f_text, s, e);
                            }
                        }
                    }
                }
            }
            SymbolRefKind::TopLevel { name } => {
                for (f_uri, f_text, f_prog) in &ws_files {
                    if !f_text.contains(name.as_str()) {
                        continue;
                    }
                    // Collect import aliases & namespace names declared in `f_prog`
                    let mut valid_qualifiers: HashSet<String> = HashSet::new();
                    for item in &f_prog.items {
                        match item {
                            Item::Import(imp) => {
                                if let syntra_syntax::ast::ImportKind::Aliased(ref al) = imp.kind {
                                    valid_qualifiers.insert(al.clone());
                                }
                                let clean = imp.path.strip_suffix(".syn").unwrap_or(&imp.path);
                                let seg = clean.rsplit('/').next().unwrap_or(clean);
                                valid_qualifiers.insert(seg.replace('-', "_"));
                            }
                            Item::Namespace(ns) => {
                                valid_qualifiers.insert(ns.name.clone());
                            }
                            _ => {}
                        }
                    }
                    let all_occ =
                        find_identifier_occurrences_in_range(f_text, name, 0, f_text.len(), false);
                    for (s, e) in all_occ {
                        let before = f_text[..s].trim_end();
                        if before.ends_with('.') {
                            // Only accept dot-prefixed occurrence if preceded by an import alias or namespace
                            let qualifier = before
                                .strip_suffix('.')
                                .unwrap_or("")
                                .trim_end()
                                .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                                .next()
                                .unwrap_or("");
                            if valid_qualifiers.contains(qualifier) {
                                push_occ(f_uri, f_text, s, e);
                            }
                            continue;
                        }
                        // Skip if a local variable/param inside a function shadows this top-level symbol
                        if find_local_symbol_scope(f_text, s, name).is_some() {
                            continue;
                        }
                        // Skip member declarations on unrelated classes that happen to share the same name
                        if find_declaring_type_of_member(&f_prog.items, s, name).is_some() {
                            continue;
                        }
                        if !include_declaration
                            && is_toplevel_decl_at(&f_prog.items, f_text, s, name)
                        {
                            continue;
                        }
                        push_occ(f_uri, f_text, s, e);
                    }
                }
            }
        }

        Some((kind, results))
    }

    pub(super) fn compute_references_semantic(
        &self,
        uri: &str,
        text: &str,
        line: u32,
        col: u32,
        include_declaration: bool,
    ) -> Vec<JsonValue> {
        let Some((_, occs)) =
            self.collect_semantic_occurrences(uri, text, line, col, include_declaration)
        else {
            return Vec::new();
        };
        occs.into_iter()
            .map(|(f_uri, f_text, s, e)| self.create_location(&f_uri, &f_text, s, e))
            .collect()
    }

    pub(super) fn compute_prepare_rename_semantic(
        &self,
        uri: &str,
        text: &str,
        line: u32,
        col: u32,
    ) -> Option<JsonValue> {
        let offset = position_to_offset(text, line, col);
        let (start, end, word) = extract_word_span_at(text, offset)?;
        if is_keyword(word) {
            return None;
        }
        // Prevent renaming symbols defined in read-only stdlib / vendor / cached third-party packages.
        if let Some(def_val) = self.compute_definition(uri, text, line, col) {
            let def_uri = def_val
                .as_array()
                .and_then(|a| a.first())
                .and_then(|l| l.get("targetUri"))
                .or_else(|| def_val.get("uri"))
                .and_then(|u| u.as_str());
            if let Some(du) = def_uri {
                if du != uri && self.is_readonly_external_uri(du) {
                    return None;
                }
            }
        }
        let (sl, sc) = offset_to_position(text, start);
        let (el, ec) = offset_to_position(text, end);
        let mut res = HashMap::new();
        res.insert("range".to_string(), make_range(sl, sc, el, ec));
        res.insert(
            "placeholder".to_string(),
            JsonValue::String(word.to_string()),
        );
        Some(JsonValue::Object(res))
    }

    pub(super) fn compute_rename_semantic(
        &self,
        uri: &str,
        text: &str,
        line: u32,
        col: u32,
        new_name: &str,
    ) -> Option<JsonValue> {
        let first_byte = *new_name.as_bytes().first()?;
        if !(first_byte.is_ascii_alphabetic() || first_byte == b'_')
            || is_keyword(new_name)
            || !new_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            return None;
        }
        // Refuse if target symbol is defined in a read-only external dependency/stdlib.
        self.compute_prepare_rename_semantic(uri, text, line, col)?;

        let (_, occs) = self.collect_semantic_occurrences(uri, text, line, col, true)?;
        let mut per_uri: HashMap<String, Vec<JsonValue>> = HashMap::new();
        for (f_uri, f_text, s, e) in occs {
            if f_uri != uri && self.is_readonly_external_uri(&f_uri) {
                continue;
            }
            let (sl, sc) = offset_to_position(&f_text, s);
            let (el, ec) = offset_to_position(&f_text, e);
            let mut edit = HashMap::new();
            edit.insert("range".to_string(), make_range(sl, sc, el, ec));
            edit.insert(
                "newText".to_string(),
                JsonValue::String(new_name.to_string()),
            );
            per_uri
                .entry(f_uri)
                .or_default()
                .push(JsonValue::Object(edit));
        }
        if per_uri.is_empty() {
            return None;
        }
        let changes: HashMap<String, JsonValue> = per_uri
            .into_iter()
            .map(|(u, v)| (u, JsonValue::Array(v)))
            .collect();
        let mut workspace_edit = HashMap::new();
        workspace_edit.insert("changes".to_string(), JsonValue::Object(changes));
        Some(JsonValue::Object(workspace_edit))
    }

    /// `textDocument/typeDefinition`: jumps from a variable, parameter, field, or expression
    /// directly to the declaration of its resolved type (`class`, `enum`, or `interface`).
    pub(super) fn compute_type_definition(
        &self,
        uri: &str,
        text: &str,
        line: u32,
        col: u32,
    ) -> Option<JsonValue> {
        let offset = position_to_offset(text, line, col);
        let (word_start, word_end, word) = extract_word_span_at(text, offset)?;
        let origin_span = (word_start, word_end);

        let doc_ctx = self.resolve_document_context(Some(uri), text, offset);
        let all_progs = doc_ctx.all_progs();
        let enc_cls = doc_ctx.enclosing_class.as_deref();
        let locals = &doc_ctx.locals;

        let target_type_name: Option<String> = if let Some(chain) =
            extract_dot_chain_before(text, word_start)
        {
            if let Some(recv) = resolve_chain_type(&chain, enc_cls, locals, &all_progs) {
                let mut cur = Some(recv.type_name.clone());
                let mut visited = HashSet::new();
                let mut found = None;
                while let Some(owner) = cur {
                    if !visited.insert(owner.clone()) {
                        break;
                    }
                    let mut next_parent = None;
                    for p in &all_progs {
                        if let Some((ty_name, _, _, _, _)) = find_member_type_in_items(
                            &p.items,
                            &owner,
                            &recv.generic_args,
                            word,
                            &mut next_parent,
                        ) {
                            found = Some(ty_name);
                            break;
                        }
                    }
                    if found.is_some() {
                        break;
                    }
                    cur = next_parent;
                }
                found.or_else(|| resolve_builtin_member_return(&recv, word).map(|(t, _, _, _)| t))
            } else {
                None
            }
        } else if word == "this" {
            enc_cls.map(str::to_string)
        } else if let Some(local) = locals.iter().rev().find(|b| b.name == word) {
            Some(local.type_name.clone())
        } else if let Some((ret_ty, _, _, _)) = all_progs
            .iter()
            .find_map(|p| find_function_return_in_items(&p.items, word))
        {
            Some(ret_ty)
        } else {
            Some(word.to_string())
        };

        let ty_name = target_type_name?;
        for (src_uri, src_text, src_prog) in doc_ctx.iter_sources() {
            if let Some(loc) = self.find_type_decl_in_items(
                text,
                origin_span,
                src_uri,
                src_text,
                &src_prog.items,
                &ty_name,
            ) {
                return Some(loc);
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn find_type_decl_in_items(
        &self,
        origin_text: &str,
        origin_span: (usize, usize),
        uri: &str,
        text: &str,
        items: &[Item],
        ty_name: &str,
    ) -> Option<JsonValue> {
        for item in items {
            match item {
                Item::Class(cls) if cls.name == ty_name => {
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (cls.span.start, cls.span.end),
                        Some(&cls.name),
                    ));
                }
                Item::Interface(iface) if iface.name == ty_name => {
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (iface.span.start, iface.span.end),
                        Some(&iface.name),
                    ));
                }
                Item::Enum(en) if en.name == ty_name => {
                    return Some(self.create_definition_link(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        (en.span.start, en.span.end),
                        Some(&en.name),
                    ));
                }
                Item::Namespace(ns) => {
                    if let Some(loc) = self.find_type_decl_in_items(
                        origin_text,
                        origin_span,
                        uri,
                        text,
                        &ns.items,
                        ty_name,
                    ) {
                        return Some(loc);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// `textDocument/implementation`: finds all classes implementing an interface or extending
    /// a base class, or all overriding/implementing methods across the workspace.
    pub(super) fn compute_implementation(
        &self,
        uri: &str,
        text: &str,
        line: u32,
        col: u32,
    ) -> Vec<JsonValue> {
        let offset = position_to_offset(text, line, col);
        let Some((word_start, word_end, word)) = extract_word_span_at(text, offset) else {
            return Vec::new();
        };
        let origin_span = (word_start, word_end);

        let doc_ctx = self.resolve_document_context(Some(uri), text, offset);
        let ws_files = self.collect_workspace_syn_files(Some(uri), false);
        let all_progs = doc_ctx.all_progs();

        // Determine whether cursor is on a method (interface/base method) or a type name.
        let mut target_type: Option<String> = None;
        let mut target_method: Option<String> = None;

        if let Some(chain) = extract_dot_chain_before(text, word_start) {
            if let Some(recv) = resolve_chain_type(
                &chain,
                doc_ctx.enclosing_class.as_deref(),
                &doc_ctx.locals,
                &all_progs,
            ) {
                target_type = Some(recv.type_name);
                target_method = Some(word.to_string());
            }
        } else if let Some((_, _, cur_prog)) = doc_ctx.current.as_ref() {
            if let Some(owner) = find_declaring_type_of_member(&cur_prog.items, offset, word) {
                target_type = Some(owner);
                target_method = Some(word.to_string());
            }
        }
        if target_type.is_none() {
            target_type = Some(word.to_string());
        }
        let Some(base_name) = target_type else {
            return Vec::new();
        };

        let mut results = Vec::new();
        let mut seen: HashSet<(String, usize)> = HashSet::new();

        let mut search_sources: Vec<(&str, &str, &Program)> = Vec::new();
        for (u, s, p) in &ws_files {
            search_sources.push((u.as_str(), s.as_str(), p));
        }
        for (u, s, p) in doc_ctx.iter_sources() {
            search_sources.push((u, s, p));
        }

        for (src_uri, src_text, src_prog) in search_sources {
            self.collect_implementations_in_items(
                text,
                origin_span,
                src_uri,
                src_text,
                &src_prog.items,
                &base_name,
                target_method.as_deref(),
                &mut seen,
                &mut results,
            );
        }

        results
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_implementations_in_items(
        &self,
        origin_text: &str,
        origin_span: (usize, usize),
        src_uri: &str,
        src_text: &str,
        items: &[Item],
        base_name: &str,
        target_method: Option<&str>,
        seen: &mut HashSet<(String, usize)>,
        out: &mut Vec<JsonValue>,
    ) {
        for item in items {
            match item {
                Item::Class(cls) => {
                    let is_impl = cls.implements.iter().any(|i| i == base_name)
                        || cls.extends.as_deref() == Some(base_name);
                    if is_impl {
                        if let Some(mname) = target_method {
                            for m in &cls.members {
                                if let ClassMember::Method(method) = m {
                                    if method.func.name == mname
                                        && seen
                                            .insert((src_uri.to_string(), method.func.span.start))
                                    {
                                        out.push(self.create_single_def_entry(
                                            origin_text,
                                            origin_span,
                                            src_uri,
                                            src_text,
                                            (method.func.span.start, method.func.span.end),
                                            Some(&method.func.name),
                                        ));
                                    }
                                }
                            }
                        } else if seen.insert((src_uri.to_string(), cls.span.start)) {
                            out.push(self.create_single_def_entry(
                                origin_text,
                                origin_span,
                                src_uri,
                                src_text,
                                (cls.span.start, cls.span.end),
                                Some(&cls.name),
                            ));
                        }
                    }
                }
                Item::Namespace(ns) => {
                    self.collect_implementations_in_items(
                        origin_text,
                        origin_span,
                        src_uri,
                        src_text,
                        &ns.items,
                        base_name,
                        target_method,
                        seen,
                        out,
                    );
                }
                _ => {}
            }
        }
    }

    /// Emits a single `LocationLink` object (when `supports_definition_link`) or `Location` object,
    /// suitable for array-returning LSP methods like `implementation`.
    #[allow(clippy::too_many_arguments)]
    fn create_single_def_entry(
        &self,
        origin_text: &str,
        origin_span: (usize, usize),
        target_uri: &str,
        target_text: &str,
        target_full_span: (usize, usize),
        target_name: Option<&str>,
    ) -> JsonValue {
        let val = self.create_definition_link(
            origin_text,
            origin_span,
            target_uri,
            target_text,
            target_full_span,
            target_name,
        );
        match val {
            JsonValue::Array(mut arr) => arr.pop().unwrap_or(JsonValue::Null),
            other => other,
        }
    }

    /// Full AST Semantic Tokens covering declarations, type annotations, enum variants,
    /// parameters, local/const variables, functions, methods, fields, and namespaces.
    pub(super) fn compute_semantic_tokens_full(&self, uri: &str, text: &str) -> Vec<u32> {
        let prog = match syntra_syntax::parse(text) {
            Ok(p) => p,
            Err(_) => match self.last_good_programs.get(uri).cloned() {
                Some(p) => p,
                None => return Vec::new(),
            },
        };
        let doc_ctx = self.resolve_document_context(Some(uri), text, 0);
        let all_progs = doc_ctx.all_progs();

        let mut known_classes: HashSet<String> = HashSet::new();
        let mut known_interfaces: HashSet<String> = HashSet::new();
        let mut known_enums: HashSet<String> = HashSet::new();
        let mut known_namespaces: HashSet<String> = HashSet::new();
        let mut known_functions: HashSet<String> = HashSet::new();
        for p in &all_progs {
            collect_known_symbols_for_tokens(
                &p.items,
                &mut known_classes,
                &mut known_interfaces,
                &mut known_enums,
                &mut known_namespaces,
                &mut known_functions,
            );
        }

        // Token type indices matching SEMANTIC_TOKEN_TYPES:
        // 0: class, 1: interface, 2: enum, 3: enumMember, 4: namespace,
        // 5: function, 6: method, 7: property, 8: parameter, 9: variable, 10: type, 11: keyword
        // Modifier bits matching SEMANTIC_TOKEN_MODIFIERS:
        // 1: declaration, 2: static, 4: readonly, 8: async
        let mut raw_tokens: Vec<(u32, u32, u32, u32, u32)> = Vec::new();
        let mut ctx = SemTokenCtx {
            text,
            classes: &known_classes,
            interfaces: &known_interfaces,
            enums: &known_enums,
            namespaces: &known_namespaces,
            functions: &known_functions,
            out: &mut raw_tokens,
        };
        ctx.visit_items(&prog.items);

        raw_tokens.sort_by_key(|t| (t.0, t.1));
        raw_tokens.dedup_by_key(|t| (t.0, t.1));

        let mut encoded = Vec::with_capacity(raw_tokens.len() * 5);
        let mut prev_line = 0u32;
        let mut prev_col = 0u32;
        for (line, col, len, tok_type, tok_mod) in raw_tokens {
            let delta_line = line.saturating_sub(prev_line);
            let delta_start = if delta_line == 0 {
                col.saturating_sub(prev_col)
            } else {
                col
            };
            encoded.push(delta_line);
            encoded.push(delta_start);
            encoded.push(len);
            encoded.push(tok_type);
            encoded.push(tok_mod);
            prev_line = line;
            prev_col = col;
        }
        encoded
    }

    /// `textDocument/inlayHint`: emits inferred variable type hints (`auto` / `func` / `for-in`)
    /// and call-site parameter name hints within the requested viewport range.
    pub(super) fn compute_inlay_hints(
        &self,
        uri: &str,
        text: &str,
        start_line: u32,
        end_line: u32,
    ) -> Vec<JsonValue> {
        let Ok(prog) = syntra_syntax::parse(text) else {
            return Vec::new();
        };
        let doc_ctx = self.resolve_document_context(Some(uri), text, 0);
        let all_progs = doc_ctx.all_progs();
        let range_start = position_to_offset(text, start_line, 0);
        let range_end = position_to_offset(text, end_line.saturating_add(1), 0);

        let mut hints: Vec<JsonValue> = Vec::new();
        let mut locals: Vec<LocalBinding> = Vec::new();
        collect_inlay_hints_in_items(
            text,
            &prog.items,
            range_start,
            range_end,
            None,
            &mut locals,
            &all_progs,
            &mut hints,
        );
        hints
    }

    /// `textDocument/codeLens`: inline Run/Debug lenses on `main()`, Run Test lenses on `test_*()`,
    /// and reference-count lenses on top-level `class` / `interface` / `enum` declarations.
    pub(super) fn compute_code_lenses(&self, uri: &str, text: &str) -> Vec<JsonValue> {
        let Ok(prog) = syntra_syntax::parse(text) else {
            return Vec::new();
        };
        let mut lenses: Vec<JsonValue> = Vec::new();

        for item in &prog.items {
            match item {
                Item::Function(f) if f.name == "main" => {
                    let (l, c) = offset_to_position(text, f.span.start.min(text.len()));
                    let range = make_range(l, c, l, c);
                    lenses.push(make_code_lens(
                        range.clone(),
                        "$(play) Run",
                        "syntra.runFile",
                        vec![],
                    ));
                    lenses.push(make_code_lens(
                        range,
                        "$(debug-alt) Debug",
                        "syntra.debugFile",
                        vec![],
                    ));
                }
                Item::Function(f) if f.name.starts_with("test_") => {
                    let (l, c) = offset_to_position(text, f.span.start.min(text.len()));
                    let range = make_range(l, c, l, c);
                    lenses.push(make_code_lens(
                        range.clone(),
                        "$(beaker) Run Test",
                        "syntra.runSingleTest",
                        vec![
                            JsonValue::String(uri.to_string()),
                            JsonValue::String(f.name.clone()),
                        ],
                    ));
                    lenses.push(make_code_lens(
                        range,
                        "$(rocket) Run Test (Native)",
                        "syntra.runSingleTestNative",
                        vec![
                            JsonValue::String(uri.to_string()),
                            JsonValue::String(f.name.clone()),
                        ],
                    ));
                }
                Item::Class(cls) => {
                    if let Some((l, c, _)) = find_name_in_span(text, cls.span, &cls.name) {
                        let ref_count = self
                            .compute_references_semantic(uri, text, l, c, false)
                            .len();
                        let title = if ref_count == 1 {
                            "1 reference".to_string()
                        } else {
                            format!("{ref_count} references")
                        };
                        lenses.push(make_code_lens(
                            make_range(l, c, l, c),
                            &title,
                            "syntra.showReferences",
                            vec![
                                JsonValue::String(uri.to_string()),
                                JsonValue::Number(l as f64),
                                JsonValue::Number(c as f64),
                            ],
                        ));
                    }
                }
                Item::Interface(iface) => {
                    if let Some((l, c, _)) = find_name_in_span(text, iface.span, &iface.name) {
                        let ref_count = self
                            .compute_references_semantic(uri, text, l, c, false)
                            .len();
                        let title = if ref_count == 1 {
                            "1 reference".to_string()
                        } else {
                            format!("{ref_count} references")
                        };
                        lenses.push(make_code_lens(
                            make_range(l, c, l, c),
                            &title,
                            "syntra.showReferences",
                            vec![
                                JsonValue::String(uri.to_string()),
                                JsonValue::Number(l as f64),
                                JsonValue::Number(c as f64),
                            ],
                        ));
                    }
                }
                Item::Enum(en) => {
                    if let Some((l, c, _)) = find_name_in_span(text, en.span, &en.name) {
                        let ref_count = self
                            .compute_references_semantic(uri, text, l, c, false)
                            .len();
                        let title = if ref_count == 1 {
                            "1 reference".to_string()
                        } else {
                            format!("{ref_count} references")
                        };
                        lenses.push(make_code_lens(
                            make_range(l, c, l, c),
                            &title,
                            "syntra.showReferences",
                            vec![
                                JsonValue::String(uri.to_string()),
                                JsonValue::Number(l as f64),
                                JsonValue::Number(c as f64),
                            ],
                        ));
                    }
                }
                _ => {}
            }
        }
        lenses
    }

    /// Rich code actions appended to auto-imports:
    /// 1. Generate missing `match` arms for enum matches
    /// 2. Implement missing interface methods on `class C implements I`
    /// 3. `Organize Imports` (`source.organizeImports`)
    pub(super) fn compute_rich_code_actions(
        &self,
        uri: &str,
        text: &str,
        params: &JsonValue,
        actions: &mut Vec<JsonValue>,
    ) {
        let range = params.get("range");
        let start_line = range
            .and_then(|r| r.get("start"))
            .and_then(|p| p.get("line"))
            .and_then(json_u32)
            .unwrap_or(0);
        let start_col = range
            .and_then(|r| r.get("start"))
            .and_then(|p| p.get("character"))
            .and_then(json_u32)
            .unwrap_or(0);
        let cursor_offset = position_to_offset(text, start_line, start_col);

        let Ok(prog) = syntra_syntax::parse(text) else {
            return;
        };
        let doc_ctx = self.resolve_document_context(Some(uri), text, cursor_offset);
        let all_progs = doc_ctx.all_progs();

        // 1. Implement missing interface methods when cursor is inside a class with `implements`
        for item in &prog.items {
            if let Item::Class(cls) = item {
                if cls.span.start <= cursor_offset
                    && cursor_offset <= cls.span.end
                    && !cls.implements.is_empty()
                {
                    let existing_methods: HashSet<&str> = cls
                        .members
                        .iter()
                        .filter_map(|m| {
                            if let ClassMember::Method(md) = m {
                                Some(md.func.name.as_str())
                            } else {
                                None
                            }
                        })
                        .collect();

                    for iface_name in &cls.implements {
                        let Some(iface) = all_progs
                            .iter()
                            .find_map(|p| find_interface_decl_in_items(&p.items, iface_name))
                        else {
                            continue;
                        };
                        let missing: Vec<&syntra_syntax::ast::FunctionSig> = iface
                            .methods
                            .iter()
                            .filter(|sig| !existing_methods.contains(sig.name.as_str()))
                            .collect();
                        if missing.is_empty() {
                            continue;
                        }
                        let insert_pos = cls.span.end.saturating_sub(1).min(text.len());
                        let (il, ic) = offset_to_position(text, insert_pos);
                        let mut stub_text = String::new();
                        for sig in missing {
                            let params_s = sig
                                .params
                                .iter()
                                .map(|p| format!("{} {}", format_type_ref(&p.ty), p.name))
                                .collect::<Vec<_>>()
                                .join(", ");
                            let ret_s = sig
                                .return_type
                                .as_ref()
                                .map_or_else(|| "void".to_string(), format_type_ref);
                            let async_kw = if sig.is_async { "async " } else { "" };
                            stub_text.push_str(&format!(
                                "\n    public {async_kw}func {}({params_s}): {ret_s} {{\n        throw new Error(\"Not implemented: {}.{}\");\n    }}\n",
                                sig.name, cls.name, sig.name
                            ));
                        }
                        actions.push(make_quickfix_action(
                            &format!("Implement missing methods from '{iface_name}'"),
                            "quickfix",
                            uri,
                            make_range(il, ic, il, ic),
                            &stub_text,
                        ));
                    }
                }
            }
        }

        // 2. Generate missing match arms when cursor is inside a `match` on an `enum`
        let mut match_nodes: Vec<(&Expr, &[syntra_syntax::ast::MatchArm], Span)> = Vec::new();
        collect_matches_at_offset(&prog.items, cursor_offset, &mut match_nodes);
        for (scrutinee, arms, mspan) in match_nodes {
            let has_wildcard = arms.iter().any(|arm| {
                arm.guard.is_none()
                    && arm.patterns.iter().any(|p| {
                        matches!(
                            p,
                            syntra_syntax::ast::Pattern::Wildcard(_)
                                | syntra_syntax::ast::Pattern::Binding(_, _)
                        )
                    })
            });
            if has_wildcard {
                continue;
            }
            let (ty_name, _, _, _) = infer_type_from_expr(
                scrutinee,
                doc_ctx.enclosing_class.as_deref(),
                &doc_ctx.locals,
                &all_progs,
            );
            let Some(en) = all_progs
                .iter()
                .find_map(|p| find_enum_decl_in_items(&p.items, &ty_name))
            else {
                continue;
            };
            let mut covered: HashSet<&str> = HashSet::new();
            for arm in arms {
                if arm.guard.is_some() {
                    continue;
                }
                for pat in &arm.patterns {
                    if let syntra_syntax::ast::Pattern::EnumVariant { variant, .. } = pat {
                        covered.insert(variant.as_str());
                    }
                }
            }
            let missing_variants: Vec<&syntra_syntax::ast::EnumVariant> = en
                .variants
                .iter()
                .filter(|v| !covered.contains(v.name.as_str()))
                .collect();
            if missing_variants.is_empty() {
                continue;
            }
            let insert_pos = mspan.end.saturating_sub(1).min(text.len());
            let (il, ic) = offset_to_position(text, insert_pos);
            let mut arm_text = String::new();
            for v in missing_variants {
                if v.fields.is_empty() {
                    arm_text.push_str(&format!("        {}.{} => {{}},\n", en.name, v.name));
                } else {
                    let bindings = v
                        .fields
                        .iter()
                        .map(|f| f.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    arm_text.push_str(&format!(
                        "        {}.{}({bindings}) => {{}},\n",
                        en.name, v.name
                    ));
                }
            }
            actions.push(make_quickfix_action(
                &format!("Generate missing match arms for '{}'", en.name),
                "quickfix",
                uri,
                make_range(il, ic, il, ic),
                &arm_text,
            ));
        }

        // 3. Organize Imports (`source.organizeImports`): deduplicate and sort import block
        let mut import_lines: Vec<(u32, String)> = Vec::new();
        for (line_idx, raw) in text.lines().enumerate() {
            let trimmed = raw.trim();
            if trimmed.starts_with("import ") && trimmed.ends_with(';') {
                import_lines.push((line_idx as u32, trimmed.to_string()));
            } else if !trimmed.is_empty() && !trimmed.starts_with("//") && !import_lines.is_empty()
            {
                break;
            }
        }
        if import_lines.len() >= 2 {
            let first_l = import_lines.first().unwrap().0;
            let last_l = import_lines.last().unwrap().0;
            let mut deduped: Vec<String> = Vec::new();
            let mut seen_imp = HashSet::new();
            for (_, line_str) in &import_lines {
                if seen_imp.insert(line_str.clone()) {
                    deduped.push(line_str.clone());
                }
            }
            deduped.sort_by_key(|line| {
                let path = line.split('"').nth(1).unwrap_or(line.as_str());
                let group = if path.starts_with('.') {
                    2u8
                } else if matches!(
                    path,
                    "web"
                        | "http"
                        | "sqlite"
                        | "postgres"
                        | "json"
                        | "crypto"
                        | "email"
                        | "regex"
                        | "cli"
                        | "datetime"
                        | "compress"
                        | "file"
                        | "io"
                        | "map"
                        | "net"
                        | "event_loop"
                        | "system"
                        | "concurrency"
                        | "string_builder"
                ) {
                    0u8
                } else {
                    1u8
                };
                (group, path.to_string(), line.clone())
            });
            let orig_block: Vec<&str> = import_lines.iter().map(|(_, s)| s.as_str()).collect();
            let new_block: Vec<&str> = deduped.iter().map(String::as_str).collect();
            if orig_block != new_block {
                let last_line_len = text
                    .lines()
                    .nth(last_l as usize)
                    .map_or(0, |l| l.encode_utf16().count() as u32);
                actions.push(make_quickfix_action(
                    "Organize Imports",
                    "source.organizeImports",
                    uri,
                    make_range(first_l, 0, last_l, last_line_len),
                    &deduped.join("\n"),
                ));
            }
        }
    }

    /// Auto-import completion catalog for unimported declared workspace packages (`Package.syn`).
    pub(super) fn load_unimported_workspace_package_catalog(
        &self,
        uri: Option<&str>,
        already_imported_specs: &HashSet<String>,
    ) -> Vec<(String, Vec<Item>)> {
        let Some(u) = uri else {
            return Vec::new();
        };
        let Some(doc_path) = uri_to_path(u) else {
            return Vec::new();
        };
        let (workspace_root, _) = Self::discover_stdlib_dirs(doc_path.parent());
        let pkg_roots =
            Self::discover_workspace_package_roots(&doc_path, workspace_root.as_deref());
        let mut catalog = Vec::new();

        for (pkg_name, pkg_root) in pkg_roots {
            if already_imported_specs.contains(&pkg_name)
                || already_imported_specs.contains(&format!("{pkg_name}.syn"))
            {
                continue;
            }
            // Skip self-package
            if let Ok(canon_pkg) = pkg_root.canonicalize() {
                if let Ok(canon_doc) = doc_path.canonicalize() {
                    if canon_doc.starts_with(&canon_pkg) {
                        continue;
                    }
                }
            }
            let imp = syntra_syntax::ast::ImportDecl {
                path: pkg_name.clone(),
                kind: syntra_syntax::ast::ImportKind::Wildcard,
                span: Span::default(),
            };
            let (loaded, _) = self.load_imported_programs_from_imports(u, vec![imp]);
            let Ok(canon_pkg_root) = pkg_root.canonicalize() else {
                continue;
            };
            let mut exported_items = Vec::new();
            for (f_uri, _, prog) in loaded.iter() {
                let in_pkg = uri_to_path(f_uri)
                    .and_then(|p| p.canonicalize().ok())
                    .is_some_and(|c| c.starts_with(&canon_pkg_root));
                if !in_pkg {
                    continue;
                }
                for item in &prog.items {
                    if let Some((name, Visibility::Public)) =
                        syntra_frontend::item_name_and_visibility(item)
                    {
                        if !name.starts_with("__priv_") {
                            exported_items.push(item.clone());
                        }
                    }
                }
            }
            if !exported_items.is_empty() {
                catalog.push((pkg_name, exported_items));
            }
        }
        catalog
    }

    /// `textDocument/selectionRange`: AST-aware smart expand/shrink selection.
    pub(super) fn compute_selection_ranges(
        &self,
        text: &str,
        positions: &[(u32, u32)],
    ) -> Vec<JsonValue> {
        let prog_opt = syntra_syntax::parse(text).ok();
        let mut out = Vec::with_capacity(positions.len());
        for &(line, col) in positions {
            let offset = position_to_offset(text, line, col);
            let mut spans: Vec<(usize, usize)> = Vec::new();
            if let Some((ws, we, _)) = extract_word_span_at(text, offset) {
                spans.push((ws, we));
            }
            if let Some(ref prog) = prog_opt {
                collect_enclosing_spans_in_items(&prog.items, offset, &mut spans);
            }
            spans.push((0, text.len()));
            // Sort innermost -> outermost (smaller length first, then later start)
            spans.sort_by_key(|(s, e)| (e.saturating_sub(*s), std::cmp::Reverse(*s)));
            spans.dedup();
            // Keep strictly expanding nesting chain
            let mut chain: Vec<(usize, usize)> = Vec::new();
            for (s, e) in spans {
                if let Some(&(ps, pe)) = chain.last() {
                    if s <= ps && e >= pe && (s != ps || e != pe) {
                        chain.push((s, e));
                    }
                } else {
                    chain.push((s, e));
                }
            }
            // Build nested LSP SelectionRange from outermost inward
            let mut current: Option<JsonValue> = None;
            for (s, e) in chain.into_iter().rev() {
                let (sl, sc) = offset_to_position(text, s.min(text.len()));
                let (el, ec) = offset_to_position(text, e.min(text.len()));
                let mut node = HashMap::new();
                node.insert("range".to_string(), make_range(sl, sc, el, ec));
                if let Some(parent) = current {
                    node.insert("parent".to_string(), parent);
                }
                current = Some(JsonValue::Object(node));
            }
            if let Some(sel) = current {
                out.push(sel);
            }
        }
        out
    }

    /// `textDocument/rangeFormatting`: formats only the selected line range using full
    /// preceding-line indentation/comment/string context without touching outside lines.
    pub(super) fn compute_range_formatting(
        &self,
        text: &str,
        start_line: u32,
        end_line: u32,
    ) -> Vec<JsonValue> {
        let lines: Vec<&str> = text.lines().collect();
        if lines.is_empty() {
            return Vec::new();
        }
        let sl = (start_line as usize).min(lines.len().saturating_sub(1));
        let el = (end_line as usize).min(lines.len().saturating_sub(1));
        if sl > el {
            return Vec::new();
        }
        let raw_slice = lines[sl..=el].join("\n");
        let formatted_slice = crate::fmt::format_line_range(text, sl, el);
        if formatted_slice == raw_slice {
            return Vec::new();
        }
        let end_col = lines[el].encode_utf16().count() as u32;
        let mut edit = HashMap::new();
        edit.insert(
            "range".to_string(),
            make_range(sl as u32, 0, el as u32, end_col),
        );
        edit.insert("newText".to_string(), JsonValue::String(formatted_slice));
        vec![JsonValue::Object(edit)]
    }

    /// `textDocument/prepareCallHierarchy`
    pub(super) fn compute_prepare_call_hierarchy(
        &self,
        uri: &str,
        text: &str,
        line: u32,
        col: u32,
    ) -> Vec<JsonValue> {
        let offset = position_to_offset(text, line, col);
        let Some((word_start, _word_end, word)) = extract_word_span_at(text, offset) else {
            return Vec::new();
        };
        let doc_ctx = self.resolve_document_context(Some(uri), text, offset);
        let all_progs = doc_ctx.all_progs();

        // Determine (owner_class_opt, callable_name)
        let owner_opt = if let Some(chain) = extract_dot_chain_before(text, word_start) {
            resolve_chain_type(
                &chain,
                doc_ctx.enclosing_class.as_deref(),
                &doc_ctx.locals,
                &all_progs,
            )
            .map(|r| r.type_name)
        } else {
            doc_ctx
                .current
                .as_ref()
                .and_then(|(_, _, p)| find_declaring_type_of_member(&p.items, offset, word))
        };

        for (src_uri, src_text, src_prog) in doc_ctx.iter_sources() {
            if let Some(item) = find_call_hierarchy_item_in_items(
                src_uri,
                src_text,
                &src_prog.items,
                owner_opt.as_deref(),
                word,
            ) {
                return vec![item];
            }
        }
        Vec::new()
    }

    /// `callHierarchy/incomingCalls`
    pub(super) fn compute_incoming_calls(&self, item: &JsonValue) -> Vec<JsonValue> {
        let Some(target_name) = item.get("name").and_then(|n| n.as_str()) else {
            return Vec::new();
        };
        let target_uri = item.get("uri").and_then(|u| u.as_str());
        let target_owner = item
            .get("data")
            .and_then(|d| d.get("owner"))
            .and_then(|o| o.as_str())
            .filter(|s| !s.is_empty());

        let ws_files = self.collect_workspace_syn_files(target_uri, false);
        let mut incoming = Vec::new();

        for (f_uri, f_text, f_prog) in &ws_files {
            if !f_text.contains(target_name) {
                continue;
            }
            collect_incoming_calls_in_items(
                f_uri,
                f_text,
                &f_prog.items,
                None,
                target_owner,
                target_name,
                &mut incoming,
            );
        }
        incoming
    }

    /// `callHierarchy/outgoingCalls`
    pub(super) fn compute_outgoing_calls(&self, item: &JsonValue) -> Vec<JsonValue> {
        let Some(item_uri) = item.get("uri").and_then(|u| u.as_str()) else {
            return Vec::new();
        };
        let Some(item_name) = item.get("name").and_then(|n| n.as_str()) else {
            return Vec::new();
        };
        let item_owner = item
            .get("data")
            .and_then(|d| d.get("owner"))
            .and_then(|o| o.as_str())
            .filter(|s| !s.is_empty());

        let Some((src_text, src_prog)) = self.load_single_uri_program(item_uri) else {
            return Vec::new();
        };
        let Some(body) = find_callable_body_in_items(&src_prog.items, item_owner, item_name) else {
            return Vec::new();
        };

        let doc_ctx = self.resolve_document_context(Some(item_uri), &src_text, body.span.start);
        let mut raw_calls: Vec<(Option<String>, String, Span)> = Vec::new();
        collect_calls_in_block(body, &mut raw_calls);

        let mut grouped: HashMap<(Option<String>, String), Vec<Span>> = HashMap::new();
        for (recv, cname, sp) in raw_calls {
            grouped.entry((recv, cname)).or_default().push(sp);
        }

        let mut outgoing = Vec::new();
        for ((recv_hint, cname), spans) in grouped {
            // Find callee definition across doc_ctx sources
            let mut target_item = None;
            for (su, st, sp) in doc_ctx.iter_sources() {
                if let Some(ch) = find_call_hierarchy_item_in_items(
                    su,
                    st,
                    &sp.items,
                    recv_hint.as_deref(),
                    &cname,
                ) {
                    target_item = Some(ch);
                    break;
                }
            }
            if target_item.is_none() && recv_hint.is_some() {
                for (su, st, sp) in doc_ctx.iter_sources() {
                    if let Some(ch) =
                        find_call_hierarchy_item_in_items(su, st, &sp.items, None, &cname)
                    {
                        target_item = Some(ch);
                        break;
                    }
                }
            }
            if let Some(to_item) = target_item {
                let from_ranges: Vec<JsonValue> = spans
                    .into_iter()
                    .map(|sp| {
                        let (sl, sc) = offset_to_position(&src_text, sp.start.min(src_text.len()));
                        let (el, ec) = offset_to_position(&src_text, sp.end.min(src_text.len()));
                        make_range(sl, sc, el, ec)
                    })
                    .collect();
                let mut call_obj = HashMap::new();
                call_obj.insert("to".to_string(), to_item);
                call_obj.insert("fromRanges".to_string(), JsonValue::Array(from_ranges));
                outgoing.push(JsonValue::Object(call_obj));
            }
        }
        outgoing
    }

    /// `textDocument/prepareTypeHierarchy`
    pub(super) fn compute_prepare_type_hierarchy(
        &self,
        uri: &str,
        text: &str,
        line: u32,
        col: u32,
    ) -> Vec<JsonValue> {
        let offset = position_to_offset(text, line, col);
        let Some((_, _, word)) = extract_word_span_at(text, offset) else {
            return Vec::new();
        };
        let doc_ctx = self.resolve_document_context(Some(uri), text, offset);
        for (src_uri, src_text, src_prog) in doc_ctx.iter_sources() {
            if let Some(ti) =
                find_type_hierarchy_item_in_items(src_uri, src_text, &src_prog.items, word)
            {
                return vec![ti];
            }
        }
        Vec::new()
    }

    /// `typeHierarchy/supertypes`
    pub(super) fn compute_supertypes(&self, item: &JsonValue) -> Vec<JsonValue> {
        let Some(item_uri) = item.get("uri").and_then(|u| u.as_str()) else {
            return Vec::new();
        };
        let Some(name) = item.get("name").and_then(|n| n.as_str()) else {
            return Vec::new();
        };
        let Some((src_text, src_prog)) = self.load_single_uri_program(item_uri) else {
            return Vec::new();
        };
        let Some(cls) = find_class_decl_in_items(&src_prog.items, name) else {
            return Vec::new();
        };

        let mut parent_names: Vec<String> = Vec::new();
        if let Some(ref ext) = cls.extends {
            parent_names.push(ext.clone());
        }
        for imp in &cls.implements {
            parent_names.push(imp.clone());
        }
        if parent_names.is_empty() {
            return Vec::new();
        }

        let doc_ctx = self.resolve_document_context(Some(item_uri), &src_text, cls.span.start);
        let ws_files = self.collect_workspace_syn_files(Some(item_uri), false);
        let mut out = Vec::new();
        let mut seen = HashSet::new();

        for pname in parent_names {
            if !seen.insert(pname.clone()) {
                continue;
            }
            let mut found = None;
            for (su, st, sp) in doc_ctx.iter_sources() {
                if let Some(ti) = find_type_hierarchy_item_in_items(su, st, &sp.items, &pname) {
                    found = Some(ti);
                    break;
                }
            }
            if found.is_none() {
                for (su, st, sp) in &ws_files {
                    if let Some(ti) = find_type_hierarchy_item_in_items(su, st, &sp.items, &pname) {
                        found = Some(ti);
                        break;
                    }
                }
            }
            if let Some(ti) = found {
                out.push(ti);
            }
        }
        out
    }

    /// `typeHierarchy/subtypes`
    pub(super) fn compute_subtypes(&self, item: &JsonValue) -> Vec<JsonValue> {
        let Some(name) = item.get("name").and_then(|n| n.as_str()) else {
            return Vec::new();
        };
        let item_uri = item.get("uri").and_then(|u| u.as_str());
        let ws_files = self.collect_workspace_syn_files(item_uri, false);
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for (f_uri, f_text, f_prog) in &ws_files {
            collect_subtype_items_in_items(f_uri, f_text, &f_prog.items, name, &mut seen, &mut out);
        }
        out
    }

    fn load_single_uri_program(&self, uri: &str) -> Option<(String, Program)> {
        if let Some(open_src) = self.documents.get(uri) {
            if let Ok(p) = syntra_syntax::parse(open_src) {
                return Some((open_src.clone(), p));
            }
            if let Some(p) = self.last_good_programs.get(uri) {
                return Some((open_src.clone(), p.clone()));
            }
        }
        let path = uri_to_path(uri)?;
        let canon = path.canonicalize().ok()?;
        self.parse_cached_file(&canon).ok()
    }

    /// Handles `workspace/didChangeWatchedFiles`: invalidates cached parse & import bundles
    /// for changed disk files and returns refreshed diagnostics for all open documents.
    pub(super) fn handle_watched_files_changed(&self, params: &JsonValue) -> Vec<JsonValue> {
        let Some(changes) = params.get("changes").and_then(|c| c.as_array()) else {
            return Vec::new();
        };
        let mut invalidate_all = false;
        let mut changed_paths: Vec<PathBuf> = Vec::new();
        for ch in changes {
            if let Some(u) = ch.get("uri").and_then(|v| v.as_str()) {
                if u.ends_with("Package.syn")
                    || u.ends_with("syntra.toml")
                    || u.ends_with("syntra.lock")
                {
                    invalidate_all = true;
                }
                if let Some(p) = uri_to_path(u) {
                    changed_paths.push(p.canonicalize().unwrap_or(p));
                }
            }
        }
        if invalidate_all {
            self.file_parse_cache.borrow_mut().clear();
            self.import_bundle_cache.borrow_mut().clear();
        } else {
            let mut fc = self.file_parse_cache.borrow_mut();
            for p in &changed_paths {
                fc.remove(p);
            }
            drop(fc);
            self.import_bundle_cache.borrow_mut().clear();
        }

        let mut notifs = Vec::new();
        for (doc_uri, doc_text) in &self.documents {
            if let Some(diag) = self.publish_diagnostics(doc_uri, doc_text) {
                notifs.push(diag);
            }
        }
        notifs
    }
}

// --- Pure AST helpers for advanced LSP features ---

fn find_declaring_type_of_member(items: &[Item], offset: usize, word: &str) -> Option<String> {
    for item in items {
        match item {
            Item::Class(cls) if cls.span.start <= offset && offset <= cls.span.end => {
                for m in &cls.members {
                    match m {
                        ClassMember::Field(f)
                            if f.name == word && f.span.start <= offset && offset <= f.span.end =>
                        {
                            return Some(cls.name.clone());
                        }
                        ClassMember::Method(md)
                            if md.func.name == word
                                && md.func.span.start <= offset
                                && offset <= md.func.body.span.start =>
                        {
                            return Some(cls.name.clone());
                        }
                        _ => {}
                    }
                }
            }
            Item::Interface(iface) if iface.span.start <= offset && offset <= iface.span.end => {
                for sig in &iface.methods {
                    if sig.name == word && sig.span.start <= offset && offset <= sig.span.end {
                        return Some(iface.name.clone());
                    }
                }
            }
            Item::Enum(en) if en.span.start <= offset && offset <= en.span.end => {
                for v in &en.variants {
                    if v.name == word && v.span.start <= offset && offset <= v.span.end {
                        return Some(en.name.clone());
                    }
                }
                for m in &en.methods {
                    if m.func.name == word
                        && m.func.span.start <= offset
                        && offset <= m.func.body.span.start
                    {
                        return Some(en.name.clone());
                    }
                }
            }
            Item::Namespace(ns) if ns.span.start <= offset && offset <= ns.span.end => {
                if let Some(found) = find_declaring_type_of_member(&ns.items, offset, word) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn collect_member_decl_name_spans(
    text: &str,
    items: &[Item],
    owner_types: &HashSet<String>,
    member_name: &str,
    out: &mut HashSet<(usize, usize)>,
) {
    for item in items {
        let record = |out: &mut HashSet<(usize, usize)>, span: Span| {
            if let Some((s, e)) = find_name_byte_range_in_span(text, span, member_name) {
                out.insert((s, e));
            }
        };
        match item {
            Item::Class(cls) if owner_types.contains(&cls.name) => {
                for m in &cls.members {
                    match m {
                        ClassMember::Field(f) if f.name == member_name => record(out, f.span),
                        ClassMember::Method(md) if md.func.name == member_name => {
                            let header_end = md.func.body.span.start.max(md.func.span.start);
                            record(out, Span::new(md.func.span.start, header_end));
                        }
                        _ => {}
                    }
                }
            }
            Item::Interface(iface) if owner_types.contains(&iface.name) => {
                for sig in &iface.methods {
                    if sig.name == member_name {
                        record(out, sig.span);
                    }
                }
            }
            Item::Enum(en) if owner_types.contains(&en.name) => {
                for v in &en.variants {
                    if v.name == member_name {
                        record(out, v.span);
                    }
                }
                for m in &en.methods {
                    if m.func.name == member_name {
                        let header_end = m.func.body.span.start.max(m.func.span.start);
                        record(out, Span::new(m.func.span.start, header_end));
                    }
                }
            }
            Item::Namespace(ns) => {
                collect_member_decl_name_spans(text, &ns.items, owner_types, member_name, out);
            }
            _ => {}
        }
    }
}

fn find_name_byte_range_in_span(text: &str, span: Span, name: &str) -> Option<(usize, usize)> {
    let start = span.start.min(text.len());
    let end = span.end.min(text.len());
    if start >= end || name.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    let nbytes = name.as_bytes();
    let nlen = nbytes.len();
    let mut i = start;
    while i + nlen <= end {
        if &bytes[i..i + nlen] == nbytes {
            let before_ok =
                i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_');
            let after_ok = i + nlen >= bytes.len()
                || !(bytes[i + nlen].is_ascii_alphanumeric() || bytes[i + nlen] == b'_');
            if before_ok && after_ok {
                return Some((i, i + nlen));
            }
        }
        i += 1;
    }
    None
}

fn is_toplevel_decl_at(items: &[Item], text: &str, offset: usize, name: &str) -> bool {
    for item in items {
        match item {
            Item::Function(f) if f.name == name => {
                let header = Span::new(f.span.start, f.body.span.start.max(f.span.start));
                if let Some((s, e)) = find_name_byte_range_in_span(text, header, name) {
                    if offset >= s && offset < e {
                        return true;
                    }
                }
            }
            Item::Class(c) if c.name == name => {
                if let Some((s, e)) = find_name_byte_range_in_span(text, c.span, name) {
                    if offset >= s && offset < e {
                        return true;
                    }
                }
            }
            Item::Interface(i) if i.name == name => {
                if let Some((s, e)) = find_name_byte_range_in_span(text, i.span, name) {
                    if offset >= s && offset < e {
                        return true;
                    }
                }
            }
            Item::Enum(en) if en.name == name => {
                if let Some((s, e)) = find_name_byte_range_in_span(text, en.span, name) {
                    if offset >= s && offset < e {
                        return true;
                    }
                }
            }
            Item::Namespace(ns) => {
                if ns.name == name {
                    if let Some((s, e)) = find_name_byte_range_in_span(text, ns.span, name) {
                        if offset >= s && offset < e {
                            return true;
                        }
                    }
                }
                if is_toplevel_decl_at(&ns.items, text, offset, name) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn find_interface_decl_in_items<'a>(items: &'a [Item], name: &str) -> Option<&'a InterfaceDecl> {
    for item in items {
        match item {
            Item::Interface(i) if i.name == name => return Some(i),
            Item::Namespace(ns) => {
                if let Some(found) = find_interface_decl_in_items(&ns.items, name) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_enum_decl_in_items<'a>(items: &'a [Item], name: &str) -> Option<&'a EnumDecl> {
    for item in items {
        match item {
            Item::Enum(e) if e.name == name => return Some(e),
            Item::Namespace(ns) => {
                if let Some(found) = find_enum_decl_in_items(&ns.items, name) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_class_decl_in_items<'a>(items: &'a [Item], name: &str) -> Option<&'a ClassDecl> {
    for item in items {
        match item {
            Item::Class(c) if c.name == name => return Some(c),
            Item::Namespace(ns) => {
                if let Some(found) = find_class_decl_in_items(&ns.items, name) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn collect_known_symbols_for_tokens(
    items: &[Item],
    classes: &mut HashSet<String>,
    interfaces: &mut HashSet<String>,
    enums: &mut HashSet<String>,
    namespaces: &mut HashSet<String>,
    functions: &mut HashSet<String>,
) {
    for item in items {
        match item {
            Item::Class(c) => {
                classes.insert(c.name.clone());
            }
            Item::Interface(i) => {
                interfaces.insert(i.name.clone());
            }
            Item::Enum(e) => {
                enums.insert(e.name.clone());
            }
            Item::Function(f) => {
                functions.insert(f.name.clone());
            }
            Item::ExternFunc(e) => {
                functions.insert(e.name.clone());
            }
            Item::Namespace(ns) => {
                namespaces.insert(ns.name.clone());
                collect_known_symbols_for_tokens(
                    &ns.items, classes, interfaces, enums, namespaces, functions,
                );
            }
            _ => {}
        }
    }
}

struct SemTokenCtx<'a> {
    text: &'a str,
    classes: &'a HashSet<String>,
    interfaces: &'a HashSet<String>,
    enums: &'a HashSet<String>,
    namespaces: &'a HashSet<String>,
    functions: &'a HashSet<String>,
    out: &'a mut Vec<(u32, u32, u32, u32, u32)>,
}

impl<'a> SemTokenCtx<'a> {
    fn emit(&mut self, span: Span, name: &str, tok_type: u32, mods: u32) {
        if let Some((l, c, len)) = find_name_in_span(self.text, span, name) {
            self.out.push((l, c, len, tok_type, mods));
        }
    }

    fn emit_type_ref(&mut self, ty: &TypeRef, generics: &HashSet<String>) {
        if !ty.name.is_empty()
            && !matches!(
                ty.name.as_str(),
                "int" | "float" | "bool" | "string" | "void" | "any" | "auto" | "__fn"
            )
        {
            let tok_type = if generics.contains(&ty.name) {
                10 // type (generic parameter)
            } else if self.interfaces.contains(&ty.name) {
                1 // interface
            } else if self.enums.contains(&ty.name) {
                2 // enum
            } else {
                0 // class
            };
            self.emit(ty.span, &ty.name, tok_type, 0);
        }
        for ga in &ty.generic_args {
            self.emit_type_ref(ga, generics);
        }
        if let Some(ref fp) = ty.fn_params {
            for p in fp {
                self.emit_type_ref(p, generics);
            }
        }
        if let Some(ref fr) = ty.fn_return {
            self.emit_type_ref(fr, generics);
        }
    }

    fn visit_items(&mut self, items: &[Item]) {
        for item in items {
            match item {
                Item::Class(cls) => {
                    let header_end = self.text
                        [cls.span.start.min(self.text.len())..cls.span.end.min(self.text.len())]
                        .find('{')
                        .map_or(cls.span.end, |rel| cls.span.start + rel);
                    let header_span = Span::new(cls.span.start, header_end);
                    self.emit(header_span, &cls.name, 0, 1);
                    let generics: HashSet<String> = cls.generic_params.iter().cloned().collect();
                    for gp in &cls.generic_params {
                        self.emit(header_span, gp, 10, 1);
                    }
                    if let Some(ref ext) = cls.extends {
                        self.emit(header_span, ext, 0, 0);
                    }
                    for imp in &cls.implements {
                        self.emit(header_span, imp, 1, 0);
                    }
                    for m in &cls.members {
                        match m {
                            ClassMember::Field(field) => {
                                self.emit_type_ref(&field.ty, &generics);
                                let mods = if field.is_static { 1 | 2 } else { 1 };
                                self.emit(field.span, &field.name, 7, mods);
                                if let Some(ref init) = field.init {
                                    let empty_vars = HashMap::new();
                                    self.visit_expr(init, &generics, &empty_vars);
                                }
                            }
                            ClassMember::Constructor(ctor) => {
                                let mut scope_vars: HashMap<String, (u32, u32)> = HashMap::new();
                                for p in &ctor.params {
                                    self.emit_type_ref(&p.ty, &generics);
                                    self.emit(p.span, &p.name, 8, 1);
                                    scope_vars.insert(p.name.clone(), (8, 0));
                                }
                                self.visit_block(&ctor.body, &generics, &mut scope_vars);
                            }
                            ClassMember::Method(method) => {
                                let mut mods = 1u32;
                                if method.is_static {
                                    mods |= 2;
                                }
                                if method.func.is_async {
                                    mods |= 8;
                                }
                                let fhead = Span::new(
                                    method.func.span.start,
                                    method.func.body.span.start.max(method.func.span.start),
                                );
                                self.emit(fhead, &method.func.name, 6, mods);
                                self.visit_func_body(&method.func, &generics);
                            }
                        }
                    }
                }
                Item::Interface(iface) => {
                    self.emit(iface.span, &iface.name, 1, 1);
                    let empty_g = HashSet::new();
                    for sig in &iface.methods {
                        let mods = if sig.is_async { 1 | 8 } else { 1 };
                        self.emit(sig.span, &sig.name, 6, mods);
                        for p in &sig.params {
                            self.emit_type_ref(&p.ty, &empty_g);
                            self.emit(p.span, &p.name, 8, 1);
                        }
                        if let Some(ref rt) = sig.return_type {
                            self.emit_type_ref(rt, &empty_g);
                        }
                    }
                }
                Item::Enum(en) => {
                    let header_end = self.text
                        [en.span.start.min(self.text.len())..en.span.end.min(self.text.len())]
                        .find('{')
                        .map_or(en.span.end, |rel| en.span.start + rel);
                    self.emit(Span::new(en.span.start, header_end), &en.name, 2, 1);
                    let generics: HashSet<String> = en.generic_params.iter().cloned().collect();
                    for v in &en.variants {
                        self.emit(v.span, &v.name, 3, 1 | 4);
                        for f in &v.fields {
                            self.emit_type_ref(&f.ty, &generics);
                            self.emit(f.span, &f.name, 7, 1);
                        }
                    }
                    for m in &en.methods {
                        let mut mods = 1u32;
                        if m.is_static {
                            mods |= 2;
                        }
                        if m.func.is_async {
                            mods |= 8;
                        }
                        let fhead = Span::new(
                            m.func.span.start,
                            m.func.body.span.start.max(m.func.span.start),
                        );
                        self.emit(fhead, &m.func.name, 6, mods);
                        self.visit_func_body(&m.func, &generics);
                    }
                }
                Item::Function(f) => {
                    let mods = if f.is_async { 1 | 8 } else { 1 };
                    let fhead = Span::new(f.span.start, f.body.span.start.max(f.span.start));
                    self.emit(fhead, &f.name, 5, mods);
                    let generics: HashSet<String> = f.generic_params.iter().cloned().collect();
                    self.visit_func_body(f, &generics);
                }
                Item::ExternFunc(ext) => {
                    self.emit(ext.span, &ext.name, 5, 1);
                }
                Item::Namespace(ns) => {
                    let header_end = self.text
                        [ns.span.start.min(self.text.len())..ns.span.end.min(self.text.len())]
                        .find('{')
                        .map_or(ns.span.end, |rel| ns.span.start + rel);
                    self.emit(Span::new(ns.span.start, header_end), &ns.name, 4, 1);
                    self.visit_items(&ns.items);
                }
                Item::Import(_) => {}
            }
        }
    }

    fn visit_func_body(&mut self, f: &FunctionDecl, outer_generics: &HashSet<String>) {
        let mut generics = outer_generics.clone();
        for gp in &f.generic_params {
            generics.insert(gp.clone());
        }
        let mut scope_vars: HashMap<String, (u32, u32)> = HashMap::new();
        for p in &f.params {
            self.emit_type_ref(&p.ty, &generics);
            self.emit(p.span, &p.name, 8, 1);
            scope_vars.insert(p.name.clone(), (8, 0));
        }
        if let Some(ref rt) = f.return_type {
            self.emit_type_ref(rt, &generics);
        }
        self.visit_block(&f.body, &generics, &mut scope_vars);
    }

    fn visit_block(
        &mut self,
        block: &Block,
        generics: &HashSet<String>,
        scope_vars: &mut HashMap<String, (u32, u32)>,
    ) {
        let snapshot = scope_vars.clone();
        for stmt in &block.statements {
            self.visit_stmt(stmt, generics, scope_vars);
        }
        *scope_vars = snapshot;
    }

    fn visit_stmt(
        &mut self,
        stmt: &Stmt,
        generics: &HashSet<String>,
        scope_vars: &mut HashMap<String, (u32, u32)>,
    ) {
        match stmt {
            Stmt::VarDecl {
                is_const,
                ty,
                name,
                init,
                span,
            } => {
                self.emit_type_ref(ty, generics);
                let decl_mods = if *is_const { 1 | 4 } else { 1 };
                let use_mods = if *is_const { 4 } else { 0 };
                let name_span =
                    Span::new(ty.span.end.min(span.end), init.span().start.min(span.end));
                self.emit(name_span, name, 9, decl_mods);
                self.visit_expr(init, generics, scope_vars);
                scope_vars.insert(name.clone(), (9, use_mods));
            }
            Stmt::Assignment { target, value, .. } | Stmt::CompoundAssign { target, value, .. } => {
                self.visit_expr(target, generics, scope_vars);
                self.visit_expr(value, generics, scope_vars);
            }
            Stmt::Return { value: Some(v), .. } => self.visit_expr(v, generics, scope_vars),
            Stmt::Throw { expr: Some(e), .. } => self.visit_expr(e, generics, scope_vars),
            Stmt::Expr { expr, .. } => self.visit_expr(expr, generics, scope_vars),
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                self.visit_expr(condition, generics, scope_vars);
                self.visit_block(then_branch, generics, scope_vars);
                if let Some(eb) = else_branch {
                    self.visit_block(eb, generics, scope_vars);
                }
            }
            Stmt::While {
                condition, body, ..
            } => {
                self.visit_expr(condition, generics, scope_vars);
                self.visit_block(body, generics, scope_vars);
            }
            Stmt::For {
                init,
                condition,
                update,
                body,
                ..
            } => {
                let snap = scope_vars.clone();
                if let Some(i) = init {
                    self.visit_stmt(i, generics, scope_vars);
                }
                if let Some(c) = condition {
                    self.visit_expr(c, generics, scope_vars);
                }
                if let Some(u) = update {
                    self.visit_stmt(u, generics, scope_vars);
                }
                self.visit_block(body, generics, scope_vars);
                *scope_vars = snap;
            }
            Stmt::ForIn {
                item_name,
                iterable,
                body,
                span,
            } => {
                self.visit_expr(iterable, generics, scope_vars);
                let head_span = Span::new(span.start, iterable.span().start.min(span.end));
                self.emit(head_span, item_name, 9, 1);
                let snap = scope_vars.clone();
                scope_vars.insert(item_name.clone(), (9, 0));
                self.visit_block(body, generics, scope_vars);
                *scope_vars = snap;
            }
            Stmt::TryCatch {
                try_block,
                catches,
                finally_block,
                ..
            } => {
                self.visit_block(try_block, generics, scope_vars);
                for c in catches {
                    let snap = scope_vars.clone();
                    if let Some(ref pt) = c.param_type {
                        self.emit_type_ref(pt, generics);
                    }
                    if let Some(ref cp) = c.param {
                        scope_vars.insert(cp.clone(), (8, 0));
                    }
                    self.visit_block(&c.body, generics, scope_vars);
                    *scope_vars = snap;
                }
                if let Some(fb) = finally_block {
                    self.visit_block(fb, generics, scope_vars);
                }
            }
            Stmt::Match {
                scrutinee,
                arms,
                span,
            } => {
                self.visit_expr(
                    &Expr::Match {
                        scrutinee: Box::new(scrutinee.clone()),
                        arms: arms.clone(),
                        span: *span,
                    },
                    generics,
                    scope_vars,
                );
            }
            _ => {}
        }
    }

    fn visit_expr(
        &mut self,
        expr: &Expr,
        generics: &HashSet<String>,
        scope_vars: &HashMap<String, (u32, u32)>,
    ) {
        match expr {
            Expr::Variable(name, sp) => {
                if let Some(&(tt, mods)) = scope_vars.get(name) {
                    self.emit(*sp, name, tt, mods);
                } else if self.enums.contains(name) {
                    self.emit(*sp, name, 2, 0);
                } else if self.interfaces.contains(name) {
                    self.emit(*sp, name, 1, 0);
                } else if self.classes.contains(name) {
                    self.emit(*sp, name, 0, 0);
                } else if self.namespaces.contains(name) {
                    self.emit(*sp, name, 4, 0);
                } else if self.functions.contains(name) {
                    self.emit(*sp, name, 5, 0);
                }
            }
            Expr::New {
                class_name,
                generic_args,
                args,
                span,
            } => {
                let short = class_name.rsplit('_').next().unwrap_or(class_name);
                self.emit(*span, short, 0, 0);
                for ga in generic_args {
                    self.emit_type_ref(ga, generics);
                }
                for a in args {
                    self.visit_expr(a, generics, scope_vars);
                }
            }
            Expr::Call { callee, args, .. } => {
                match callee.as_ref() {
                    Expr::MemberAccess {
                        object,
                        member,
                        span,
                    }
                    | Expr::SafeMemberAccess {
                        object,
                        member,
                        span,
                    } => {
                        self.visit_expr(object, generics, scope_vars);
                        let mspan = Span::new(object.span().end.min(span.end), span.end);
                        let is_enum_ctor = matches!(
                            object.as_ref(),
                            Expr::Variable(v, _) if self.enums.contains(v)
                        );
                        self.emit(mspan, member, if is_enum_ctor { 3 } else { 6 }, 0);
                    }
                    Expr::Variable(fname, sp) => {
                        self.emit(*sp, fname, 5, 0);
                    }
                    other => self.visit_expr(other, generics, scope_vars),
                }
                for a in args {
                    self.visit_expr(a, generics, scope_vars);
                }
            }
            Expr::SafeCall {
                object,
                member,
                args,
                span,
            } => {
                self.visit_expr(object, generics, scope_vars);
                let mspan = Span::new(object.span().end.min(span.end), span.end);
                self.emit(mspan, member, 6, 0);
                for a in args {
                    self.visit_expr(a, generics, scope_vars);
                }
            }
            Expr::MemberAccess {
                object,
                member,
                span,
            }
            | Expr::SafeMemberAccess {
                object,
                member,
                span,
            } => {
                self.visit_expr(object, generics, scope_vars);
                let mspan = Span::new(object.span().end.min(span.end), span.end);
                let is_enum_val = matches!(
                    object.as_ref(),
                    Expr::Variable(v, _) if self.enums.contains(v)
                );
                let tok = if is_enum_val { 3 } else { 7 };
                let mods = if is_enum_val { 4 } else { 0 };
                self.emit(mspan, member, tok, mods);
            }
            Expr::Binary { left, right, .. } | Expr::NullCoalesce { left, right, .. } => {
                self.visit_expr(left, generics, scope_vars);
                self.visit_expr(right, generics, scope_vars);
            }
            Expr::Unary { expr, .. }
            | Expr::Await { expr, .. }
            | Expr::NonNullAssert { expr, .. } => {
                self.visit_expr(expr, generics, scope_vars);
            }
            Expr::ArrayLit { elements, .. } => {
                for e in elements {
                    self.visit_expr(e, generics, scope_vars);
                }
            }
            Expr::Index { array, index, .. } | Expr::SafeIndex { array, index, .. } => {
                self.visit_expr(array, generics, scope_vars);
                self.visit_expr(index, generics, scope_vars);
            }
            Expr::Lambda {
                params,
                body_expr,
                body_block,
                ..
            } => {
                let mut inner = scope_vars.clone();
                for p in params {
                    self.emit_type_ref(&p.ty, generics);
                    self.emit(p.span, &p.name, 8, 1);
                    inner.insert(p.name.clone(), (8, 0));
                }
                if let Some(be) = body_expr {
                    self.visit_expr(be, generics, &inner);
                }
                if let Some(bb) = body_block {
                    self.visit_block(bb, generics, &mut inner);
                }
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                self.visit_expr(scrutinee, generics, scope_vars);
                for arm in arms {
                    let mut inner = scope_vars.clone();
                    for pat in &arm.patterns {
                        if let syntra_syntax::ast::Pattern::EnumVariant {
                            enum_name,
                            variant,
                            bindings,
                            span: psp,
                            ..
                        } = pat
                        {
                            if !enum_name.is_empty() {
                                self.emit(*psp, enum_name, 2, 0);
                            }
                            self.emit(*psp, variant, 3, 4);
                            for b in bindings {
                                if let syntra_syntax::ast::PatternBinding::Ident(bn, bsp) = b {
                                    if bn != "_" {
                                        self.emit(*bsp, bn, 9, 1);
                                        inner.insert(bn.clone(), (9, 0));
                                    }
                                }
                            }
                        }
                    }
                    if let Some(ref g) = arm.guard {
                        self.visit_expr(g, generics, &inner);
                    }
                    match &arm.body {
                        MatchArmBody::Expr(e) => self.visit_expr(e, generics, &inner),
                        MatchArmBody::Block {
                            stmts,
                            tail_expr,
                            span: bsp,
                        } => {
                            self.visit_block(
                                &Block {
                                    statements: stmts.clone(),
                                    span: *bsp,
                                },
                                generics,
                                &mut inner,
                            );
                            if let Some(te) = tail_expr {
                                self.visit_expr(te, generics, &inner);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_inlay_hints_in_items(
    text: &str,
    items: &[Item],
    range_start: usize,
    range_end: usize,
    enclosing_class: Option<&str>,
    locals: &mut Vec<LocalBinding>,
    all_progs: &[&Program],
    out: &mut Vec<JsonValue>,
) {
    for item in items {
        match item {
            Item::Function(f) if f.span.end >= range_start && f.span.start <= range_end => {
                let saved = locals.len();
                for p in &f.params {
                    let (pt, pg, pa, pn) = type_ref_to_parts(&p.ty);
                    locals.push(LocalBinding {
                        name: p.name.clone(),
                        type_name: pt,
                        generic_args: pg,
                        is_array: pa,
                        is_nullable: pn,
                        is_const: false,
                        is_param: true,
                        span: p.span,
                    });
                }
                collect_inlay_hints_in_block(
                    text,
                    &f.body,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
                locals.truncate(saved);
            }
            Item::Class(cls) if cls.span.end >= range_start && cls.span.start <= range_end => {
                for m in &cls.members {
                    match m {
                        ClassMember::Constructor(ctor)
                            if ctor.span.end >= range_start && ctor.span.start <= range_end =>
                        {
                            let saved = locals.len();
                            for p in &ctor.params {
                                let (pt, pg, pa, pn) = type_ref_to_parts(&p.ty);
                                locals.push(LocalBinding {
                                    name: p.name.clone(),
                                    type_name: pt,
                                    generic_args: pg,
                                    is_array: pa,
                                    is_nullable: pn,
                                    is_const: false,
                                    is_param: true,
                                    span: p.span,
                                });
                            }
                            collect_inlay_hints_in_block(
                                text,
                                &ctor.body,
                                range_start,
                                range_end,
                                Some(&cls.name),
                                locals,
                                all_progs,
                                out,
                            );
                            locals.truncate(saved);
                        }
                        ClassMember::Method(md)
                            if md.func.span.end >= range_start
                                && md.func.span.start <= range_end =>
                        {
                            let saved = locals.len();
                            for p in &md.func.params {
                                let (pt, pg, pa, pn) = type_ref_to_parts(&p.ty);
                                locals.push(LocalBinding {
                                    name: p.name.clone(),
                                    type_name: pt,
                                    generic_args: pg,
                                    is_array: pa,
                                    is_nullable: pn,
                                    is_const: false,
                                    is_param: true,
                                    span: p.span,
                                });
                            }
                            collect_inlay_hints_in_block(
                                text,
                                &md.func.body,
                                range_start,
                                range_end,
                                Some(&cls.name),
                                locals,
                                all_progs,
                                out,
                            );
                            locals.truncate(saved);
                        }
                        _ => {}
                    }
                }
            }
            Item::Namespace(ns) if ns.span.end >= range_start && ns.span.start <= range_end => {
                collect_inlay_hints_in_items(
                    text,
                    &ns.items,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_inlay_hints_in_block(
    text: &str,
    block: &Block,
    range_start: usize,
    range_end: usize,
    enclosing_class: Option<&str>,
    locals: &mut Vec<LocalBinding>,
    all_progs: &[&Program],
    out: &mut Vec<JsonValue>,
) {
    let saved = locals.len();
    for stmt in &block.statements {
        match stmt {
            Stmt::VarDecl {
                is_const,
                ty,
                name,
                init,
                span,
            } => {
                if span.end >= range_start && span.start <= range_end {
                    collect_inlay_hints_in_expr(
                        text,
                        init,
                        range_start,
                        range_end,
                        enclosing_class,
                        locals,
                        all_progs,
                        out,
                    );
                }
                let is_inferred = ty.name == "auto" || ty.name == "func" || ty.name.is_empty();
                let (tn, ga, is_arr, is_null) = if is_inferred {
                    infer_type_from_expr(init, enclosing_class, locals, all_progs)
                } else {
                    type_ref_to_parts(ty)
                };
                if is_inferred
                    && tn != "any"
                    && span.start >= range_start
                    && span.start <= range_end
                {
                    let name_area =
                        Span::new(ty.span.end.min(span.end), init.span().start.min(span.end));
                    if let Some((_, name_end)) = find_name_byte_range_in_span(text, name_area, name)
                    {
                        let (l, c) = offset_to_position(text, name_end);
                        let label = format!(": {}", format_binding_type(&tn, &ga, is_arr, is_null));
                        out.push(make_inlay_hint(l, c, &label, 1, false, true));
                    }
                }
                locals.push(LocalBinding {
                    name: name.clone(),
                    type_name: tn,
                    generic_args: ga,
                    is_array: is_arr,
                    is_nullable: is_null,
                    is_const: *is_const,
                    is_param: false,
                    span: *span,
                });
            }
            Stmt::ForIn {
                item_name,
                iterable,
                body,
                span,
            } => {
                let (iter_ty, iter_gen, iter_arr, _) =
                    infer_type_from_expr(iterable, enclosing_class, locals, all_progs);
                let (elem_ty, elem_gen) = if iter_arr {
                    (iter_ty, iter_gen)
                } else {
                    ("any".to_string(), Vec::new())
                };
                if elem_ty != "any" && span.start >= range_start && span.start <= range_end {
                    let head = Span::new(span.start, iterable.span().start.min(span.end));
                    if let Some((_, name_end)) = find_name_byte_range_in_span(text, head, item_name)
                    {
                        let (l, c) = offset_to_position(text, name_end);
                        let label = format!(
                            ": {}",
                            format_binding_type(&elem_ty, &elem_gen, false, false)
                        );
                        out.push(make_inlay_hint(l, c, &label, 1, false, true));
                    }
                }
                let inner_saved = locals.len();
                locals.push(LocalBinding {
                    name: item_name.clone(),
                    type_name: elem_ty,
                    generic_args: elem_gen,
                    is_array: false,
                    is_nullable: false,
                    is_const: false,
                    is_param: false,
                    span: *span,
                });
                collect_inlay_hints_in_block(
                    text,
                    body,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
                locals.truncate(inner_saved);
            }
            Stmt::Expr { expr, .. } => {
                collect_inlay_hints_in_expr(
                    text,
                    expr,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
            }
            Stmt::Return { value: Some(v), .. } => {
                collect_inlay_hints_in_expr(
                    text,
                    v,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
            }
            Stmt::Assignment { target, value, .. } | Stmt::CompoundAssign { target, value, .. } => {
                collect_inlay_hints_in_expr(
                    text,
                    target,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
                collect_inlay_hints_in_expr(
                    text,
                    value,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
            }
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                collect_inlay_hints_in_expr(
                    text,
                    condition,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
                collect_inlay_hints_in_block(
                    text,
                    then_branch,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
                if let Some(eb) = else_branch {
                    collect_inlay_hints_in_block(
                        text,
                        eb,
                        range_start,
                        range_end,
                        enclosing_class,
                        locals,
                        all_progs,
                        out,
                    );
                }
            }
            Stmt::While {
                condition, body, ..
            } => {
                collect_inlay_hints_in_expr(
                    text,
                    condition,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
                collect_inlay_hints_in_block(
                    text,
                    body,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
            }
            Stmt::TryCatch {
                try_block,
                catches,
                finally_block,
                ..
            } => {
                collect_inlay_hints_in_block(
                    text,
                    try_block,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
                for c in catches {
                    collect_inlay_hints_in_block(
                        text,
                        &c.body,
                        range_start,
                        range_end,
                        enclosing_class,
                        locals,
                        all_progs,
                        out,
                    );
                }
                if let Some(fb) = finally_block {
                    collect_inlay_hints_in_block(
                        text,
                        fb,
                        range_start,
                        range_end,
                        enclosing_class,
                        locals,
                        all_progs,
                        out,
                    );
                }
            }
            _ => {}
        }
    }
    locals.truncate(saved);
}

#[allow(clippy::too_many_arguments)]
fn collect_inlay_hints_in_expr(
    text: &str,
    expr: &Expr,
    range_start: usize,
    range_end: usize,
    enclosing_class: Option<&str>,
    locals: &mut Vec<LocalBinding>,
    all_progs: &[&Program],
    out: &mut Vec<JsonValue>,
) {
    let sp = expr.span();
    if sp.end < range_start || sp.start > range_end {
        return;
    }
    match expr {
        Expr::Call { callee, args, .. } => {
            if !args.is_empty() {
                if let Some(param_names) =
                    resolve_call_param_names(callee, enclosing_class, locals, all_progs)
                {
                    emit_param_hints(text, args, &param_names, range_start, range_end, out);
                }
            }
            collect_inlay_hints_in_expr(
                text,
                callee,
                range_start,
                range_end,
                enclosing_class,
                locals,
                all_progs,
                out,
            );
            for a in args {
                collect_inlay_hints_in_expr(
                    text,
                    a,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
            }
        }
        Expr::New {
            class_name, args, ..
        } => {
            if !args.is_empty() {
                if let Some(param_names) = find_ctor_param_names(all_progs, class_name) {
                    emit_param_hints(text, args, &param_names, range_start, range_end, out);
                }
            }
            for a in args {
                collect_inlay_hints_in_expr(
                    text,
                    a,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
            }
        }
        Expr::SafeCall {
            object,
            member,
            args,
            ..
        } => {
            let mut chain = Vec::new();
            if !args.is_empty() && expr_to_chain(object, &mut chain, false) {
                if let Some(recv) = resolve_chain_type(&chain, enclosing_class, locals, all_progs) {
                    if let Some(pnames) =
                        find_method_param_names(all_progs, &recv.type_name, member)
                    {
                        emit_param_hints(text, args, &pnames, range_start, range_end, out);
                    }
                }
            }
            for a in args {
                collect_inlay_hints_in_expr(
                    text,
                    a,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
            }
        }
        Expr::Binary { left, right, .. } | Expr::NullCoalesce { left, right, .. } => {
            collect_inlay_hints_in_expr(
                text,
                left,
                range_start,
                range_end,
                enclosing_class,
                locals,
                all_progs,
                out,
            );
            collect_inlay_hints_in_expr(
                text,
                right,
                range_start,
                range_end,
                enclosing_class,
                locals,
                all_progs,
                out,
            );
        }
        Expr::Lambda {
            params,
            body_expr,
            body_block,
            ..
        } => {
            let saved = locals.len();
            for p in params {
                let (pt, pg, pa, pn) = type_ref_to_parts(&p.ty);
                locals.push(LocalBinding {
                    name: p.name.clone(),
                    type_name: pt,
                    generic_args: pg,
                    is_array: pa,
                    is_nullable: pn,
                    is_const: false,
                    is_param: true,
                    span: p.span,
                });
            }
            if let Some(be) = body_expr {
                collect_inlay_hints_in_expr(
                    text,
                    be,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
            }
            if let Some(bb) = body_block {
                collect_inlay_hints_in_block(
                    text,
                    bb,
                    range_start,
                    range_end,
                    enclosing_class,
                    locals,
                    all_progs,
                    out,
                );
            }
            locals.truncate(saved);
        }
        _ => {}
    }
}

fn emit_param_hints(
    text: &str,
    args: &[Expr],
    param_names: &[String],
    range_start: usize,
    range_end: usize,
    out: &mut Vec<JsonValue>,
) {
    for (arg, pname) in args.iter().zip(param_names.iter()) {
        if pname.is_empty() || pname == "_" {
            continue;
        }
        // Skip redundant hint when argument is already a variable with the exact same name
        if matches!(arg, Expr::Variable(v, _) if v == pname) {
            continue;
        }
        let asp = arg.span();
        if asp.start < range_start || asp.start > range_end {
            continue;
        }
        let (l, c) = offset_to_position(text, asp.start.min(text.len()));
        out.push(make_inlay_hint(l, c, &format!("{pname}:"), 2, false, true));
    }
}

fn resolve_call_param_names(
    callee: &Expr,
    enclosing_class: Option<&str>,
    locals: &[LocalBinding],
    all_progs: &[&Program],
) -> Option<Vec<String>> {
    match callee {
        Expr::Variable(fname, _) => find_func_param_names(all_progs, fname),
        Expr::MemberAccess { object, member, .. }
        | Expr::SafeMemberAccess { object, member, .. } => {
            let mut chain = Vec::new();
            if expr_to_chain(object, &mut chain, false) {
                if let Some(recv) = resolve_chain_type(&chain, enclosing_class, locals, all_progs) {
                    return find_method_param_names(all_progs, &recv.type_name, member);
                }
            }
            None
        }
        _ => None,
    }
}

fn find_func_param_names(all_progs: &[&Program], name: &str) -> Option<Vec<String>> {
    for p in all_progs {
        for item in &p.items {
            if let Item::Function(f) = item {
                if f.name == name {
                    return Some(f.params.iter().map(|pm| pm.name.clone()).collect());
                }
            }
        }
    }
    None
}

fn find_ctor_param_names(all_progs: &[&Program], class_name: &str) -> Option<Vec<String>> {
    for p in all_progs {
        if let Some(cls) = find_class_decl_in_items(&p.items, class_name) {
            for m in &cls.members {
                if let ClassMember::Constructor(ctor) = m {
                    return Some(ctor.params.iter().map(|pm| pm.name.clone()).collect());
                }
            }
        }
    }
    None
}

fn find_method_param_names(
    all_progs: &[&Program],
    owner: &str,
    member: &str,
) -> Option<Vec<String>> {
    for p in all_progs {
        for item in &p.items {
            match item {
                Item::Class(cls) if cls.name == owner => {
                    for m in &cls.members {
                        if let ClassMember::Method(md) = m {
                            if md.func.name == member {
                                return Some(
                                    md.func.params.iter().map(|pm| pm.name.clone()).collect(),
                                );
                            }
                        }
                    }
                }
                Item::Interface(iface) if iface.name == owner => {
                    for sig in &iface.methods {
                        if sig.name == member {
                            return Some(sig.params.iter().map(|pm| pm.name.clone()).collect());
                        }
                    }
                }
                Item::Enum(en) if en.name == owner => {
                    for v in &en.variants {
                        if v.name == member && !v.fields.is_empty() {
                            return Some(v.fields.iter().map(|f| f.name.clone()).collect());
                        }
                    }
                    for m in &en.methods {
                        if m.func.name == member {
                            return Some(m.func.params.iter().map(|pm| pm.name.clone()).collect());
                        }
                    }
                }
                Item::Namespace(ns) if ns.name == owner => {
                    for sub in &ns.items {
                        if let Item::Function(f) = sub {
                            if f.name == member {
                                return Some(f.params.iter().map(|pm| pm.name.clone()).collect());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn make_inlay_hint(
    line: u32,
    character: u32,
    label: &str,
    kind: i64,
    padding_left: bool,
    padding_right: bool,
) -> JsonValue {
    let mut pos = HashMap::new();
    pos.insert("line".to_string(), JsonValue::Number(line as f64));
    pos.insert("character".to_string(), JsonValue::Number(character as f64));
    let mut hint = HashMap::new();
    hint.insert("position".to_string(), JsonValue::Object(pos));
    hint.insert("label".to_string(), JsonValue::String(label.to_string()));
    hint.insert("kind".to_string(), JsonValue::Number(kind as f64));
    hint.insert("paddingLeft".to_string(), JsonValue::Bool(padding_left));
    hint.insert("paddingRight".to_string(), JsonValue::Bool(padding_right));
    JsonValue::Object(hint)
}

fn make_code_lens(
    range: JsonValue,
    title: &str,
    command: &str,
    arguments: Vec<JsonValue>,
) -> JsonValue {
    let mut cmd = HashMap::new();
    cmd.insert("title".to_string(), JsonValue::String(title.to_string()));
    cmd.insert(
        "command".to_string(),
        JsonValue::String(command.to_string()),
    );
    if !arguments.is_empty() {
        cmd.insert("arguments".to_string(), JsonValue::Array(arguments));
    }
    let mut lens = HashMap::new();
    lens.insert("range".to_string(), range);
    lens.insert("command".to_string(), JsonValue::Object(cmd));
    JsonValue::Object(lens)
}

fn make_quickfix_action(
    title: &str,
    kind: &str,
    uri: &str,
    range: JsonValue,
    new_text: &str,
) -> JsonValue {
    let mut edit = HashMap::new();
    edit.insert("range".to_string(), range);
    edit.insert(
        "newText".to_string(),
        JsonValue::String(new_text.to_string()),
    );
    let mut changes = HashMap::new();
    changes.insert(
        uri.to_string(),
        JsonValue::Array(vec![JsonValue::Object(edit)]),
    );
    let mut ws_edit = HashMap::new();
    ws_edit.insert("changes".to_string(), JsonValue::Object(changes));
    let mut action = HashMap::new();
    action.insert("title".to_string(), JsonValue::String(title.to_string()));
    action.insert("kind".to_string(), JsonValue::String(kind.to_string()));
    action.insert("edit".to_string(), JsonValue::Object(ws_edit));
    JsonValue::Object(action)
}

fn collect_matches_at_offset<'a>(
    items: &'a [Item],
    offset: usize,
    out: &mut Vec<(&'a Expr, &'a [syntra_syntax::ast::MatchArm], Span)>,
) {
    for item in items {
        match item {
            Item::Function(f) if f.span.start <= offset && offset <= f.span.end => {
                collect_matches_in_block(&f.body, offset, out);
            }
            Item::Class(cls) if cls.span.start <= offset && offset <= cls.span.end => {
                for m in &cls.members {
                    match m {
                        ClassMember::Method(md)
                            if md.func.span.start <= offset && offset <= md.func.span.end =>
                        {
                            collect_matches_in_block(&md.func.body, offset, out);
                        }
                        ClassMember::Constructor(c)
                            if c.span.start <= offset && offset <= c.span.end =>
                        {
                            collect_matches_in_block(&c.body, offset, out);
                        }
                        _ => {}
                    }
                }
            }
            Item::Namespace(ns) if ns.span.start <= offset && offset <= ns.span.end => {
                collect_matches_at_offset(&ns.items, offset, out);
            }
            _ => {}
        }
    }
}

fn collect_matches_in_block<'a>(
    block: &'a Block,
    offset: usize,
    out: &mut Vec<(&'a Expr, &'a [syntra_syntax::ast::MatchArm], Span)>,
) {
    for stmt in &block.statements {
        match stmt {
            Stmt::Match {
                scrutinee,
                arms,
                span,
            } if span.start <= offset && offset <= span.end => {
                out.push((scrutinee, arms, *span));
            }
            Stmt::VarDecl { init, .. } => collect_matches_in_expr(init, offset, out),
            Stmt::Expr { expr, .. } => collect_matches_in_expr(expr, offset, out),
            Stmt::Return { value: Some(v), .. } => collect_matches_in_expr(v, offset, out),
            Stmt::If {
                then_branch,
                else_branch,
                ..
            } => {
                if then_branch.span.start <= offset && offset <= then_branch.span.end {
                    collect_matches_in_block(then_branch, offset, out);
                }
                if let Some(eb) = else_branch {
                    if eb.span.start <= offset && offset <= eb.span.end {
                        collect_matches_in_block(eb, offset, out);
                    }
                }
            }
            Stmt::While { body, .. } | Stmt::For { body, .. } | Stmt::ForIn { body, .. } => {
                if body.span.start <= offset && offset <= body.span.end {
                    collect_matches_in_block(body, offset, out);
                }
            }
            _ => {}
        }
    }
}

fn collect_matches_in_expr<'a>(
    expr: &'a Expr,
    offset: usize,
    out: &mut Vec<(&'a Expr, &'a [syntra_syntax::ast::MatchArm], Span)>,
) {
    if let Expr::Match {
        scrutinee,
        arms,
        span,
    } = expr
    {
        if span.start <= offset && offset <= span.end {
            out.push((scrutinee, arms, *span));
        }
    }
}

fn collect_enclosing_spans_in_items(items: &[Item], offset: usize, out: &mut Vec<(usize, usize)>) {
    for item in items {
        match item {
            Item::Function(f) if f.span.start <= offset && offset <= f.span.end => {
                out.push((f.span.start, f.span.end));
                collect_enclosing_spans_in_block(&f.body, offset, out);
            }
            Item::Class(cls) if cls.span.start <= offset && offset <= cls.span.end => {
                out.push((cls.span.start, cls.span.end));
                for m in &cls.members {
                    match m {
                        ClassMember::Field(fd)
                            if fd.span.start <= offset && offset <= fd.span.end =>
                        {
                            out.push((fd.span.start, fd.span.end));
                        }
                        ClassMember::Constructor(c)
                            if c.span.start <= offset && offset <= c.span.end =>
                        {
                            out.push((c.span.start, c.span.end));
                            collect_enclosing_spans_in_block(&c.body, offset, out);
                        }
                        ClassMember::Method(md)
                            if md.func.span.start <= offset && offset <= md.func.span.end =>
                        {
                            out.push((md.func.span.start, md.func.span.end));
                            collect_enclosing_spans_in_block(&md.func.body, offset, out);
                        }
                        _ => {}
                    }
                }
            }
            Item::Enum(en) if en.span.start <= offset && offset <= en.span.end => {
                out.push((en.span.start, en.span.end));
                for v in &en.variants {
                    if v.span.start <= offset && offset <= v.span.end {
                        out.push((v.span.start, v.span.end));
                    }
                }
                for m in &en.methods {
                    if m.func.span.start <= offset && offset <= m.func.span.end {
                        out.push((m.func.span.start, m.func.span.end));
                        collect_enclosing_spans_in_block(&m.func.body, offset, out);
                    }
                }
            }
            Item::Interface(i) if i.span.start <= offset && offset <= i.span.end => {
                out.push((i.span.start, i.span.end));
                for sig in &i.methods {
                    if sig.span.start <= offset && offset <= sig.span.end {
                        out.push((sig.span.start, sig.span.end));
                    }
                }
            }
            Item::Namespace(ns) if ns.span.start <= offset && offset <= ns.span.end => {
                out.push((ns.span.start, ns.span.end));
                collect_enclosing_spans_in_items(&ns.items, offset, out);
            }
            _ => {}
        }
    }
}

fn collect_enclosing_spans_in_block(block: &Block, offset: usize, out: &mut Vec<(usize, usize)>) {
    if block.span.start <= offset && offset <= block.span.end {
        out.push((block.span.start, block.span.end));
    }
    for stmt in &block.statements {
        match stmt {
            Stmt::VarDecl { init, span, .. } if span.start <= offset && offset <= span.end => {
                out.push((span.start, span.end));
                collect_enclosing_spans_in_expr(init, offset, out);
            }
            Stmt::Expr { expr, span } if span.start <= offset && offset <= span.end => {
                out.push((span.start, span.end));
                collect_enclosing_spans_in_expr(expr, offset, out);
            }
            Stmt::Return { value, span } if span.start <= offset && offset <= span.end => {
                out.push((span.start, span.end));
                if let Some(v) = value {
                    collect_enclosing_spans_in_expr(v, offset, out);
                }
            }
            Stmt::Assignment {
                target,
                value,
                span,
            }
            | Stmt::CompoundAssign {
                target,
                value,
                span,
                ..
            } if span.start <= offset && offset <= span.end => {
                out.push((span.start, span.end));
                collect_enclosing_spans_in_expr(target, offset, out);
                collect_enclosing_spans_in_expr(value, offset, out);
            }
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                span,
            } if span.start <= offset && offset <= span.end => {
                out.push((span.start, span.end));
                collect_enclosing_spans_in_expr(condition, offset, out);
                collect_enclosing_spans_in_block(then_branch, offset, out);
                if let Some(eb) = else_branch {
                    collect_enclosing_spans_in_block(eb, offset, out);
                }
            }
            Stmt::While {
                condition,
                body,
                span,
            } if span.start <= offset && offset <= span.end => {
                out.push((span.start, span.end));
                collect_enclosing_spans_in_expr(condition, offset, out);
                collect_enclosing_spans_in_block(body, offset, out);
            }
            Stmt::For { body, span, .. } | Stmt::ForIn { body, span, .. }
                if span.start <= offset && offset <= span.end =>
            {
                out.push((span.start, span.end));
                collect_enclosing_spans_in_block(body, offset, out);
            }
            Stmt::TryCatch {
                try_block,
                catches,
                finally_block,
                span,
            } if span.start <= offset && offset <= span.end => {
                out.push((span.start, span.end));
                collect_enclosing_spans_in_block(try_block, offset, out);
                for c in catches {
                    collect_enclosing_spans_in_block(&c.body, offset, out);
                }
                if let Some(fb) = finally_block {
                    collect_enclosing_spans_in_block(fb, offset, out);
                }
            }
            _ => {}
        }
    }
}

fn collect_enclosing_spans_in_expr(expr: &Expr, offset: usize, out: &mut Vec<(usize, usize)>) {
    let sp = expr.span();
    if sp.start > offset || offset > sp.end {
        return;
    }
    out.push((sp.start, sp.end));
    match expr {
        Expr::Call { callee, args, .. } => {
            collect_enclosing_spans_in_expr(callee, offset, out);
            for a in args {
                collect_enclosing_spans_in_expr(a, offset, out);
            }
        }
        Expr::SafeCall { object, args, .. } => {
            collect_enclosing_spans_in_expr(object, offset, out);
            for a in args {
                collect_enclosing_spans_in_expr(a, offset, out);
            }
        }
        Expr::MemberAccess { object, .. } | Expr::SafeMemberAccess { object, .. } => {
            collect_enclosing_spans_in_expr(object, offset, out);
        }
        Expr::Binary { left, right, .. } | Expr::NullCoalesce { left, right, .. } => {
            collect_enclosing_spans_in_expr(left, offset, out);
            collect_enclosing_spans_in_expr(right, offset, out);
        }
        Expr::Unary { expr, .. } | Expr::Await { expr, .. } | Expr::NonNullAssert { expr, .. } => {
            collect_enclosing_spans_in_expr(expr, offset, out);
        }
        Expr::New { args, .. } => {
            for a in args {
                collect_enclosing_spans_in_expr(a, offset, out);
            }
        }
        Expr::ArrayLit { elements, .. } => {
            for e in elements {
                collect_enclosing_spans_in_expr(e, offset, out);
            }
        }
        Expr::Index { array, index, .. } | Expr::SafeIndex { array, index, .. } => {
            collect_enclosing_spans_in_expr(array, offset, out);
            collect_enclosing_spans_in_expr(index, offset, out);
        }
        Expr::Lambda {
            body_expr,
            body_block,
            ..
        } => {
            if let Some(be) = body_expr {
                collect_enclosing_spans_in_expr(be, offset, out);
            }
            if let Some(bb) = body_block {
                collect_enclosing_spans_in_block(bb, offset, out);
            }
        }
        _ => {}
    }
}

fn make_call_hierarchy_item(
    name: &str,
    owner: Option<&str>,
    kind: i64,
    uri: &str,
    text: &str,
    span: Span,
) -> JsonValue {
    let (sl, sc) = offset_to_position(text, span.start.min(text.len()));
    let (el, ec) = offset_to_position(text, span.end.min(text.len()));
    let full_range = make_range(sl, sc, el, ec);
    let sel_range = find_name_in_span(text, span, name)
        .map(|(l, c, len)| make_range(l, c, l, c + len))
        .unwrap_or_else(|| full_range.clone());
    let mut data = HashMap::new();
    data.insert(
        "owner".to_string(),
        JsonValue::String(owner.unwrap_or("").to_string()),
    );
    let mut obj = HashMap::new();
    obj.insert("name".to_string(), JsonValue::String(name.to_string()));
    obj.insert("kind".to_string(), JsonValue::Number(kind as f64));
    if let Some(o) = owner {
        obj.insert("detail".to_string(), JsonValue::String(o.to_string()));
    }
    obj.insert("uri".to_string(), JsonValue::String(uri.to_string()));
    obj.insert("range".to_string(), full_range);
    obj.insert("selectionRange".to_string(), sel_range);
    obj.insert("data".to_string(), JsonValue::Object(data));
    JsonValue::Object(obj)
}

fn find_call_hierarchy_item_in_items(
    uri: &str,
    text: &str,
    items: &[Item],
    owner_opt: Option<&str>,
    name: &str,
) -> Option<JsonValue> {
    for item in items {
        match item {
            Item::Function(f) if owner_opt.is_none() && f.name == name => {
                return Some(make_call_hierarchy_item(
                    &f.name, None, 12, uri, text, f.span,
                ));
            }
            Item::Class(cls) if owner_opt.is_none_or(|o| o == cls.name) => {
                for m in &cls.members {
                    if let ClassMember::Method(md) = m {
                        if md.func.name == name {
                            return Some(make_call_hierarchy_item(
                                &md.func.name,
                                Some(&cls.name),
                                6,
                                uri,
                                text,
                                md.func.span,
                            ));
                        }
                    }
                }
            }
            Item::Namespace(ns) => {
                if let Some(found) =
                    find_call_hierarchy_item_in_items(uri, text, &ns.items, owner_opt, name)
                {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn find_callable_body_in_items<'a>(
    items: &'a [Item],
    owner_opt: Option<&str>,
    name: &str,
) -> Option<&'a Block> {
    for item in items {
        match item {
            Item::Function(f) if owner_opt.is_none() && f.name == name => return Some(&f.body),
            Item::Class(cls) if owner_opt.is_some_and(|o| o == cls.name) => {
                for m in &cls.members {
                    if let ClassMember::Method(md) = m {
                        if md.func.name == name {
                            return Some(&md.func.body);
                        }
                    }
                }
            }
            Item::Namespace(ns) => {
                if let Some(b) = find_callable_body_in_items(&ns.items, owner_opt, name) {
                    return Some(b);
                }
            }
            _ => {}
        }
    }
    None
}

fn collect_calls_in_block(block: &Block, out: &mut Vec<(Option<String>, String, Span)>) {
    for stmt in &block.statements {
        match stmt {
            Stmt::VarDecl { init, .. } => collect_calls_in_expr(init, out),
            Stmt::Expr { expr, .. } => collect_calls_in_expr(expr, out),
            Stmt::Return { value: Some(v), .. } => collect_calls_in_expr(v, out),
            Stmt::Throw { expr: Some(e), .. } => collect_calls_in_expr(e, out),
            Stmt::Assignment { target, value, .. } | Stmt::CompoundAssign { target, value, .. } => {
                collect_calls_in_expr(target, out);
                collect_calls_in_expr(value, out);
            }
            Stmt::If {
                condition,
                then_branch,
                else_branch,
                ..
            } => {
                collect_calls_in_expr(condition, out);
                collect_calls_in_block(then_branch, out);
                if let Some(eb) = else_branch {
                    collect_calls_in_block(eb, out);
                }
            }
            Stmt::While {
                condition, body, ..
            } => {
                collect_calls_in_expr(condition, out);
                collect_calls_in_block(body, out);
            }
            Stmt::For { body, .. } | Stmt::ForIn { body, .. } => {
                collect_calls_in_block(body, out);
            }
            Stmt::TryCatch {
                try_block,
                catches,
                finally_block,
                ..
            } => {
                collect_calls_in_block(try_block, out);
                for c in catches {
                    collect_calls_in_block(&c.body, out);
                }
                if let Some(fb) = finally_block {
                    collect_calls_in_block(fb, out);
                }
            }
            _ => {}
        }
    }
}

fn collect_calls_in_expr(expr: &Expr, out: &mut Vec<(Option<String>, String, Span)>) {
    match expr {
        Expr::Call { callee, args, span } => {
            match callee.as_ref() {
                Expr::Variable(fname, fsp) => out.push((None, fname.clone(), *fsp)),
                Expr::MemberAccess {
                    object,
                    member,
                    span: msp,
                }
                | Expr::SafeMemberAccess {
                    object,
                    member,
                    span: msp,
                } => {
                    let recv = match object.as_ref() {
                        Expr::Variable(v, _) => Some(v.clone()),
                        _ => None,
                    };
                    out.push((recv, member.clone(), Span::new(object.span().end, msp.end)));
                    collect_calls_in_expr(object, out);
                }
                other => collect_calls_in_expr(other, out),
            }
            let _ = span;
            for a in args {
                collect_calls_in_expr(a, out);
            }
        }
        Expr::SafeCall {
            object,
            member,
            args,
            span,
        } => {
            let recv = match object.as_ref() {
                Expr::Variable(v, _) => Some(v.clone()),
                _ => None,
            };
            out.push((recv, member.clone(), Span::new(object.span().end, span.end)));
            collect_calls_in_expr(object, out);
            for a in args {
                collect_calls_in_expr(a, out);
            }
        }
        Expr::Binary { left, right, .. } | Expr::NullCoalesce { left, right, .. } => {
            collect_calls_in_expr(left, out);
            collect_calls_in_expr(right, out);
        }
        Expr::Unary { expr, .. } | Expr::Await { expr, .. } | Expr::NonNullAssert { expr, .. } => {
            collect_calls_in_expr(expr, out)
        }
        Expr::New { args, .. } => {
            for a in args {
                collect_calls_in_expr(a, out);
            }
        }
        Expr::ArrayLit { elements, .. } => {
            for e in elements {
                collect_calls_in_expr(e, out);
            }
        }
        Expr::Lambda {
            body_expr,
            body_block,
            ..
        } => {
            if let Some(be) = body_expr {
                collect_calls_in_expr(be, out);
            }
            if let Some(bb) = body_block {
                collect_calls_in_block(bb, out);
            }
        }
        _ => {}
    }
}

fn collect_incoming_calls_in_items(
    uri: &str,
    text: &str,
    items: &[Item],
    enclosing_cls: Option<&str>,
    target_owner: Option<&str>,
    target_name: &str,
    out: &mut Vec<JsonValue>,
) {
    let check_body = |caller_name: &str,
                      caller_owner: Option<&str>,
                      caller_kind: i64,
                      caller_span: Span,
                      body: &Block,
                      out: &mut Vec<JsonValue>| {
        let mut calls = Vec::new();
        collect_calls_in_block(body, &mut calls);
        let matching_ranges: Vec<JsonValue> = calls
            .into_iter()
            .filter(|(recv, cname, _)| {
                cname == target_name
                    && (target_owner.is_none() || recv.is_some() || caller_owner == target_owner)
            })
            .map(|(_, _, sp)| {
                let (sl, sc) = offset_to_position(text, sp.start.min(text.len()));
                let (el, ec) = offset_to_position(text, sp.end.min(text.len()));
                make_range(sl, sc, el, ec)
            })
            .collect();
        if !matching_ranges.is_empty() {
            let from_item = make_call_hierarchy_item(
                caller_name,
                caller_owner,
                caller_kind,
                uri,
                text,
                caller_span,
            );
            let mut inc = HashMap::new();
            inc.insert("from".to_string(), from_item);
            inc.insert("fromRanges".to_string(), JsonValue::Array(matching_ranges));
            out.push(JsonValue::Object(inc));
        }
    };

    for item in items {
        match item {
            Item::Function(f) => check_body(&f.name, enclosing_cls, 12, f.span, &f.body, out),
            Item::Class(cls) => {
                for m in &cls.members {
                    if let ClassMember::Method(md) = m {
                        check_body(
                            &md.func.name,
                            Some(&cls.name),
                            6,
                            md.func.span,
                            &md.func.body,
                            out,
                        );
                    }
                }
            }
            Item::Namespace(ns) => {
                collect_incoming_calls_in_items(
                    uri,
                    text,
                    &ns.items,
                    enclosing_cls,
                    target_owner,
                    target_name,
                    out,
                );
            }
            _ => {}
        }
    }
}

fn make_type_hierarchy_item(name: &str, kind: i64, uri: &str, text: &str, span: Span) -> JsonValue {
    let (sl, sc) = offset_to_position(text, span.start.min(text.len()));
    let (el, ec) = offset_to_position(text, span.end.min(text.len()));
    let full_range = make_range(sl, sc, el, ec);
    let sel_range = find_name_in_span(text, span, name)
        .map(|(l, c, len)| make_range(l, c, l, c + len))
        .unwrap_or_else(|| full_range.clone());
    let mut obj = HashMap::new();
    obj.insert("name".to_string(), JsonValue::String(name.to_string()));
    obj.insert("kind".to_string(), JsonValue::Number(kind as f64));
    obj.insert("uri".to_string(), JsonValue::String(uri.to_string()));
    obj.insert("range".to_string(), full_range);
    obj.insert("selectionRange".to_string(), sel_range);
    JsonValue::Object(obj)
}

fn find_type_hierarchy_item_in_items(
    uri: &str,
    text: &str,
    items: &[Item],
    name: &str,
) -> Option<JsonValue> {
    for item in items {
        match item {
            Item::Class(c) if c.name == name => {
                return Some(make_type_hierarchy_item(&c.name, 5, uri, text, c.span));
            }
            Item::Interface(i) if i.name == name => {
                return Some(make_type_hierarchy_item(&i.name, 11, uri, text, i.span));
            }
            Item::Namespace(ns) => {
                if let Some(found) = find_type_hierarchy_item_in_items(uri, text, &ns.items, name) {
                    return Some(found);
                }
            }
            _ => {}
        }
    }
    None
}

fn collect_subtype_items_in_items(
    uri: &str,
    text: &str,
    items: &[Item],
    base_name: &str,
    seen: &mut HashSet<String>,
    out: &mut Vec<JsonValue>,
) {
    for item in items {
        match item {
            Item::Class(c) => {
                if (c.extends.as_deref() == Some(base_name)
                    || c.implements.iter().any(|i| i == base_name))
                    && seen.insert(format!("{uri}:{}", c.name))
                {
                    out.push(make_type_hierarchy_item(&c.name, 5, uri, text, c.span));
                }
            }
            Item::Namespace(ns) => {
                collect_subtype_items_in_items(uri, text, &ns.items, base_name, seen, out);
            }
            _ => {}
        }
    }
}
