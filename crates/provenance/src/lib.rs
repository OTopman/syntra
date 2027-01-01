pub mod ed25519;

pub use ed25519::{parse_fixed_hex, to_hex_bytes, verify_ed25519_signature, Ed25519KeyPair};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use syntra_frontend::Type;
use syntra_sir::ir::{
    BasicBlock, FfiCType, Instruction, MemoryDomain, Op, SirFunction, SirModule, Terminator,
};
use syntra_syntax::ast::BinaryOp;

pub const BUILD_MANIFEST_SCHEMA_VERSION: &str = "2.0.0";
const MAX_MANIFEST_JSON_BYTES: usize = 256 * 1024;

/// Computes a lowercase 64-character SHA-256 hex digest for arbitrary bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    to_hex(&hasher.finalize())
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_canonical_lower_hex(value: &str, expected_len: usize) -> bool {
    value.len() == expected_len
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

struct Sha256Encoder {
    hasher: Sha256,
}

impl Sha256Encoder {
    fn new(domain: &str) -> Self {
        let mut encoder = Self {
            hasher: Sha256::new(),
        };
        encoder.str(domain);
        encoder
    }

    fn u8(&mut self, value: u8) {
        self.hasher.update([value]);
    }

    fn bool(&mut self, value: bool) {
        self.u8(u8::from(value));
    }

    fn u64(&mut self, value: u64) {
        self.hasher.update(value.to_le_bytes());
    }

    fn i64(&mut self, value: i64) {
        self.hasher.update(value.to_le_bytes());
    }

    fn bytes(&mut self, value: &[u8]) {
        self.u64(value.len() as u64);
        self.hasher.update(value);
    }

    fn str(&mut self, value: &str) {
        self.bytes(value.as_bytes());
    }

    fn opt_str(&mut self, value: Option<&str>) {
        match value {
            Some(inner) => {
                self.u8(1);
                self.str(inner);
            }
            None => self.u8(0),
        }
    }

    fn str_slice(&mut self, items: &[String]) {
        self.u64(items.len() as u64);
        for item in items {
            self.str(item);
        }
    }

    fn finish_hex(self) -> String {
        to_hex(&self.hasher.finalize())
    }
}

fn encode_type(enc: &mut Sha256Encoder, ty: &Type) {
    match ty {
        Type::Int => enc.u8(1),
        Type::Float => enc.u8(2),
        Type::Bool => enc.u8(3),
        Type::String => enc.u8(4),
        Type::Void => enc.u8(5),
        Type::Array(inner) => {
            enc.u8(6);
            encode_type(enc, inner);
        }
        Type::Class(name) => {
            enc.u8(7);
            enc.str(name);
        }
        Type::Interface(name) => {
            enc.u8(8);
            enc.str(name);
        }
        Type::GenericParam(name) => {
            enc.u8(9);
            enc.str(name);
        }
        Type::GenericInstance(name, args) => {
            enc.u8(10);
            enc.str(name);
            enc.u64(args.len() as u64);
            for arg in args {
                encode_type(enc, arg);
            }
        }
        Type::Function {
            params,
            return_type,
        } => {
            enc.u8(11);
            enc.u64(params.len() as u64);
            for param in params {
                encode_type(enc, param);
            }
            encode_type(enc, return_type);
        }
        Type::Unknown => enc.u8(12),
        Type::Any => enc.u8(13),
        Type::Null => enc.u8(14),
        Type::Never => enc.u8(15),
        Type::Nullable(inner) => {
            enc.u8(16);
            encode_type(enc, inner);
        }
        Type::Enum(name) => {
            enc.u8(17);
            enc.str(name);
        }
    }
}

fn encode_memory_domain(enc: &mut Sha256Encoder, domain: MemoryDomain) {
    let tag = match domain {
        MemoryDomain::Stack => 1,
        MemoryDomain::Arena => 2,
        MemoryDomain::ReferenceCounted => 3,
        MemoryDomain::TracingManaged => 4,
        MemoryDomain::Static => 5,
    };
    enc.u8(tag);
}

fn encode_binary_op(enc: &mut Sha256Encoder, op: BinaryOp) {
    let tag = match op {
        BinaryOp::Add => 1,
        BinaryOp::Sub => 2,
        BinaryOp::Mul => 3,
        BinaryOp::Div => 4,
        BinaryOp::Mod => 5,
        BinaryOp::EqualEqual => 6,
        BinaryOp::NotEqual => 7,
        BinaryOp::Less => 8,
        BinaryOp::LessEqual => 9,
        BinaryOp::Greater => 10,
        BinaryOp::GreaterEqual => 11,
        BinaryOp::And => 12,
        BinaryOp::Or => 13,
        BinaryOp::BitwiseAnd => 14,
        BinaryOp::BitwiseOr => 15,
        BinaryOp::BitwiseXor => 16,
        BinaryOp::Shl => 17,
        BinaryOp::Shr => 18,
    };
    enc.u8(tag);
}

fn encode_op(enc: &mut Sha256Encoder, op: &Op) {
    match op {
        Op::ConstInt(value) => {
            enc.u8(1);
            enc.i64(*value);
        }
        Op::ConstFloat(value) => {
            enc.u8(2);
            enc.u64(value.to_bits());
        }
        Op::ConstBool(value) => {
            enc.u8(3);
            enc.bool(*value);
        }
        Op::ConstString(value) => {
            enc.u8(4);
            enc.str(value);
        }
        Op::ConstNull => enc.u8(5),
        Op::Binary { op, left, right } => {
            enc.u8(6);
            encode_binary_op(enc, *op);
            enc.u64(left.0 as u64);
            enc.u64(right.0 as u64);
        }
        Op::Alloc { domain, ty } => {
            enc.u8(7);
            encode_memory_domain(enc, *domain);
            encode_type(enc, ty);
        }
        Op::Load { ptr } => {
            enc.u8(8);
            enc.u64(ptr.0 as u64);
        }
        Op::Store { ptr, val } => {
            enc.u8(9);
            enc.u64(ptr.0 as u64);
            enc.u64(val.0 as u64);
        }
        Op::GetField {
            object,
            field_name,
            offset,
        } => {
            enc.u8(10);
            enc.u64(object.0 as u64);
            enc.str(field_name);
            enc.u64(*offset as u64);
        }
        Op::SetField {
            object,
            field_name,
            offset,
            val,
        } => {
            enc.u8(11);
            enc.u64(object.0 as u64);
            enc.str(field_name);
            enc.u64(*offset as u64);
            enc.u64(val.0 as u64);
        }
        Op::AllocArray { elem_ty, len } => {
            enc.u8(12);
            encode_type(enc, elem_ty);
            enc.u64(len.0 as u64);
        }
        Op::GetIndex { array, index } => {
            enc.u8(13);
            enc.u64(array.0 as u64);
            enc.u64(index.0 as u64);
        }
        Op::SetIndex { array, index, val } => {
            enc.u8(14);
            enc.u64(array.0 as u64);
            enc.u64(index.0 as u64);
            enc.u64(val.0 as u64);
        }
        Op::ArrayLength { array } => {
            enc.u8(15);
            enc.u64(array.0 as u64);
        }
        Op::IntToFloat(val) => {
            enc.u8(20);
            enc.u64(val.0 as u64);
        }
        Op::Call { func_name, args } => {
            enc.u8(16);
            enc.str(func_name);
            enc.u64(args.len() as u64);
            for arg in args {
                enc.u64(arg.0 as u64);
            }
        }
        Op::FuncAddr { func_name } => {
            enc.u8(17);
            enc.str(func_name);
        }
        Op::NewObject {
            class_name,
            domain,
            args,
        } => {
            enc.u8(18);
            enc.str(class_name);
            encode_memory_domain(enc, *domain);
            enc.u64(args.len() as u64);
            for arg in args {
                enc.u64(arg.0 as u64);
            }
        }
        Op::Guard {
            cond,
            deopt_target,
            deopt_args,
            reason,
        } => {
            enc.u8(19);
            enc.u64(cond.0 as u64);
            enc.u64(deopt_target.0 as u64);
            enc.u64(deopt_args.len() as u64);
            for arg in deopt_args {
                enc.u64(arg.0 as u64);
            }
            enc.str(reason);
        }
    }
}

fn encode_instruction(enc: &mut Sha256Encoder, inst: &Instruction) {
    enc.u64(inst.result.0 as u64);
    encode_type(enc, &inst.ty);
    encode_op(enc, &inst.op);
}

fn encode_terminator(enc: &mut Sha256Encoder, terminator: &Terminator) {
    match terminator {
        Terminator::Return(value, _) => {
            enc.u8(1);
            match value {
                Some(vid) => {
                    enc.u8(1);
                    enc.u64(vid.0 as u64);
                }
                None => enc.u8(0),
            }
        }
        Terminator::Branch(target, args, _) => {
            enc.u8(2);
            enc.u64(target.0 as u64);
            enc.u64(args.len() as u64);
            for arg in args {
                enc.u64(arg.0 as u64);
            }
        }
        Terminator::CondBranch {
            cond,
            then_block,
            then_args,
            else_block,
            else_args,
            ..
        } => {
            enc.u8(3);
            enc.u64(cond.0 as u64);
            enc.u64(then_block.0 as u64);
            enc.u64(then_args.len() as u64);
            for arg in then_args {
                enc.u64(arg.0 as u64);
            }
            enc.u64(else_block.0 as u64);
            enc.u64(else_args.len() as u64);
            for arg in else_args {
                enc.u64(arg.0 as u64);
            }
        }
    }
}

fn encode_block(enc: &mut Sha256Encoder, block: &BasicBlock) {
    enc.u64(block.id.0 as u64);
    enc.u64(block.params.len() as u64);
    for (vid, ty) in &block.params {
        enc.u64(vid.0 as u64);
        encode_type(enc, ty);
    }
    enc.u64(block.instructions.len() as u64);
    for inst in &block.instructions {
        encode_instruction(enc, inst);
    }
    encode_terminator(enc, &block.terminator);
}

fn encode_function(enc: &mut Sha256Encoder, func: &SirFunction) {
    enc.str(&func.name);
    enc.u64(func.entry_block.0 as u64);
    enc.u64(func.params.len() as u64);
    for param in &func.params {
        enc.u64(param.id.0 as u64);
        enc.str(&param.name);
        encode_type(enc, &param.ty);
    }
    encode_type(enc, &func.return_type);
    enc.u64(func.blocks.len() as u64);
    for block in &func.blocks {
        encode_block(enc, block);
    }
}

/// Computes a canonical cryptographic SHA-256 digest over all loaded source files.
/// Entries are sorted deterministically by `(logical_path, content)`.
pub fn compute_source_digest(sources: &[(String, String)]) -> (String, Vec<String>) {
    let mut ordered: Vec<(&str, &str)> = sources
        .iter()
        .map(|(path, content)| (path.as_str(), content.as_str()))
        .collect();
    ordered.sort_unstable();

    let mut enc = Sha256Encoder::new("syntra.provenance.sources.v2");
    enc.u64(ordered.len() as u64);
    let mut files = Vec::with_capacity(ordered.len());
    for (path, content) in ordered {
        enc.str(path);
        enc.str(content);
        files.push(path.to_string());
    }
    (enc.finish_hex(), files)
}

fn ffi_c_type_tag(ty: FfiCType) -> u8 {
    match ty {
        FfiCType::Void => 1,
        FfiCType::I32 => 2,
        FfiCType::U32 => 3,
        FfiCType::I64 => 4,
        FfiCType::F32 => 5,
        FfiCType::F64 => 6,
        FfiCType::Bool => 7,
        FfiCType::Ptr => 8,
        FfiCType::CString => 9,
    }
}

fn encode_ffi_c_type(enc: &mut Sha256Encoder, ty: FfiCType) {
    enc.u8(ffi_c_type_tag(ty));
}

/// Computes a canonical cryptographic SHA-256 digest over the complete semantic SIR module:
/// module name, sorted class sizes, function signatures, parameters, return types,
/// basic block parameters, every instruction op/type/operand, every terminator, and all FFI imports.
pub fn compute_sir_digest(module: &SirModule) -> String {
    let mut enc = Sha256Encoder::new("syntra.provenance.sir.v2");
    enc.str(&module.name);

    let mut class_sizes: Vec<(&String, &usize)> = module.class_sizes.iter().collect();
    class_sizes.sort_by_key(|a| a.0);
    enc.u64(class_sizes.len() as u64);
    for (class_name, size) in class_sizes {
        enc.str(class_name);
        enc.u64(*size as u64);
    }

    enc.u64(module.functions.len() as u64);
    for func in &module.functions {
        encode_function(&mut enc, func);
    }

    let mut exts: Vec<&syntra_sir::ir::SirExternFunc> = module.extern_funcs.iter().collect();
    exts.sort_by(|a, b| {
        let a_c_params: Vec<u8> = a
            .param_c_types
            .iter()
            .copied()
            .map(ffi_c_type_tag)
            .collect();
        let b_c_params: Vec<u8> = b
            .param_c_types
            .iter()
            .copied()
            .map(ffi_c_type_tag)
            .collect();
        (
            &a.name,
            &a.abi,
            &a.library,
            &a.symbol,
            a.params.len(),
            &a_c_params,
            ffi_c_type_tag(a.return_c_type),
        )
            .cmp(&(
                &b.name,
                &b.abi,
                &b.library,
                &b.symbol,
                b.params.len(),
                &b_c_params,
                ffi_c_type_tag(b.return_c_type),
            ))
    });
    enc.str("ffi_imports");
    enc.u64(exts.len() as u64);
    for ext in exts {
        enc.str(&ext.name);
        enc.str(&ext.abi);
        enc.opt_str(ext.library.as_deref());
        enc.str(&ext.symbol);
        enc.u64(ext.params.len() as u64);
        for p in &ext.params {
            encode_type(&mut enc, p);
        }
        encode_type(&mut enc, &ext.return_type);
        enc.u64(ext.param_c_types.len() as u64);
        for c_ty in &ext.param_c_types {
            encode_ffi_c_type(&mut enc, *c_ty);
        }
        encode_ffi_c_type(&mut enc, ext.return_c_type);
    }
    enc.finish_hex()
}

/// Complete provenance inputs required to construct a tamper-evident [`BuildIdentity`].
#[derive(Debug, Clone)]
pub struct BuildIdentityInputs<'a> {
    pub sources: &'a [(String, String)],
    pub module: &'a SirModule,
    pub target_triple: &'a str,
    pub compiler_version: &'a str,
    pub build_mode: &'a str,
    pub applied_strategies: &'a [String],
    pub dependency_lock_digest: Option<&'a str>,
    pub approval_digest: Option<&'a str>,
    pub profile_digest: Option<&'a str>,
    pub policy_digest: Option<&'a str>,
}

/// BuildIdentity records cryptographic SHA-256 provenance for Syntra compilation artefacts (Specification 09).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildIdentity {
    pub schema_version: String,
    pub source_digest: String,
    pub source_files: Vec<String>,
    pub sir_digest: String,
    pub target_triple: String,
    pub compiler_version: String,
    pub build_mode: String,
    pub applied_strategies: Vec<String>,
    pub dependency_lock_digest: Option<String>,
    pub approval_digest: Option<String>,
    pub profile_digest: Option<String>,
    pub policy_digest: Option<String>,
    pub composite_manifest_id: String,
    pub signer_public_key: Option<String>,
    pub signature: Option<String>,
}

impl BuildIdentity {
    /// Computes a full cryptographic `BuildIdentity` binding sources, SIR, target,
    /// compiler version, build mode, executed strategies, dependency lockfile,
    /// approval metadata, profile lockfile, and policy configuration.
    pub fn compute_from_inputs(inputs: &BuildIdentityInputs<'_>) -> Self {
        let (source_digest, source_files) = compute_source_digest(inputs.sources);
        let sir_digest = compute_sir_digest(inputs.module);

        let mut identity = Self {
            schema_version: BUILD_MANIFEST_SCHEMA_VERSION.to_string(),
            source_digest,
            source_files,
            sir_digest,
            target_triple: inputs.target_triple.to_string(),
            compiler_version: inputs.compiler_version.to_string(),
            build_mode: inputs.build_mode.to_string(),
            applied_strategies: inputs.applied_strategies.to_vec(),
            dependency_lock_digest: inputs.dependency_lock_digest.map(ToString::to_string),
            approval_digest: inputs.approval_digest.map(ToString::to_string),
            profile_digest: inputs.profile_digest.map(ToString::to_string),
            policy_digest: inputs.policy_digest.map(ToString::to_string),
            composite_manifest_id: String::new(),
            signer_public_key: None,
            signature: None,
        };
        identity.composite_manifest_id = identity.compute_composite_id();
        identity
    }

    /// Convenience constructor for single-source standard builds.
    pub fn compute(source: &str, module: &SirModule, target: &str, strategies: &[String]) -> Self {
        let single_source = [("<root>".to_string(), source.to_string())];
        Self::compute_from_inputs(&BuildIdentityInputs {
            sources: &single_source,
            module,
            target_triple: target,
            compiler_version: env!("CARGO_PKG_VERSION"),
            build_mode: "standard",
            applied_strategies: strategies,
            dependency_lock_digest: None,
            approval_digest: None,
            profile_digest: None,
            policy_digest: None,
        })
    }

    /// Recomputes the canonical SHA-256 `composite_manifest_id` over all provenance fields.
    pub fn compute_composite_id(&self) -> String {
        let mut enc = Sha256Encoder::new("syntra.provenance.manifest.v2");
        enc.str(&self.schema_version);
        enc.str(&self.source_digest);
        enc.str_slice(&self.source_files);
        enc.str(&self.sir_digest);
        enc.str(&self.target_triple);
        enc.str(&self.compiler_version);
        enc.str(&self.build_mode);
        enc.str_slice(&self.applied_strategies);
        enc.opt_str(self.dependency_lock_digest.as_deref());
        enc.opt_str(self.approval_digest.as_deref());
        enc.opt_str(self.profile_digest.as_deref());
        enc.opt_str(self.policy_digest.as_deref());
        enc.finish_hex()
    }

    /// Verifies schema version, SHA-256 digest formats, required metadata, and tamper-evident
    /// `composite_manifest_id` integrity.
    pub fn verify(&self) -> Result<(), String> {
        if self.schema_version != BUILD_MANIFEST_SCHEMA_VERSION {
            return Err(format!(
                "unsupported build manifest schema version '{}', expected '{}'",
                self.schema_version, BUILD_MANIFEST_SCHEMA_VERSION
            ));
        }
        if !is_sha256_hex(&self.source_digest) {
            return Err("invalid source_digest: expected 64-character SHA-256 hex".to_string());
        }
        if !is_sha256_hex(&self.sir_digest) {
            return Err("invalid sir_digest: expected 64-character SHA-256 hex".to_string());
        }
        if !is_sha256_hex(&self.composite_manifest_id) {
            return Err(
                "invalid composite_manifest_id: expected 64-character SHA-256 hex".to_string(),
            );
        }
        if self.target_triple.trim().is_empty() {
            return Err("target_triple cannot be empty".to_string());
        }
        if self.compiler_version.trim().is_empty() {
            return Err("compiler_version cannot be empty".to_string());
        }
        if self.build_mode.trim().is_empty() {
            return Err("build_mode cannot be empty".to_string());
        }
        let mut seen_sources = HashSet::with_capacity(self.source_files.len());
        for src in &self.source_files {
            if src.trim().is_empty() {
                return Err("source_files cannot contain empty paths".to_string());
            }
            if !seen_sources.insert(src.as_str()) {
                return Err(format!("duplicate source file '{src}' in build manifest"));
            }
        }
        for (field, maybe_digest) in [
            ("dependency_lock_digest", &self.dependency_lock_digest),
            ("approval_digest", &self.approval_digest),
            ("profile_digest", &self.profile_digest),
            ("policy_digest", &self.policy_digest),
        ] {
            if let Some(digest) = maybe_digest {
                if !is_sha256_hex(digest) {
                    return Err(format!(
                        "invalid {field}: expected 64-character lowercase SHA-256 hex"
                    ));
                }
            }
        }
        let expected = self.compute_composite_id();
        if self.composite_manifest_id != expected {
            return Err(format!(
                "manifest integrity mismatch: expected composite_manifest_id '{expected}', found '{}'",
                self.composite_manifest_id
            ));
        }
        Ok(())
    }

    fn signature_payload(&self, signer_pk_hex: &str) -> Vec<u8> {
        format!(
            "syntra.provenance.sig.v2:{}:{}",
            self.composite_manifest_id,
            signer_pk_hex.to_ascii_lowercase()
        )
        .into_bytes()
    }

    /// Signs the verified `composite_manifest_id` using an Ed25519 keypair.
    pub fn sign_with_keypair(&mut self, keypair: &Ed25519KeyPair) -> Result<(), String> {
        self.verify()?;
        let pk_hex = keypair.public_key_hex();
        let payload = self.signature_payload(&pk_hex);
        let sig = keypair.sign(&payload);
        self.signer_public_key = Some(pk_hex);
        self.signature = Some(to_hex_bytes(&sig));
        Ok(())
    }

    /// Signs the verified manifest using a 64-hex-character Ed25519 seed.
    pub fn sign_with_seed_hex(&mut self, seed_hex: &str) -> Result<(), String> {
        let kp = Ed25519KeyPair::from_seed_hex(seed_hex)?;
        self.sign_with_keypair(&kp)
    }

    /// Verifies manifest digest integrity and any embedded (or required) Ed25519 signature.
    pub fn verify_with_signature(
        &self,
        expected_signer_hex: Option<&str>,
        require_signature: bool,
    ) -> Result<(), String> {
        self.verify()?;
        match (&self.signer_public_key, &self.signature) {
            (Some(pk_hex), Some(sig_hex)) => {
                if !is_canonical_lower_hex(pk_hex, 64) {
                    return Err(
                        "non-canonical signer_public_key: expected 64 lowercase hex characters"
                            .to_string(),
                    );
                }
                if !is_canonical_lower_hex(sig_hex, 128) {
                    return Err(
                        "non-canonical manifest signature: expected 128 lowercase hex characters"
                            .to_string(),
                    );
                }
                let pk = parse_fixed_hex::<32>(pk_hex, "signer_public_key")?;
                let sig = parse_fixed_hex::<64>(sig_hex, "manifest signature")?;
                if let Some(exp_hex) = expected_signer_hex {
                    let exp_pk = parse_fixed_hex::<32>(exp_hex, "expected signer public key")?;
                    if pk != exp_pk {
                        return Err(format!(
                            "manifest signer mismatch: expected '{}', found '{}'",
                            to_hex_bytes(&exp_pk),
                            to_hex_bytes(&pk)
                        ));
                    }
                }
                let canonical_pk_hex = to_hex_bytes(&pk);
                let payload = self.signature_payload(&canonical_pk_hex);
                verify_ed25519_signature(&pk, &payload, &sig)
            }
            (None, None) => {
                if require_signature || expected_signer_hex.is_some() {
                    Err("manifest is unsigned: expected an Ed25519 signature".to_string())
                } else {
                    Ok(())
                }
            }
            _ => Err(
                "incomplete manifest signature metadata: both signer_public_key and signature must be present"
                    .to_string(),
            ),
        }
    }

    pub fn to_manifest_text(&self) -> String {
        format!(
            "--- Syntra Build Manifest ---\n\
             Schema Version: {}\n\
             Manifest ID: {}\n\
             Compiler Version: {}\n\
             Target Architecture: {}\n\
             Build Mode: {}\n\
             Source Digest: {}\n\
             Source Files: {}\n\
             SIR Digest: {}\n\
             Dependency Lock Digest: {}\n\
             Approval Digest: {}\n\
             Profile Digest: {}\n\
             Policy Digest: {}\n\
             Signer Public Key: {}\n\
             Manifest Signature: {}\n\
             Applied Strategies: {}\n",
            self.schema_version,
            self.composite_manifest_id,
            self.compiler_version,
            self.target_triple,
            self.build_mode,
            self.source_digest,
            if self.source_files.is_empty() {
                "none".to_string()
            } else {
                self.source_files.join(", ")
            },
            self.sir_digest,
            self.dependency_lock_digest.as_deref().unwrap_or("none"),
            self.approval_digest.as_deref().unwrap_or("none"),
            self.profile_digest.as_deref().unwrap_or("none"),
            self.policy_digest.as_deref().unwrap_or("none"),
            self.signer_public_key.as_deref().unwrap_or("unsigned"),
            self.signature.as_deref().unwrap_or("unsigned"),
            if self.applied_strategies.is_empty() {
                "none (baseline)".to_string()
            } else {
                self.applied_strategies.join(", ")
            }
        )
    }

    /// Serializes this `BuildIdentity` into canonical, strictly escaped JSON.
    pub fn to_manifest_json(&self) -> String {
        let mut out = String::from("{");
        let mut first = true;
        push_str_field(&mut out, &mut first, "schema_version", &self.schema_version);
        push_str_field(&mut out, &mut first, "source_digest", &self.source_digest);
        push_str_array_field(&mut out, &mut first, "source_files", &self.source_files);
        push_str_field(&mut out, &mut first, "sir_digest", &self.sir_digest);
        push_str_field(&mut out, &mut first, "target_triple", &self.target_triple);
        push_str_field(
            &mut out,
            &mut first,
            "compiler_version",
            &self.compiler_version,
        );
        push_str_field(&mut out, &mut first, "build_mode", &self.build_mode);
        push_str_array_field(
            &mut out,
            &mut first,
            "applied_strategies",
            &self.applied_strategies,
        );
        push_opt_str_field(
            &mut out,
            &mut first,
            "dependency_lock_digest",
            self.dependency_lock_digest.as_deref(),
        );
        push_opt_str_field(
            &mut out,
            &mut first,
            "approval_digest",
            self.approval_digest.as_deref(),
        );
        push_opt_str_field(
            &mut out,
            &mut first,
            "profile_digest",
            self.profile_digest.as_deref(),
        );
        push_opt_str_field(
            &mut out,
            &mut first,
            "policy_digest",
            self.policy_digest.as_deref(),
        );
        push_str_field(
            &mut out,
            &mut first,
            "composite_manifest_id",
            &self.composite_manifest_id,
        );
        push_opt_str_field(
            &mut out,
            &mut first,
            "signer_public_key",
            self.signer_public_key.as_deref(),
        );
        push_opt_str_field(&mut out, &mut first, "signature", self.signature.as_deref());
        out.push('}');
        out
    }

    /// Parses and cryptographically verifies a canonical JSON build manifest.
    pub fn from_manifest_json(raw: &str) -> Result<Self, String> {
        let mut fields = parse_manifest_json_object(raw)
            .ok_or_else(|| "malformed build manifest JSON".to_string())?;

        let schema_version = take_string(&mut fields, "schema_version")?;
        let source_digest = take_string(&mut fields, "source_digest")?;
        let source_files = take_string_array(&mut fields, "source_files")?;
        let sir_digest = take_string(&mut fields, "sir_digest")?;
        let target_triple = take_string(&mut fields, "target_triple")?;
        let compiler_version = take_string(&mut fields, "compiler_version")?;
        let build_mode = take_string(&mut fields, "build_mode")?;
        let applied_strategies = take_string_array(&mut fields, "applied_strategies")?;
        let dependency_lock_digest = take_opt_string(&mut fields, "dependency_lock_digest")?;
        let approval_digest = take_opt_string(&mut fields, "approval_digest")?;
        let profile_digest = take_opt_string(&mut fields, "profile_digest")?;
        let policy_digest = take_opt_string(&mut fields, "policy_digest")?;
        let composite_manifest_id = take_string(&mut fields, "composite_manifest_id")?;
        let signer_public_key = take_opt_string(&mut fields, "signer_public_key")?;
        let signature = take_opt_string(&mut fields, "signature")?;

        if !fields.is_empty() {
            return Err("unexpected unknown field(s) in build manifest JSON".to_string());
        }

        let identity = Self {
            schema_version,
            source_digest,
            source_files,
            sir_digest,
            target_triple,
            compiler_version,
            build_mode,
            applied_strategies,
            dependency_lock_digest,
            approval_digest,
            profile_digest,
            policy_digest,
            composite_manifest_id,
            signer_public_key,
            signature,
        };
        identity.verify_with_signature(None, false)?;
        Ok(identity)
    }
}

fn push_json_string(out: &mut String, value: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch <= '\u{001f}' => {
                let code = ch as u8;
                out.push_str("\\u00");
                out.push(char::from(HEX[usize::from(code >> 4)]));
                out.push(char::from(HEX[usize::from(code & 0x0f)]));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

fn push_field_prefix(out: &mut String, first: &mut bool, key: &str) {
    if !*first {
        out.push(',');
    }
    *first = false;
    push_json_string(out, key);
    out.push(':');
}

fn push_str_field(out: &mut String, first: &mut bool, key: &str, value: &str) {
    push_field_prefix(out, first, key);
    push_json_string(out, value);
}

fn push_opt_str_field(out: &mut String, first: &mut bool, key: &str, value: Option<&str>) {
    push_field_prefix(out, first, key);
    match value {
        Some(v) => push_json_string(out, v),
        None => out.push_str("null"),
    }
}

fn push_str_array_field(out: &mut String, first: &mut bool, key: &str, values: &[String]) {
    push_field_prefix(out, first, key);
    out.push('[');
    for (idx, value) in values.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        push_json_string(out, value);
    }
    out.push(']');
}

enum ManifestJsonValue {
    String(String),
    Null,
    StringArray(Vec<String>),
}

struct ManifestJsonParser<'a> {
    input: &'a str,
    cursor: usize,
}

impl<'a> ManifestJsonParser<'a> {
    fn skip_ws(&mut self) {
        while self
            .input
            .as_bytes()
            .get(self.cursor)
            .is_some_and(|b| matches!(b, b' ' | b'\n' | b'\r' | b'\t'))
        {
            self.cursor += 1;
        }
    }

    fn consume(&mut self, expected: u8) -> bool {
        if self.input.as_bytes().get(self.cursor) == Some(&expected) {
            self.cursor += 1;
            true
        } else {
            false
        }
    }

    fn parse_hex4(&mut self) -> Option<u16> {
        let slice = self.input.get(self.cursor..self.cursor + 4)?;
        if !slice.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let value = u16::from_str_radix(slice, 16).ok()?;
        self.cursor += 4;
        Some(value)
    }

    fn parse_string(&mut self) -> Option<String> {
        if !self.consume(b'"') {
            return None;
        }
        let mut out = String::new();
        while let Some(ch) = self.input[self.cursor..].chars().next() {
            self.cursor += ch.len_utf8();
            match ch {
                '"' => return Some(out),
                '\\' => {
                    let esc = self.input[self.cursor..].chars().next()?;
                    self.cursor += esc.len_utf8();
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{0008}'),
                        'f' => out.push('\u{000c}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => {
                            let code = self.parse_hex4()?;
                            if (0xD800..=0xDBFF).contains(&code) {
                                if !self.input[self.cursor..].starts_with("\\u") {
                                    return None;
                                }
                                self.cursor += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return None;
                                }
                                let scalar = 0x10000
                                    + (((u32::from(code) - 0xD800) << 10)
                                        | (u32::from(low) - 0xDC00));
                                out.push(char::from_u32(scalar)?);
                            } else {
                                out.push(char::from_u32(u32::from(code))?);
                            }
                        }
                        _ => return None,
                    }
                }
                ch if ch <= '\u{001f}' => return None,
                ch => out.push(ch),
            }
        }
        None
    }

    fn parse_value(&mut self) -> Option<ManifestJsonValue> {
        self.skip_ws();
        match *self.input.as_bytes().get(self.cursor)? {
            b'"' => self.parse_string().map(ManifestJsonValue::String),
            b'n' => {
                if self.input[self.cursor..].starts_with("null") {
                    self.cursor += 4;
                    Some(ManifestJsonValue::Null)
                } else {
                    None
                }
            }
            b'[' => {
                self.cursor += 1;
                let mut items = Vec::new();
                self.skip_ws();
                if !self.consume(b']') {
                    loop {
                        self.skip_ws();
                        items.push(self.parse_string()?);
                        self.skip_ws();
                        if self.consume(b']') {
                            break;
                        }
                        if !self.consume(b',') {
                            return None;
                        }
                    }
                }
                Some(ManifestJsonValue::StringArray(items))
            }
            _ => None,
        }
    }
}

fn parse_manifest_json_object(raw: &str) -> Option<HashMap<String, ManifestJsonValue>> {
    if raw.len() > MAX_MANIFEST_JSON_BYTES {
        return None;
    }
    let mut parser = ManifestJsonParser {
        input: raw,
        cursor: 0,
    };
    parser.skip_ws();
    if !parser.consume(b'{') {
        return None;
    }
    let mut fields = HashMap::new();
    parser.skip_ws();
    if !parser.consume(b'}') {
        loop {
            parser.skip_ws();
            let key = parser.parse_string()?;
            parser.skip_ws();
            if !parser.consume(b':') {
                return None;
            }
            let value = parser.parse_value()?;
            if fields.insert(key, value).is_some() {
                return None;
            }
            parser.skip_ws();
            if parser.consume(b'}') {
                break;
            }
            if !parser.consume(b',') {
                return None;
            }
        }
    }
    parser.skip_ws();
    (parser.cursor == raw.len()).then_some(fields)
}

fn take_string(
    fields: &mut HashMap<String, ManifestJsonValue>,
    key: &str,
) -> Result<String, String> {
    match fields.remove(key) {
        Some(ManifestJsonValue::String(value)) => Ok(value),
        _ => Err(format!("missing or invalid string field '{key}'")),
    }
}

fn take_opt_string(
    fields: &mut HashMap<String, ManifestJsonValue>,
    key: &str,
) -> Result<Option<String>, String> {
    match fields.remove(key) {
        Some(ManifestJsonValue::String(value)) => Ok(Some(value)),
        Some(ManifestJsonValue::Null) => Ok(None),
        _ => Err(format!("missing or invalid optional string field '{key}'")),
    }
}

fn take_string_array(
    fields: &mut HashMap<String, ManifestJsonValue>,
    key: &str,
) -> Result<Vec<String>, String> {
    match fields.remove(key) {
        Some(ManifestJsonValue::StringArray(values)) => Ok(values),
        _ => Err(format!("missing or invalid string array field '{key}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syntra_diagnostics::Span;
    use syntra_sir::ir::{BlockId, SirParam, ValueId};

    fn sample_module() -> SirModule {
        let span = Span::new(0, 10);
        let mut class_sizes = HashMap::new();
        class_sizes.insert("Point".to_string(), 16);
        SirModule {
            name: "test_mod".to_string(),
            functions: vec![SirFunction {
                name: "main".to_string(),
                params: vec![SirParam {
                    id: ValueId(0),
                    name: "x".to_string(),
                    ty: Type::Int,
                }],
                return_type: Type::Int,
                entry_block: BlockId(0),
                blocks: vec![BasicBlock {
                    id: BlockId(0),
                    params: vec![],
                    instructions: vec![
                        Instruction {
                            result: ValueId(1),
                            ty: Type::Int,
                            op: Op::ConstInt(42),
                            span,
                        },
                        Instruction {
                            result: ValueId(2),
                            ty: Type::Int,
                            op: Op::Binary {
                                op: BinaryOp::Add,
                                left: ValueId(0),
                                right: ValueId(1),
                            },
                            span,
                        },
                    ],
                    terminator: Terminator::Return(Some(ValueId(2)), span),
                }],
            }],
            class_sizes,
            extern_funcs: Vec::new(),
            ..Default::default()
        }
    }

    #[test]
    fn test_build_identity_determinism_and_sha256_format() {
        let module = sample_module();
        let src = "func main(int x): int { return x + 42; }";
        let target = "x86_64-apple-darwin";
        let strats = vec!["EscapePromotion".to_string(), "ConstantFolding".to_string()];

        let id1 = BuildIdentity::compute(src, &module, target, &strats);
        let id2 = BuildIdentity::compute(src, &module, target, &strats);

        assert_eq!(id1, id2);
        assert_eq!(id1.source_digest.len(), 64);
        assert_eq!(id1.sir_digest.len(), 64);
        assert_eq!(id1.composite_manifest_id.len(), 64);
        assert!(id1.verify().is_ok());
    }

    #[test]
    fn test_sir_digest_changes_on_every_semantic_mutation() {
        let base = sample_module();
        let base_digest = compute_sir_digest(&base);

        // Mutate constant value (same function count and block count!)
        let mut const_mut = base.clone();
        const_mut.functions[0].blocks[0].instructions[0].op = Op::ConstInt(43);
        assert_ne!(base_digest, compute_sir_digest(&const_mut));

        // Mutate binary op
        let mut op_mut = base.clone();
        op_mut.functions[0].blocks[0].instructions[1].op = Op::Binary {
            op: BinaryOp::Sub,
            left: ValueId(0),
            right: ValueId(1),
        };
        assert_ne!(base_digest, compute_sir_digest(&op_mut));

        // Mutate operand
        let mut operand_mut = base.clone();
        operand_mut.functions[0].blocks[0].instructions[1].op = Op::Binary {
            op: BinaryOp::Add,
            left: ValueId(1),
            right: ValueId(1),
        };
        assert_ne!(base_digest, compute_sir_digest(&operand_mut));

        // Mutate parameter type
        let mut type_mut = base.clone();
        type_mut.functions[0].params[0].ty = Type::Float;
        assert_ne!(base_digest, compute_sir_digest(&type_mut));

        // Mutate class_sizes
        let mut class_mut = base.clone();
        class_mut.class_sizes.insert("Point".to_string(), 24);
        assert_ne!(base_digest, compute_sir_digest(&class_mut));

        // Mutate terminator
        let mut term_mut = base.clone();
        term_mut.functions[0].blocks[0].terminator =
            Terminator::Return(Some(ValueId(1)), Span::new(0, 10));
        assert_ne!(base_digest, compute_sir_digest(&term_mut));

        // Mutate block params
        let mut bparam_mut = base.clone();
        bparam_mut.functions[0].blocks[0]
            .params
            .push((ValueId(9), Type::Bool));
        assert_ne!(base_digest, compute_sir_digest(&bparam_mut));
    }

    #[test]
    fn test_build_identity_binds_all_inputs_and_rejects_tampering() {
        let module = sample_module();
        let sources_a = vec![
            (
                "src/main.syn".to_string(),
                "import util; fn main(): int { return f(); }".to_string(),
            ),
            (
                "src/util.syn".to_string(),
                "fn f(): int { return 1; }".to_string(),
            ),
        ];
        // Reordered sources must produce the exact same digest (order-independent canonicalization).
        let sources_reordered = vec![sources_a[1].clone(), sources_a[0].clone()];
        // Mutating an imported file must change both source_digest and composite_manifest_id.
        let sources_import_changed = vec![
            sources_a[0].clone(),
            (
                "src/util.syn".to_string(),
                "fn f(): int { return 2; }".to_string(),
            ),
        ];

        let strats_a = vec![
            "ConstantFolding".to_string(),
            "DeadCodeElimination".to_string(),
        ];
        let strats_b = vec![
            "DeadCodeElimination".to_string(),
            "ConstantFolding".to_string(),
        ];

        let make = |sources: &[(String, String)],
                    target: &str,
                    compiler_version: &str,
                    build_mode: &str,
                    strategies: &[String],
                    lock: Option<&str>,
                    approval: Option<&str>,
                    profile: Option<&str>,
                    policy: Option<&str>| {
            BuildIdentity::compute_from_inputs(&BuildIdentityInputs {
                sources,
                module: &module,
                target_triple: target,
                compiler_version,
                build_mode,
                applied_strategies: strategies,
                dependency_lock_digest: lock,
                approval_digest: approval,
                profile_digest: profile,
                policy_digest: policy,
            })
        };

        let lock_hash_1 = sha256_hex(b"lock_hash_1");
        let lock_hash_2 = sha256_hex(b"lock_hash_2");
        let approval_hash_1 = sha256_hex(b"approval_hash_1");
        let approval_hash_2 = sha256_hex(b"approval_hash_2");
        let profile_hash_1 = sha256_hex(b"profile_hash_1");
        let profile_hash_2 = sha256_hex(b"profile_hash_2");
        let policy_hash_1 = sha256_hex(b"policy_hash_1");
        let policy_hash_2 = sha256_hex(b"policy_hash_2");

        let base = make(
            &sources_a,
            "x86_64-unknown-linux-gnu",
            "0.1.0",
            "standard",
            &strats_a,
            Some(&lock_hash_1),
            Some(&approval_hash_1),
            Some(&profile_hash_1),
            Some(&policy_hash_1),
        );
        let reordered = make(
            &sources_reordered,
            "x86_64-unknown-linux-gnu",
            "0.1.0",
            "standard",
            &strats_a,
            Some(&lock_hash_1),
            Some(&approval_hash_1),
            Some(&profile_hash_1),
            Some(&policy_hash_1),
        );
        assert_eq!(base, reordered);

        // Every individual bound input must affect composite_manifest_id.
        assert_ne!(
            base.composite_manifest_id,
            make(
                &sources_import_changed,
                "x86_64-unknown-linux-gnu",
                "0.1.0",
                "standard",
                &strats_a,
                Some(&lock_hash_1),
                Some(&approval_hash_1),
                Some(&profile_hash_1),
                Some(&policy_hash_1),
            )
            .composite_manifest_id
        );
        assert_ne!(
            base.composite_manifest_id,
            make(
                &sources_a,
                "aarch64-apple-darwin",
                "0.1.0",
                "standard",
                &strats_a,
                Some(&lock_hash_1),
                Some(&approval_hash_1),
                Some(&profile_hash_1),
                Some(&policy_hash_1),
            )
            .composite_manifest_id
        );
        assert_ne!(
            base.composite_manifest_id,
            make(
                &sources_a,
                "x86_64-unknown-linux-gnu",
                "0.2.0",
                "standard",
                &strats_a,
                Some(&lock_hash_1),
                Some(&approval_hash_1),
                Some(&profile_hash_1),
                Some(&policy_hash_1),
            )
            .composite_manifest_id
        );
        assert_ne!(
            base.composite_manifest_id,
            make(
                &sources_a,
                "x86_64-unknown-linux-gnu",
                "0.1.0",
                "pgo",
                &strats_a,
                Some(&lock_hash_1),
                Some(&approval_hash_1),
                Some(&profile_hash_1),
                Some(&policy_hash_1),
            )
            .composite_manifest_id
        );
        assert_ne!(
            base.composite_manifest_id,
            make(
                &sources_a,
                "x86_64-unknown-linux-gnu",
                "0.1.0",
                "standard",
                &strats_b,
                Some(&lock_hash_1),
                Some(&approval_hash_1),
                Some(&profile_hash_1),
                Some(&policy_hash_1),
            )
            .composite_manifest_id
        );
        assert_ne!(
            base.composite_manifest_id,
            make(
                &sources_a,
                "x86_64-unknown-linux-gnu",
                "0.1.0",
                "standard",
                &strats_a,
                Some(&lock_hash_2),
                Some(&approval_hash_1),
                Some(&profile_hash_1),
                Some(&policy_hash_1),
            )
            .composite_manifest_id
        );
        assert_ne!(
            base.composite_manifest_id,
            make(
                &sources_a,
                "x86_64-unknown-linux-gnu",
                "0.1.0",
                "standard",
                &strats_a,
                Some(&lock_hash_1),
                Some(&approval_hash_2),
                Some(&profile_hash_1),
                Some(&policy_hash_1),
            )
            .composite_manifest_id
        );
        assert_ne!(
            base.composite_manifest_id,
            make(
                &sources_a,
                "x86_64-unknown-linux-gnu",
                "0.1.0",
                "standard",
                &strats_a,
                Some(&lock_hash_1),
                Some(&approval_hash_1),
                Some(&profile_hash_2),
                Some(&policy_hash_1),
            )
            .composite_manifest_id
        );
        assert_ne!(
            base.composite_manifest_id,
            make(
                &sources_a,
                "x86_64-unknown-linux-gnu",
                "0.1.0",
                "standard",
                &strats_a,
                Some(&lock_hash_1),
                Some(&approval_hash_1),
                Some(&profile_hash_1),
                Some(&policy_hash_2),
            )
            .composite_manifest_id
        );

        // JSON round-trip and tamper rejection
        let json = base.to_manifest_json();
        let parsed = BuildIdentity::from_manifest_json(&json).expect("valid manifest must verify");
        assert_eq!(parsed, base);

        let tampered_target = json.replace("x86_64-unknown-linux-gnu", "aarch64-apple-darwin");
        assert!(
            BuildIdentity::from_manifest_json(&tampered_target).is_err(),
            "tampered target_triple must fail integrity verification"
        );

        let tampered_version = json.replace(
            "\"compiler_version\":\"0.1.0\"",
            "\"compiler_version\":\"9.9.9\"",
        );
        assert!(
            BuildIdentity::from_manifest_json(&tampered_version).is_err(),
            "tampered compiler_version must fail integrity verification"
        );

        let text = base.to_manifest_text();
        assert!(text.contains("--- Syntra Build Manifest ---"));
        assert!(text.contains(&base.composite_manifest_id));
        assert!(text.contains(&lock_hash_1));
        assert!(text.contains(&approval_hash_1));
        assert!(text.contains(&profile_hash_1));
        assert!(text.contains(&policy_hash_1));

        // PROV-001: Ed25519 asymmetric manifest signing, verification, and tamper rejection
        let mut signed = base.clone();
        let kp = Ed25519KeyPair::from_seed_hex(
            "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
        )
        .expect("valid seed");
        signed.sign_with_keypair(&kp).expect("manifest signing");
        let signed_json = signed.to_manifest_json();
        let verified =
            BuildIdentity::from_manifest_json(&signed_json).expect("signed manifest verifies");
        verified
            .verify_with_signature(Some(&kp.public_key_hex()), true)
            .expect("expected signer verified");

        // Wrong expected signer or tampered signature or forged composite_manifest_id must fail
        let other_kp = Ed25519KeyPair::from_seed([0x22; 32]);
        assert!(verified
            .verify_with_signature(Some(&other_kp.public_key_hex()), true)
            .is_err());
        assert!(base.verify_with_signature(None, true).is_err());

        let sig_hex = signed.signature.as_ref().unwrap();
        let mut bad_chars = sig_hex.as_bytes().to_vec();
        bad_chars[0] = if bad_chars[0] == b'0' { b'1' } else { b'0' };
        let bad_sig = String::from_utf8(bad_chars).unwrap();
        let tampered_sig_json = signed_json.replace(sig_hex, &bad_sig);
        assert!(BuildIdentity::from_manifest_json(&tampered_sig_json).is_err());

        // Signed +/- hex escape in JSON `\u+041` must be rejected by strict parser
        let bad_escape_json = json.replace(&format!("\"{lock_hash_1}\""), "\"\\u+041\"");
        assert_ne!(bad_escape_json, json);
        assert!(BuildIdentity::from_manifest_json(&bad_escape_json).is_err());

        // Non-SHA256 optional digest and duplicate source_files must fail verify()
        let bad_opt = make(
            &sources_a,
            "x86_64-unknown-linux-gnu",
            "0.1.0",
            "standard",
            &strats_a,
            Some("not-a-sha256"),
            None,
            None,
            None,
        );
        assert!(bad_opt.verify().is_err());
        let dup_sources = vec![sources_a[0].clone(), sources_a[0].clone()];
        let dup_id = make(
            &dup_sources,
            "x86_64-unknown-linux-gnu",
            "0.1.0",
            "standard",
            &strats_a,
            None,
            None,
            None,
            None,
        );
        assert!(dup_id.verify().is_err());
    }
}
