//! # Syntra Unified Developer CLI
//!
//! Provides the primary command-line tool (`syn` / `syntra`) for running, building, testing,
//! formatting, linting, packaging, and profiling Syntra code, as well as launching the Language Server (LSP).

use clap::{Parser as ClapParser, Subcommand};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::exit;

pub mod debug;
pub mod doc;
pub mod fmt;
pub mod learn;
pub mod lsp;
pub mod mail;
pub mod package;
pub mod safe_archive;

use learn::{handle_learn_command, LearnCommand};
use mail::{handle_mail_command, MailCommand};

#[derive(ClapParser)]
#[command(name = "syn", version)]
#[command(about = "The Syntra Programming Language & Whole-Program Adaptive Platform", long_about = None)]
struct Cli {
    #[command(subcommand)]
    command: Option<Commands>,

    /// Direct file execution shortcut: 'syn file.syn' or 'syntra file.syn'
    file: Option<PathBuf>,

    /// Arguments passed to the Syntra program
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    args: Vec<String>,
}

#[derive(Subcommand)]
enum Commands {
    /// Fast-execute a Syntra source file
    Run {
        /// Path to the .syn source file
        file: PathBuf,
        /// Enable Self-Adapting Runtime (SAR) dynamic governor
        #[arg(long)]
        sar: bool,
        /// Compile and execute via cached native Cranelift binary for near-instant native speed
        #[arg(long, alias = "native")]
        fast: bool,
        /// Permit execution of declared `extern "C"` foreign function interface (FFI) calls
        #[arg(long)]
        allow_ffi: bool,
        /// Arguments passed to the Syntra program
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Compile a Syntra source file into a native standalone binary
    Build {
        /// Path to the .syn source file
        file: PathBuf,
        /// Name of the output executable binary
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Target triple for cross-compilation (e.g. x86_64-apple-darwin, aarch64-unknown-linux-gnu)
        #[arg(long)]
        target: Option<String>,
        /// Enable Profile-Guided Optimization (PGO) using profile.synlock
        #[arg(long)]
        pgo: bool,
        /// Path to custom profile snapshot or lockfile for PGO
        #[arg(long)]
        profile: Option<PathBuf>,
        /// Emit a companion .syndbg.json native source-span debug map
        #[arg(long)]
        debug_map: bool,
        /// Emit native DWARF v4 debug sections (-g / --debug-info) into compiled binaries
        #[arg(short = 'g', long)]
        debug_info: bool,
        /// Compile via UB-free LLVM IR with clang -O3 optimizations for maximum runtime speed
        #[arg(long)]
        release: bool,
        /// Target CPU feature mode for --release builds: 'portable' (default) or 'native' (host SIMD/AVX2/NEON)
        #[arg(long, default_value = "portable", value_parser = ["portable", "native"])]
        cpu: String,
        /// Permit compilation of declared `extern "C"` foreign function interface (FFI) calls
        #[arg(long)]
        allow_ffi: bool,
        /// Link an additional native C library (repeatable, e.g. --link-lib m)
        #[arg(long = "link-lib")]
        link_libs: Vec<String>,
    },
    /// Check a Syntra source file for syntax and type errors
    Check {
        /// Path to the .syn source file
        file: PathBuf,
        /// Print the parsed Abstract Syntax Tree
        #[arg(long)]
        dump_ast: bool,
        /// Lower to SIR and print the intermediate representation
        #[arg(long)]
        dump_sir: bool,
    },
    /// Lower to SIR (Syntra Intermediate Representation) and verify
    Sir {
        /// Path to the .syn source file
        file: PathBuf,
    },
    /// Optimize a Syntra source file (Constant Folding, DCE) and dump SIR
    Opt {
        /// Path to the .syn source file
        file: PathBuf,
    },
    /// Consult the Syntra Intelligence Engine (AIE) for strategy recommendations
    Plan {
        /// Path to the .syn source file
        file: PathBuf,
    },
    /// Inspect or verify cryptographic BuildIdentity manifests for reproducible builds
    Manifest {
        /// Path to the .syn source file (required unless --verify-manifest is supplied)
        file: Option<PathBuf>,
        /// Target triple (defaults to host target triple)
        #[arg(long)]
        target: Option<String>,
        /// Enable Profile-Guided Optimization (PGO) using profile.synlock
        #[arg(long)]
        pgo: bool,
        /// Path to custom profile snapshot or lockfile for PGO
        #[arg(long)]
        profile: Option<PathBuf>,
        /// Emit canonical machine-verifiable JSON manifest
        #[arg(long)]
        json: bool,
        /// Sign the generated manifest using an Ed25519 64-hex seed stored in KEY_FILE
        #[arg(long)]
        sign_key: Option<PathBuf>,
        /// Verify an existing JSON manifest file instead of generating a new one
        #[arg(long)]
        verify_manifest: Option<PathBuf>,
        /// Expected Ed25519 public key (64-hex) when verifying a signed manifest
        #[arg(long)]
        expected_signer: Option<String>,
        /// Reject unsigned manifests during --verify-manifest verification
        #[arg(long)]
        require_signature: bool,
    },
    /// Generate API documentation from AST doc-comments (///)
    Doc {
        /// Path to the .syn source file or directory
        file: PathBuf,
        /// Export format (markdown or html)
        #[arg(short, long, default_value = "markdown")]
        format: String,
        /// Output file or directory path (defaults to stdout or docs_site/)
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Initialize a new Syntra package in the current directory
    Init {
        /// Package name (defaults to current directory name)
        name: Option<String>,
    },
    /// Create a new Syntra project in a new directory
    New {
        /// Path/name of the new project directory
        path: PathBuf,
    },
    /// Add a dependency to Package.syn / syntra.toml
    Add {
        /// Dependency package name (optional if --git is specified)
        package: Option<String>,
        /// Path to local dependency directory
        #[arg(long)]
        path: Option<String>,
        /// Version requirement
        #[arg(long)]
        version: Option<String>,
        /// Remote Git repository URL (e.g. https://github.com/org/repo.git)
        #[arg(long)]
        git: Option<String>,
        /// Git branch to checkout
        #[arg(long)]
        branch: Option<String>,
        /// Git tag to checkout
        #[arg(long)]
        tag: Option<String>,
        /// Git commit revision to checkout
        #[arg(long)]
        rev: Option<String>,
    },
    /// Remove a dependency from syntra.toml
    Remove {
        /// Dependency package name to remove
        package: String,
    },
    /// Install dependencies specified in syntra.toml and generate syntra.lock
    Install {
        /// Static package registry root directory (or SYNTRA_REGISTRY_DIR env var)
        #[arg(long)]
        registry: Option<PathBuf>,
        /// Expected Ed25519 public key (64-hex) for signed registry packages (or SYNTRA_REGISTRY_SIGNER)
        #[arg(long)]
        expected_signer: Option<String>,
        /// Explicitly allow installing packages signed by an unpinned signer key (insecure; local dev only)
        #[arg(long)]
        allow_untrusted_signer: bool,
    },
    /// Publish a cryptographically signed .synpkg release to a static registry directory
    Publish {
        /// Destination static registry directory
        #[arg(long)]
        registry: PathBuf,
        /// Path to Ed25519 64-hex seed signing key file
        #[arg(long)]
        sign_key: PathBuf,
        /// Bundle vendored dependencies inside the published archive
        #[arg(long)]
        vendor: bool,
    },
    /// Freeze dependencies and verify cryptographic checksums in Package.lock
    Lock {
        /// Check if the existing lockfile is up to date without updating it
        #[arg(long)]
        check: bool,
    },
    /// Package the project into a distributable archive (.synpkg)
    Pack {
        /// Destination archive path
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Bundle all resolved dependencies for offline compilation
        #[arg(long)]
        vendor: bool,
    },
    /// Format Syntra source files with canonical styling
    Fmt {
        /// Path to specific .syn file or directory to format (defaults to current project)
        file: Option<PathBuf>,
        /// Read one source buffer from stdin and write formatted source to stdout
        #[arg(long, conflicts_with = "file")]
        stdin: bool,
        /// Check if files are formatted without writing changes
        #[arg(long)]
        check: bool,
    },
    /// Launch the Syntra Language Server (LSP) for real-time editor integration
    Lsp,
    /// Discover and run Syntra test files (*_test.syn / test_*.syn)
    Test {
        /// Path to a specific .syn test file or directory (defaults to tests/ or current directory)
        path: Option<PathBuf>,
        /// Only run test files or test functions matching this filter
        #[arg(long)]
        filter: Option<String>,
        /// Compile and execute tests as native binaries via Cranelift
        #[arg(long)]
        native: bool,
        /// Permit execution of declared `extern "C"` foreign function interface (FFI) calls
        #[arg(long)]
        allow_ffi: bool,
    },
    /// Perform whole-program escape analysis and call-graph verification
    Analyze {
        /// Path to the .syn source file
        file: PathBuf,
    },
    /// Run autonomous compilation experimentation, sandbox differential verification, and Pareto ranking
    Experiment {
        /// Path to the .syn source file
        file: PathBuf,
        /// Number of benchmark sample iterations per verified candidate
        #[arg(short, long, default_value = "5")]
        iterations: usize,
        /// Permit execution of declared `extern "C"` foreign function interface (FFI) calls
        #[arg(long)]
        allow_ffi: bool,
    },
    /// Commit an approved optimization candidate strategy for production builds
    Approve {
        /// Candidate identifier from a verified experiment run (e.g. cand_1_...)
        candidate_id: String,
        /// Target package or project directory (defaults to current dir)
        #[arg(short, long)]
        dir: Option<PathBuf>,
        /// Optional source file path to bind or disambiguate approval evidence
        #[arg(short, long)]
        source: Option<PathBuf>,
    },
    /// Profile runtime execution telemetry, function call heatmaps, and memory allocation rates
    Profile {
        /// Path to the .syn source file
        file: PathBuf,
        /// Export profile snapshot JSON path (optional)
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Write canonical, deterministic profile lockfile (profile.synlock)
        #[arg(long)]
        lock: bool,
        /// Permit execution of declared `extern "C"` foreign function interface (FFI) calls
        #[arg(long)]
        allow_ffi: bool,
        /// Arguments passed to the Syntra program
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Run autonomous profile-guided optimization tuning loop (Profile -> Sandbox -> Learn -> Build)
    Tune {
        /// Path to the .syn source file
        file: PathBuf,
        /// Number of benchmark experiment iterations
        #[arg(short, long, default_value = "5")]
        iterations: usize,
        /// Name of the output executable binary
        #[arg(short, long)]
        output: Option<PathBuf>,
        /// Permit execution of declared `extern "C"` foreign function interface (FFI) calls
        #[arg(long)]
        allow_ffi: bool,
        /// Arguments passed to program during profiling run
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Debug a Syntra program with interactive terminal debugger or DAP server
    Debug {
        /// Path to the .syn source file (optional if --dap is specified)
        file: Option<PathBuf>,
        /// Run in Debug Adapter Protocol (DAP) server mode over stdio
        #[arg(long)]
        dap: bool,
        /// Permit execution of declared `extern "C"` foreign function interface (FFI) calls
        #[arg(long)]
        allow_ffi: bool,
        /// Arguments passed to the Syntra program
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Manage Syntra Learning System (SLS) models, training pipelines, and governance
    Learn {
        #[command(subcommand)]
        command: LearnCommand,
    },
    /// Inspect RFC 5322 MIME messages and verify SMTP relays
    Mail {
        #[command(subcommand)]
        command: MailCommand,
    },
}

struct LoadedProgram {
    program: syntra_syntax::ast::Program,
    source: String,
    sources: Vec<(String, String)>,
    manifest: Option<syntra_frontend::PackageManifest>,
    dependency_lock_digest: Option<String>,
    policy_digest: Option<String>,
}

fn normalize_logical_source_path(path: &Path, base_dir: Option<&Path>) -> String {
    if let Some(base) = base_dir {
        if let Ok(rel) = path.strip_prefix(base) {
            let normalized = rel
                .components()
                .filter_map(|comp| match comp {
                    std::path::Component::Normal(seg) => Some(seg.to_string_lossy().into_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("/");
            if !normalized.is_empty() {
                return normalized;
            }
        }
    }
    path.to_string_lossy().replace('\\', "/")
}

enum LoadFailure {
    Security(Vec<String>),
    Diagnostics {
        diagnostics: Vec<syntra_diagnostics::Diagnostic>,
        fallback_source: String,
    },
}

fn try_load_program_full(file: &Path) -> Result<LoadedProgram, LoadFailure> {
    // Parse once, verify this representation's lock, then pass it to module
    // resolution so both gates use the same manifest snapshot.
    let loaded_manifest =
        package::load_verified_package_manifest(file).map_err(LoadFailure::Security)?;

    let (policy_digest, dependency_lock_digest, manifest_dir_opt) = match loaded_manifest.as_ref() {
        Some((manifest_path, _)) => {
            let policy = fs::read(manifest_path)
                .ok()
                .map(|bytes| syntra_provenance::sha256_hex(&bytes));
            let manifest_dir = manifest_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf();
            let lock = package::find_lockfile(&manifest_dir)
                .and_then(|lock_path| fs::read(&lock_path).ok())
                .map(|bytes| syntra_provenance::sha256_hex(&bytes));
            (policy, lock, Some(manifest_dir))
        }
        None => (None, None, None),
    };

    let mut loader = match loaded_manifest.as_ref() {
        Some((manifest_path, manifest)) => syntra_frontend::ModuleLoader::new()
            .with_package_manifest(manifest_path.clone(), manifest.clone()),
        None => syntra_frontend::ModuleLoader::new(),
    };
    match loader.load_program(file) {
        Ok(program) => {
            let canonical = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
            let source = loader.sources.get(&canonical).cloned().unwrap_or_default();
            let base_dir = manifest_dir_opt
                .as_deref()
                .and_then(|dir| dir.canonicalize().ok())
                .or_else(|| canonical.parent().map(Path::to_path_buf));
            let mut sources: Vec<(String, String)> = loader
                .sources
                .into_iter()
                .map(|(path, content)| {
                    (
                        normalize_logical_source_path(&path, base_dir.as_deref()),
                        content,
                    )
                })
                .collect();
            sources.sort();
            let manifest = loaded_manifest.map(|(_, manifest)| manifest);
            Ok(LoadedProgram {
                program,
                source,
                sources,
                manifest,
                dependency_lock_digest,
                policy_digest,
            })
        }
        Err(diagnostics) => Err(LoadFailure::Diagnostics {
            diagnostics,
            fallback_source: fs::read_to_string(file).unwrap_or_default(),
        }),
    }
}

fn load_program_full_or_exit(file: &Path) -> LoadedProgram {
    let filename = file.display().to_string();
    match try_load_program_full(file) {
        Ok(loaded) => loaded,
        Err(LoadFailure::Security(errors)) => {
            eprintln!("❌ Security Error: Package manifest or dependency verification failed:\n");
            for error in errors {
                eprintln!("   • {error}");
            }
            eprintln!(
                "\nRefusing to compile or execute until the package manifest and lock verify."
            );
            exit(1);
        }
        Err(LoadFailure::Diagnostics {
            diagnostics,
            fallback_source,
        }) => {
            eprintln!("❌ Error loading '{filename}':\n");
            for diag in diagnostics {
                diag.emit(&filename, &fallback_source);
            }
            exit(1);
        }
    }
}

fn load_program_or_exit(
    file: &Path,
) -> (
    syntra_syntax::ast::Program,
    String,
    Option<syntra_frontend::PackageManifest>,
) {
    let loaded = load_program_full_or_exit(file);
    (loaded.program, loaded.source, loaded.manifest)
}

fn enforce_frontend_and_strict_domains(
    filename: &str,
    program: &syntra_syntax::ast::Program,
    source: &str,
    manifest: Option<&syntra_frontend::PackageManifest>,
) -> bool {
    let strict_domains =
        manifest.is_some_and(syntra_frontend::PackageManifest::strict_memory_domains);
    if let Err(diagnostics) = syntra_frontend::check_with_domains(program, strict_domains) {
        eprintln!("❌ Type / Memory-Domain Error:\n");
        for diag in diagnostics {
            diag.emit(filename, source);
        }
        exit(1);
    }
    strict_domains
}

fn lower_verify_and_check_strict_domains(
    program: &syntra_syntax::ast::Program,
    strict_domains: bool,
) -> syntra_sir::ir::SirModule {
    let sir_module = match syntra_sir::lower_and_verify(program) {
        Ok(m) => m,
        Err(diagnostics) => {
            eprintln!("❌ SIR Verification Error:\n");
            for diag in diagnostics {
                eprintln!("[{}] {}", diag.code, diag.message);
            }
            exit(1);
        }
    };
    if strict_domains {
        if let Err(errs) = syntra_analysis::EscapeAnalyzer::verify_strict_domains(&sir_module) {
            eprintln!("❌ Strict SIR Memory-Domain Error:\n");
            for err in errs {
                eprintln!("  {err}");
            }
            exit(1);
        }
    }
    sir_module
}

fn fast_run_cache_key(program_debug: &str, source: &str, link_libs: &[String]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"syntra_fast_run_v2\0");
    hasher.update(env!("CARGO_PKG_VERSION").as_bytes());
    hasher.update(b"\0");
    hasher.update((source.len() as u64).to_le_bytes());
    hasher.update(source.as_bytes());
    hasher.update(b"\0");
    hasher.update((program_debug.len() as u64).to_le_bytes());
    hasher.update(program_debug.as_bytes());
    hasher.update(b"\0");
    for lib in link_libs {
        hasher.update((lib.len() as u64).to_le_bytes());
        hasher.update(lib.as_bytes());
        hasher.update(b"\0");
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

#[cfg(unix)]
fn current_euid() -> u32 {
    extern "C" {
        fn geteuid() -> u32;
    }
    // SAFETY: `geteuid()` is a standard POSIX syscall with no pointer arguments or preconditions.
    unsafe { geteuid() }
}

fn ensure_private_cache_dir(dir: &Path) -> Result<PathBuf, String> {
    if let Some(parent) = dir.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                format!("Failed to create cache parent '{}': {e}", parent.display())
            })?;
        }
    }
    match fs::create_dir(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => {
            return Err(format!(
                "Failed to create cache dir '{}': {e}",
                dir.display()
            ))
        }
    }
    let meta = fs::symlink_metadata(dir)
        .map_err(|e| format!("Failed to stat cache dir '{}': {e}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "Cache path '{}' is a symlink or non-directory; refusing to execute cached binaries",
            dir.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let uid = current_euid();
        if meta.uid() != uid {
            return Err(format!(
                "Cache directory '{}' is owned by UID {} instead of current UID {}",
                dir.display(),
                meta.uid(),
                uid
            ));
        }
        if (meta.mode() & 0o077) != 0 {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|e| {
                format!(
                    "Failed to lock down cache directory '{}' to 0700: {e}",
                    dir.display()
                )
            })?;
        }
    }
    let probe = dir.join(format!(".probe_{}", std::process::id()));
    fs::write(&probe, b"")
        .map_err(|e| format!("Cache dir '{}' not writable: {e}", dir.display()))?;
    let _ = fs::remove_file(&probe);
    Ok(dir.to_path_buf())
}

fn resolve_fast_run_cache_dir() -> Result<PathBuf, String> {
    if let Some(dir) = std::env::var("SYNTRA_CACHE_DIR")
        .ok()
        .filter(|d| !d.trim().is_empty())
    {
        let p = PathBuf::from(dir).join("run");
        if let Ok(verified) = ensure_private_cache_dir(&p) {
            return Ok(verified);
        }
    }
    if let Some(xdg) = std::env::var("XDG_CACHE_HOME")
        .ok()
        .filter(|d| !d.trim().is_empty())
    {
        let p = PathBuf::from(xdg).join("syntra/run");
        if let Ok(verified) = ensure_private_cache_dir(&p) {
            return Ok(verified);
        }
    }
    #[cfg(windows)]
    if let Some(local_app_data) = std::env::var("LOCALAPPDATA")
        .ok()
        .filter(|h| !h.trim().is_empty())
    {
        let p = PathBuf::from(local_app_data)
            .join("syntra")
            .join("run_cache");
        if let Ok(verified) = ensure_private_cache_dir(&p) {
            return Ok(verified);
        }
    }
    if let Some(home) = std::env::var("HOME")
        .ok()
        .or_else(|| std::env::var("USERPROFILE").ok())
        .filter(|h| !h.trim().is_empty())
    {
        let p = PathBuf::from(home).join(".cache/syntra/run");
        if let Ok(verified) = ensure_private_cache_dir(&p) {
            return Ok(verified);
        }
    }
    #[cfg(unix)]
    let fallback_name = format!("syntra_run_cache_{}", current_euid());
    #[cfg(not(unix))]
    let fallback_name = format!("syntra_run_cache_{}", std::process::id());
    let fallback = std::env::temp_dir().join(fallback_name);
    ensure_private_cache_dir(&fallback)
}

pub(crate) fn check_ffi_capability(
    program: &syntra_syntax::ast::Program,
    manifest: Option<&syntra_frontend::PackageManifest>,
    cli_allow_ffi: bool,
) -> Result<(), String> {
    let externs = syntra_frontend::collect_extern_funcs(program);
    if externs.is_empty() {
        return Ok(());
    }
    let manifest_allows = manifest.is_some_and(syntra_frontend::PackageManifest::allow_ffi);
    if cli_allow_ffi || manifest_allows {
        return Ok(());
    }
    let mut msg = String::from(
        "[FFI-003] Security Gate: Program declares extern \"C\" FFI symbol(s) without explicit FFI permission:\n",
    );
    for ext in &externs {
        let lib_desc = ext.library.as_deref().unwrap_or("<linked/process>");
        msg.push_str(&format!(
            "   • {} -> {} ({})\n",
            ext.name, ext.symbol, lib_desc
        ));
    }
    msg.push_str(
        "Pass '--allow-ffi' on the command line or set '[security] allow_ffi = true' in syntra.toml to permit native C FFI.",
    );
    Err(msg)
}

fn enforce_ffi_capability(
    program: &syntra_syntax::ast::Program,
    manifest: Option<&syntra_frontend::PackageManifest>,
    cli_allow_ffi: bool,
) {
    if let Err(msg) = check_ffi_capability(program, manifest, cli_allow_ffi) {
        eprintln!("❌ {msg}");
        exit(1);
    }
}

fn validate_and_merge_link_libs(
    cli_libs: &[String],
    manifest: Option<&syntra_frontend::PackageManifest>,
) -> Vec<String> {
    let mut merged = Vec::new();
    let mut push_checked = |lib: &str| {
        let first_ok = lib
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric);
        if lib.is_empty()
            || lib.len() > 128
            || !first_ok
            || lib.contains("..")
            || !lib
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            eprintln!(
                "❌ [FFI-004] Invalid --link-lib name '{lib}': must start with [A-Za-z0-9], contain only [A-Za-z0-9_.-], and not contain '..'."
            );
            exit(1);
        }
        if !merged.iter().any(|existing: &String| existing == lib) {
            merged.push(lib.to_string());
        }
    };
    if let Some(m) = manifest {
        for lib in &m.build.link_libs {
            push_checked(lib);
        }
    }
    for lib in cli_libs {
        push_checked(lib);
    }
    merged
}

fn execute_file_fast(file: &Path, args: Vec<String>, allow_ffi: bool) {
    let filename = file.display().to_string();
    let (program, source, manifest) = load_program_or_exit(file);
    let strict_domains =
        enforce_frontend_and_strict_domains(&filename, &program, &source, manifest.as_ref());
    enforce_ffi_capability(&program, manifest.as_ref(), allow_ffi);
    let resolved_link_libs = validate_and_merge_link_libs(&[], manifest.as_ref());

    let cache_dir = match resolve_fast_run_cache_dir() {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("❌ Secure Run Cache Error: {err}");
            exit(1);
        }
    };
    let key = fast_run_cache_key(&format!("{program:?}"), &source, &resolved_link_libs);
    let cached_bin = cache_dir.join(format!("syn_run_{key}{}", std::env::consts::EXE_SUFFIX));
    let mut exec_path = cached_bin.clone();
    let mut cleanup_exec_path = false;

    let cached_valid = fs::symlink_metadata(&cached_bin)
        .is_ok_and(|m| !m.file_type().is_symlink() && m.is_file() && m.len() > 0);
    if !cached_valid {
        let mut sir_module = lower_verify_and_check_strict_domains(&program, strict_domains);
        let opt_pipeline = syntra_opt::OptimizationPipeline::default_pipeline();
        let _ = opt_pipeline.optimize(&mut sir_module);

        let pid = std::process::id();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_obj = cache_dir.join(format!("syn_run_{key}_{pid}_{nonce}.o"));
        let tmp_bin = cache_dir.join(format!("syn_run_{key}_{pid}_{nonce}.bin"));
        if let Err(err) =
            syntra_backend_cranelift::compile_module_to_object_target(&sir_module, &tmp_obj, None)
        {
            eprintln!("❌ Native JIT Compilation Error: {err}");
            exit(1);
        }
        if let Err(err) = syntra_backend_cranelift::link_executable_with_libs(
            &tmp_obj,
            &tmp_bin,
            None,
            &resolved_link_libs,
        ) {
            let _ = fs::remove_file(&tmp_obj);
            let _ = fs::remove_file(&tmp_bin);
            eprintln!("❌ Native JIT Linker Error: {err}");
            exit(1);
        }
        let _ = fs::remove_file(&tmp_obj);
        if let Err(rename_err) = fs::rename(&tmp_bin, &cached_bin) {
            if fs::symlink_metadata(&cached_bin)
                .is_ok_and(|m| !m.file_type().is_symlink() && m.is_file() && m.len() > 0)
            {
                let _ = fs::remove_file(&tmp_bin);
            } else {
                eprintln!(
                    "⚠️  Failed to atomically publish cached binary ({rename_err}); executing temporary binary directly."
                );
                exec_path = tmp_bin;
                cleanup_exec_path = true;
            }
        }
    }

    let status = std::process::Command::new(&exec_path).args(&args).status();
    if cleanup_exec_path {
        let _ = fs::remove_file(&exec_path);
    }
    match status {
        Ok(s) => {
            if !s.success() {
                exit(s.code().unwrap_or(1));
            }
        }
        Err(err) => {
            eprintln!("❌ Failed to execute cached native binary: {err}");
            exit(1);
        }
    }
}

fn execute_file(file: &Path, args: Vec<String>, sar: bool, allow_ffi: bool) {
    let filename = file.display().to_string();
    let (program, source, manifest) = load_program_or_exit(file);
    let strict_domains =
        enforce_frontend_and_strict_domains(&filename, &program, &source, manifest.as_ref());
    enforce_ffi_capability(&program, manifest.as_ref(), allow_ffi);
    if strict_domains {
        let _ = lower_verify_and_check_strict_domains(&program, true);
    }

    let sar_engine = if sar {
        println!(
            "⚡ [SAR] Initializing Self-Adapting Runtime Governor (live guard-checked Cranelift JIT specialization)..."
        );
        let mut engine = syntra_runtime::SarEngine::new_active();
        engine.record_task_queue(1, 0);
        Some(std::sync::Arc::new(std::sync::Mutex::new(engine)))
    } else {
        None
    };

    // Stage 3: Fast Execution
    let result = if let Some(ref shared_sar) = sar_engine {
        syntra_runtime::run_with_sar(&program, args, std::sync::Arc::clone(shared_sar))
    } else {
        syntra_runtime::run_with_args(&program, args)
    };

    if let Some(ref shared_sar) = sar_engine {
        let mut engine = shared_sar.lock().unwrap();
        let action = engine.evaluate();
        println!("⚡ [SAR] Evaluated governor state: {action:?}");
        println!("\n{}", engine.report_summary());
    }

    match result {
        Ok(res) => match res {
            syntra_runtime::Value::Void => {}
            syntra_runtime::Value::Int(code) => {
                println!("\n[Program exited with code: {code}]");
            }
            other => {
                println!("\n[Program returned: {other}]");
            }
        },
        Err(err) => {
            eprintln!("\n❌ Runtime Error: {err}");
            exit(1);
        }
    }
}

fn host_target_triple() -> &'static str {
    if cfg!(target_arch = "aarch64") && cfg!(target_os = "macos") {
        "aarch64-apple-darwin"
    } else if cfg!(target_arch = "x86_64") && cfg!(target_os = "macos") {
        "x86_64-apple-darwin"
    } else if cfg!(target_arch = "x86_64") && cfg!(target_os = "linux") {
        "x86_64-unknown-linux-gnu"
    } else if cfg!(target_arch = "aarch64") && cfg!(target_os = "linux") {
        "aarch64-unknown-linux-gnu"
    } else if cfg!(target_arch = "x86_64") && cfg!(target_os = "windows") {
        "x86_64-pc-windows-msvc"
    } else if cfg!(target_arch = "aarch64") && cfg!(target_os = "windows") {
        "aarch64-pc-windows-msvc"
    } else {
        "unknown-unknown-unknown"
    }
}

struct PreparedBuild {
    sir_module: syntra_sir::ir::SirModule,
    effective_target: String,
    manifest: syntra_provenance::BuildIdentity,
    package_manifest: Option<syntra_frontend::PackageManifest>,
    passes_applied: usize,
    pgo_applied: bool,
    primary_source: String,
    sources: Vec<(String, String)>,
    source_path: String,
}

fn resolve_matching_approved_strategy(
    file: &Path,
    effective_target: &str,
) -> Option<syntra_sandbox::ApprovedStrategy> {
    let mut candidate_dirs = vec![PathBuf::from(".")];
    if let Some(parent) = file.parent() {
        if !parent.as_os_str().is_empty() {
            let cwd_canon = fs::canonicalize(".").ok();
            let parent_canon = fs::canonicalize(parent).ok();
            if cwd_canon != parent_canon {
                candidate_dirs.push(parent.to_path_buf());
            }
        }
    }

    for dir in candidate_dirs {
        match syntra_sandbox::ApprovedStrategy::load_from_dir_checked(&dir) {
            Ok(Some(approved)) => match approved.matches_source_in_dir(file, &dir) {
                Ok(true) => {
                    if !approved.matches_target_triple(effective_target) {
                        eprintln!(
                            "❌ Approved strategy '{}' targets {}/{}, which does not match build target '{}'",
                            approved.approved_candidate_id,
                            approved.target_os,
                            approved.target_arch,
                            effective_target
                        );
                        exit(1);
                    }
                    return Some(approved);
                }
                Ok(false) => continue,
                Err(err) => {
                    eprintln!(
                        "❌ Failed to verify source binding for '.syntra/approved_strategy.json': {err}"
                    );
                    exit(1);
                }
            },
            Ok(None) => continue,
            Err(err) => {
                eprintln!(
                    "❌ Invalid or unverified '.syntra/approved_strategy.json' in '{}': {err}",
                    dir.display()
                );
                eprintln!(
                    "   Remove the stale/tampered manifest or re-run 'syn experiment <file>' and 'syn approve <candidate_id>'."
                );
                exit(1);
            }
        }
    }

    None
}

fn prepare_build_artifact(
    file: &Path,
    target: Option<String>,
    pgo: bool,
    profile_override: Option<PathBuf>,
    quiet: bool,
) -> PreparedBuild {
    let filename = file.display().to_string();
    let effective_target = target.unwrap_or_else(|| host_target_triple().to_string());

    let loaded = load_program_full_or_exit(file);
    let strict_domains = enforce_frontend_and_strict_domains(
        &filename,
        &loaded.program,
        &loaded.source,
        loaded.manifest.as_ref(),
    );

    // 3. SIR Lowering & Invariant Verification
    let mut sir_module = lower_verify_and_check_strict_domains(&loaded.program, strict_domains);

    // Check PackageManifest for optimization settings
    let explicit_pgo = pgo || profile_override.is_some();
    let should_pgo = explicit_pgo
        || loaded
            .manifest
            .as_ref()
            .and_then(|m| m.optimization.pgo.as_deref())
            == Some("locked");

    // Check for verified developer-approved SECE strategy (.syntra/approved_strategy.json)
    // unless the caller explicitly requested a PGO build via CLI flags.
    let approved_strategy_opt = if explicit_pgo {
        None
    } else {
        resolve_matching_approved_strategy(file, &effective_target)
    };

    let mut build_mode = "standard";
    let mut approval_digest = None;
    let mut profile_digest = None;
    let mut pgo_applied = false;

    // 4. Optimization Pipeline (Developer Approved Strategy, PGO, or Default Pipeline)
    let pipeline = if let Some(ref approved) = approved_strategy_opt {
        if !quiet {
            println!(
                "🎯 Approved Strategy: Consuming '.syntra/approved_strategy.json' (Candidate: '{}', Policy: '{}')",
                approved.approved_candidate_id, approved.policy
            );
        }
        build_mode = "approved-strategy";
        approval_digest = Some(approved.integrity_hash.clone());
        let strategy_kind = match approved.to_strategy_kind() {
            Ok(kind) => kind,
            Err(err) => {
                eprintln!("❌ Approved strategy error: {err}");
                exit(1);
            }
        };
        match strategy_kind {
            syntra_sandbox::candidate::StrategyKind::Baseline => {
                syntra_opt::OptimizationPipeline::empty()
            }
            syntra_sandbox::candidate::StrategyKind::EscapePromoted => {
                syntra_opt::OptimizationPipeline::escape_promotion_only()
            }
            syntra_sandbox::candidate::StrategyKind::ConstantFolded => {
                syntra_opt::OptimizationPipeline::constant_folding_dce()
            }
            syntra_sandbox::candidate::StrategyKind::AggressiveCombined => {
                syntra_opt::OptimizationPipeline::aggressive_combined()
            }
        }
    } else if should_pgo {
        let mut resolved_profile = None;
        if let Some(ref custom_p) = profile_override {
            if custom_p.is_file() {
                resolved_profile = Some(custom_p.clone());
            }
        }
        if resolved_profile.is_none() {
            let synlock = Path::new("profile.synlock");
            if synlock.is_file() {
                resolved_profile = Some(synlock.to_path_buf());
            } else if let Some(parent) = file.parent() {
                let parent_synlock = parent.join("profile.synlock");
                if parent_synlock.is_file() {
                    resolved_profile = Some(parent_synlock);
                }
            }
        }
        if resolved_profile.is_none() {
            let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("app");
            let json_cand = Path::new(".syntra")
                .join("profiles")
                .join(format!("{stem}.profile.json"));
            if json_cand.is_file() {
                resolved_profile = Some(json_cand);
            }
        }

        if let Some(prof_path) = resolved_profile {
            if let Ok(content) = fs::read_to_string(&prof_path) {
                if let Some(lockfile) = syntra_runtime::RuntimeProfileData::from_synlock(&content) {
                    if !lockfile.matches_target_triple(&effective_target) {
                        eprintln!(
                            "❌ PGO profile architecture '{}' does not match build target '{}'",
                            lockfile.target_arch, effective_target
                        );
                        exit(1);
                    }
                    if !quiet {
                        println!(
                            "🎯 PGO: Consuming profile lockfile '{}' (Integrity: {})",
                            prof_path.display(),
                            lockfile.integrity_hash
                        );
                    }
                    let mut hot_set = std::collections::HashSet::new();
                    let mut call_counts = std::collections::HashMap::new();
                    for (k, v) in &lockfile.functions {
                        if v.is_hot {
                            hot_set.insert(k.clone());
                        }
                        call_counts.insert(k.clone(), v.call_count);
                    }
                    build_mode = "pgo";
                    profile_digest = Some(lockfile.integrity_hash.clone());
                    pgo_applied = true;
                    syntra_opt::OptimizationPipeline::with_pgo(
                        syntra_opt::PgoOptimizationPass::new(hot_set, call_counts),
                    )
                } else {
                    syntra_opt::OptimizationPipeline::default_pipeline()
                }
            } else {
                syntra_opt::OptimizationPipeline::default_pipeline()
            }
        } else {
            if pgo && !quiet {
                println!("ℹ️ PGO: No profile.synlock found. Build proceeding with standard static optimization.");
            }
            syntra_opt::OptimizationPipeline::default_pipeline()
        }
    } else {
        syntra_opt::OptimizationPipeline::default_pipeline()
    };

    let opt_report = match pipeline.optimize_with_report(&mut sir_module) {
        Ok(report) => report,
        Err(diagnostics) => {
            eprintln!("❌ Optimization invariant check failed:");
            for diagnostic in diagnostics {
                eprintln!("[{}] {}", diagnostic.code, diagnostic.message);
            }
            exit(1);
        }
    };

    if let Some(ref approved) = approved_strategy_opt {
        if let Err(err) = approved.verify_candidate_sir(&sir_module) {
            eprintln!(
                "❌ Approved strategy '{}' is stale or does not match compiled SIR: {err}",
                approved.approved_candidate_id
            );
            eprintln!(
                "   Re-run 'syn experiment {}' and 'syn approve {}' to refresh approval evidence.",
                file.display(),
                approved.approved_candidate_id
            );
            exit(1);
        }
    }

    // 5. Cryptographic Build Identity (Specification 09)
    let manifest = syntra_provenance::BuildIdentity::compute_from_inputs(
        &syntra_provenance::BuildIdentityInputs {
            sources: &loaded.sources,
            module: &sir_module,
            target_triple: &effective_target,
            compiler_version: env!("CARGO_PKG_VERSION"),
            build_mode,
            applied_strategies: &opt_report.executed_passes,
            dependency_lock_digest: loaded.dependency_lock_digest.as_deref(),
            approval_digest: approval_digest.as_deref(),
            profile_digest: profile_digest.as_deref(),
            policy_digest: loaded.policy_digest.as_deref(),
        },
    );

    PreparedBuild {
        sir_module,
        effective_target,
        manifest,
        package_manifest: loaded.manifest,
        passes_applied: opt_report.mutated_passes.len(),
        pgo_applied,
        primary_source: loaded.source,
        sources: loaded.sources,
        source_path: filename,
    }
}

fn compute_line_starts(src: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (idx, b) in src.bytes().enumerate() {
        if b == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

fn offset_to_line_col(line_starts: &[usize], offset: usize) -> (usize, usize) {
    let line_idx = match line_starts.binary_search(&offset) {
        Ok(i) => i,
        Err(i) => i.saturating_sub(1),
    };
    let line_start = line_starts.get(line_idx).copied().unwrap_or(0);
    (line_idx + 1, offset.saturating_sub(line_start) + 1)
}

fn emit_native_debug_map(binary_path: &Path, prepared: &PreparedBuild) -> Result<PathBuf, String> {
    use crate::lsp::JsonValue;
    use std::collections::{BTreeSet, HashMap};

    let line_starts = compute_line_starts(&prepared.primary_source);
    let source_len = prepared.primary_source.len();

    let mut fn_entries = Vec::with_capacity(prepared.sir_module.functions.len());
    for func in &prepared.sir_module.functions {
        let symbol = if func.name == "main" {
            "main".to_string()
        } else {
            format!("syn_fn_{}", func.name)
        };
        let mut inst_count = 0usize;
        let mut locs: BTreeSet<(usize, usize)> = BTreeSet::new();
        for blk in &func.blocks {
            inst_count += blk.instructions.len();
            for inst in &blk.instructions {
                if inst.span.end > inst.span.start && inst.span.start < source_len {
                    locs.insert(offset_to_line_col(&line_starts, inst.span.start));
                }
            }
        }

        let line_objs: Vec<JsonValue> = locs
            .into_iter()
            .map(|(line, col)| {
                let mut m = HashMap::new();
                m.insert("line".to_string(), JsonValue::Number(line as f64));
                m.insert("col".to_string(), JsonValue::Number(col as f64));
                JsonValue::Object(m)
            })
            .collect();

        let mut fn_obj = HashMap::new();
        fn_obj.insert("name".to_string(), JsonValue::String(func.name.clone()));
        fn_obj.insert("symbol".to_string(), JsonValue::String(symbol));
        fn_obj.insert(
            "blocks".to_string(),
            JsonValue::Number(func.blocks.len() as f64),
        );
        fn_obj.insert(
            "instructions".to_string(),
            JsonValue::Number(inst_count as f64),
        );
        fn_obj.insert("lines".to_string(), JsonValue::Array(line_objs));
        fn_entries.push(JsonValue::Object(fn_obj));
    }

    let mut root = HashMap::new();
    root.insert("format_version".to_string(), JsonValue::Number(1.0));
    root.insert(
        "build_manifest_id".to_string(),
        JsonValue::String(prepared.manifest.composite_manifest_id.clone()),
    );
    root.insert(
        "target_triple".to_string(),
        JsonValue::String(prepared.effective_target.clone()),
    );
    root.insert(
        "source".to_string(),
        JsonValue::String(prepared.source_path.clone()),
    );
    root.insert("functions".to_string(), JsonValue::Array(fn_entries));

    let map_path = PathBuf::from(format!("{}.syndbg.json", binary_path.display()));
    let json_text = JsonValue::Object(root).to_json_string();
    package::atomic_write_file(&map_path, &json_text)
        .map_err(|e| format!("failed to write debug map '{}': {e}", map_path.display()))?;
    Ok(map_path)
}

struct NativeBuildOptions {
    output: Option<PathBuf>,
    target: Option<String>,
    pgo: bool,
    profile_override: Option<PathBuf>,
    debug_map: bool,
    debug_info: bool,
    release: bool,
    native_cpu: bool,
    allow_ffi: bool,
    link_libs: Vec<String>,
}

fn build_native_binary(file: &Path, opts: NativeBuildOptions) -> bool {
    let NativeBuildOptions {
        output,
        target,
        pgo,
        profile_override,
        debug_map,
        debug_info,
        release,
        native_cpu,
        allow_ffi,
        link_libs,
    } = opts;
    let filename = file.display().to_string();
    let target_name = output.unwrap_or_else(|| {
        let stem = file
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("output");
        PathBuf::from(stem)
    });

    println!(
        "🔨 Building native binary for '{filename}' (target: {})...",
        target.as_deref().unwrap_or(host_target_triple())
    );

    let prepared = prepare_build_artifact(file, target, pgo, profile_override, false);
    if !prepared.sir_module.extern_funcs.is_empty()
        && !allow_ffi
        && !prepared
            .package_manifest
            .as_ref()
            .is_some_and(syntra_frontend::PackageManifest::allow_ffi)
    {
        eprintln!(
            "❌ [FFI-003] Security Gate: Program declares extern \"C\" FFI symbol(s) without explicit FFI permission:"
        );
        for ext in &prepared.sir_module.extern_funcs {
            let lib_desc = ext.library.as_deref().unwrap_or("<linked/process>");
            eprintln!("   • {} -> {} ({})", ext.name, ext.symbol, lib_desc);
        }
        eprintln!(
            "\nPass '--allow-ffi' on the command line or set '[security] allow_ffi = true' in syntra.toml to permit native C FFI."
        );
        exit(1);
    }
    let resolved_link_libs =
        validate_and_merge_link_libs(&link_libs, prepared.package_manifest.as_ref());
    println!(
        "⚡ Optimization pipeline applied {} pass(es) with verified invariants.",
        prepared.passes_applied
    );
    println!(
        "🔒 Build Identity Manifest: {}",
        prepared.manifest.composite_manifest_id
    );

    let dwarf_info = if debug_info {
        let file_name = file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("main.syn")
            .to_string();
        let directory = file
            .parent()
            .and_then(|p| {
                if p.as_os_str().is_empty() {
                    None
                } else {
                    Some(p.display().to_string())
                }
            })
            .unwrap_or_else(|| ".".to_string());
        let mut function_sources: std::collections::HashMap<String, (String, String)> =
            std::collections::HashMap::new();
        for (logical_path, src_text) in &prepared.sources {
            if let Ok(parsed) = syntra_syntax::parse(src_text) {
                fn collect_debug_fn_names(
                    items: &[syntra_syntax::ast::Item],
                    prefix: Option<&str>,
                    file: &str,
                    src: &str,
                    out: &mut std::collections::HashMap<String, (String, String)>,
                ) {
                    for item in items {
                        match item {
                            syntra_syntax::ast::Item::Function(f) => {
                                let full = match prefix {
                                    Some(p) => format!("{p}_{}", f.name),
                                    None => f.name.clone(),
                                };
                                out.insert(full, (file.to_string(), src.to_string()));
                            }
                            syntra_syntax::ast::Item::Class(c) => {
                                let cls_full = match prefix {
                                    Some(p) => format!("{p}_{}", c.name),
                                    None => c.name.clone(),
                                };
                                out.insert(
                                    format!("{cls_full}_new"),
                                    (file.to_string(), src.to_string()),
                                );
                                for m in &c.members {
                                    match m {
                                        syntra_syntax::ast::ClassMember::Method(method) => {
                                            out.insert(
                                                format!("{cls_full}_{}", method.func.name),
                                                (file.to_string(), src.to_string()),
                                            );
                                        }
                                        syntra_syntax::ast::ClassMember::Constructor(_) => {
                                            out.insert(
                                                format!("{cls_full}_new"),
                                                (file.to_string(), src.to_string()),
                                            );
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            syntra_syntax::ast::Item::Namespace(ns) => {
                                let next = match prefix {
                                    Some(p) => format!("{p}_{}", ns.name),
                                    None => ns.name.clone(),
                                };
                                collect_debug_fn_names(&ns.items, Some(&next), file, src, out);
                            }
                            _ => {}
                        }
                    }
                }
                collect_debug_fn_names(
                    &parsed.items,
                    None,
                    logical_path,
                    src_text,
                    &mut function_sources,
                );
            }
        }
        Some(syntra_backend_cranelift::DebugSourceInfo {
            file_name,
            directory,
            source: prepared.primary_source.clone(),
            function_sources,
        })
    } else {
        None
    };

    // 6-7. Native Machine Code Emission & Linking
    // (--release uses UB-free LLVM -O3 with cross-module ThinLTO runtime inlining;
    //  default and -g builds use Cranelift).
    if release && !debug_info {
        if native_cpu {
            println!(
                "🚀 Compiling via UB-free LLVM IR (--release, --cpu=native, clang -O3 + ThinLTO)..."
            );
        } else {
            println!("🚀 Compiling via UB-free LLVM IR (--release, clang -O3 + ThinLTO)...");
        }
        match syntra_backend_cranelift::compile_and_link_llvm_release_full(
            &prepared.sir_module,
            &target_name,
            Some(&prepared.effective_target),
            native_cpu,
            &resolved_link_libs,
        ) {
            Ok(used_thinlto) => {
                if used_thinlto {
                    println!("⚡ Cross-module ThinLTO runtime inlining applied.");
                }
            }
            Err(err) => {
                eprintln!("❌ Native Compilation/Link Error: {err}");
                exit(1);
            }
        }
    } else {
        if release && debug_info {
            println!("ℹ️  -g/--debug-info requested: using Cranelift DWARF emitter.");
        }
        let obj_nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let stem = target_name
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("syntra_out");
        let temp_obj = target_name
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .join(format!(".{stem}.{}.{obj_nonce}.o", std::process::id()));
        if let Err(err) = syntra_backend_cranelift::compile_module_to_object_with_debug(
            &prepared.sir_module,
            &temp_obj,
            Some(&prepared.effective_target),
            dwarf_info.as_ref(),
        ) {
            eprintln!("❌ Native Compilation Error: {err}");
            exit(1);
        }

        if let Err(err) = syntra_backend_cranelift::link_executable_with_libs(
            &temp_obj,
            &target_name,
            Some(&prepared.effective_target),
            &resolved_link_libs,
        ) {
            eprintln!("❌ Linker Error: {err}");
            let _ = fs::remove_file(&temp_obj);
            exit(1);
        }

        let _ = fs::remove_file(&temp_obj);
    }

    if debug_map {
        match emit_native_debug_map(&target_name, &prepared) {
            Ok(map_path) => {
                println!("🗺️  Debug Source Map: {}", map_path.display());
            }
            Err(err) => {
                eprintln!("❌ Failed to emit native debug map: {err}");
                exit(1);
            }
        }
    }

    println!(
        "✅ Successfully compiled native executable: {}",
        target_name.display()
    );
    println!("🚀 Run it directly: ./{}", target_name.display());
    prepared.pgo_applied
}

fn optimize_file(file: &Path) {
    let filename = file.display().to_string();
    let (program, source, manifest) = load_program_or_exit(file);
    let strict_domains =
        enforce_frontend_and_strict_domains(&filename, &program, &source, manifest.as_ref());

    let mut sir_module = lower_verify_and_check_strict_domains(&program, strict_domains);

    println!("⚡ Running Syntra Canonical Optimization Pipeline...");
    let pipeline = syntra_opt::OptimizationPipeline::default_pipeline();
    match pipeline.optimize(&mut sir_module) {
        Ok(passes) => {
            println!(
                "✅ Optimizations applied ({passes} passes executed). All SIR invariants verified!"
            );
            println!("\n--- Optimized SIR ---");
            println!("{}", syntra_sir::print_sir_module(&sir_module));
        }
        Err(diags) => {
            eprintln!("❌ Optimization invariant check failed:");
            for d in diags {
                eprintln!("[{}] {}", d.code, d.message);
            }
            exit(1);
        }
    }
}

fn plan_file(file: &Path) {
    let filename = file.display().to_string();
    let (program, source, manifest) = load_program_or_exit(file);
    let strict_domains =
        enforce_frontend_and_strict_domains(&filename, &program, &source, manifest.as_ref());

    let sir_module = lower_verify_and_check_strict_domains(&program, strict_domains);

    let analysis = syntra_analysis::analyze_module(&sir_module);

    let profile = if Path::new("profile.synlock").is_file() {
        fs::read_to_string("profile.synlock")
            .ok()
            .and_then(|c| syntra_runtime::RuntimeProfileData::from_synlock(&c))
            .map(|l| syntra_runtime::RuntimeProfileData::from_lockfile(&l))
    } else {
        None
    };

    let coordinator =
        syntra_intelligence::IntelligenceCoordinator::new(syntra_intelligence::PolicyMode::Approve);
    println!(
        "{}",
        coordinator.format_plan_report(&sir_module, Some(&analysis), profile.as_ref())
    );
}

struct ManifestOptions {
    file: Option<PathBuf>,
    target: Option<String>,
    pgo: bool,
    profile_override: Option<PathBuf>,
    json: bool,
    sign_key: Option<PathBuf>,
    verify_manifest: Option<PathBuf>,
    expected_signer: Option<String>,
    require_signature: bool,
}

fn manifest_file(opts: ManifestOptions) {
    if let Some(manifest_path) = opts.verify_manifest {
        let raw = match fs::read_to_string(&manifest_path) {
            Ok(c) => c,
            Err(e) => {
                eprintln!(
                    "❌ Failed to read manifest '{}': {e}",
                    manifest_path.display()
                );
                exit(1);
            }
        };
        let parsed = match syntra_provenance::BuildIdentity::from_manifest_json(raw.trim()) {
            Ok(id) => id,
            Err(err) => {
                eprintln!("❌ Manifest verification failed: {err}");
                exit(1);
            }
        };
        if let Err(err) =
            parsed.verify_with_signature(opts.expected_signer.as_deref(), opts.require_signature)
        {
            eprintln!("❌ Manifest signature verification failed: {err}");
            exit(1);
        }
        if opts.json {
            println!("{}", parsed.to_manifest_json());
        } else {
            println!("✅ Manifest verified: {}", parsed.composite_manifest_id);
        }
        return;
    }

    let Some(file) = opts.file else {
        eprintln!("❌ Error: a .syn file path is required unless --verify-manifest is provided.");
        exit(1);
    };

    let mut prepared =
        prepare_build_artifact(&file, opts.target, opts.pgo, opts.profile_override, true);
    if let Some(key_path) = opts.sign_key {
        let seed_hex = match fs::read_to_string(&key_path) {
            Ok(c) => c,
            Err(e) => {
                eprintln!(
                    "❌ Failed to read signing key file '{}': {e}",
                    key_path.display()
                );
                exit(1);
            }
        };
        if let Err(err) = prepared.manifest.sign_with_seed_hex(seed_hex.trim()) {
            eprintln!("❌ Failed to sign build manifest: {err}");
            exit(1);
        }
    }
    if opts.json {
        println!("{}", prepared.manifest.to_manifest_json());
    } else {
        println!("{}", prepared.manifest.to_manifest_text());
    }
}

fn check_file(file: &Path, dump_ast: bool, dump_sir: bool) {
    let filename = file.display().to_string();
    println!("🔍 Checking '{filename}'...");

    let (program, source, manifest) = load_program_or_exit(file);
    let strict_domains = manifest
        .as_ref()
        .is_some_and(syntra_frontend::PackageManifest::strict_memory_domains);
    println!(
        "✅ Syntax check passed! Successfully parsed {} top-level item(s).",
        program.items.len()
    );
    if dump_ast {
        println!("\n--- Abstract Syntax Tree (AST) ---");
        println!("{program:#?}");
    }

    match syntra_frontend::check_with_domains(&program, strict_domains) {
        Ok(()) => {
            if strict_domains {
                println!("✅ Type & strict memory-domain checks passed! 0 errors found.");
            } else {
                println!("✅ Type check passed! 0 semantic errors found.");
            }
        }
        Err(diagnostics) => {
            eprintln!("❌ Check failed with {} error(s):\n", diagnostics.len());
            for diag in diagnostics {
                diag.emit(&filename, &source);
            }
            exit(1);
        }
    }

    if dump_sir {
        emit_sir(&program, strict_domains);
    } else if strict_domains {
        let _ = lower_verify_and_check_strict_domains(&program, true);
    }
}

fn emit_sir(program: &syntra_syntax::ast::Program, strict_domains: bool) {
    let module = lower_verify_and_check_strict_domains(program, strict_domains);
    println!("✅ SIR verifier checks passed for this module.");
    println!("\n--- Syntra Intermediate Representation (SIR) ---");
    println!("{}", syntra_sir::print_sir_module(&module));
}

struct TempTestBuildDir(PathBuf);

impl TempTestBuildDir {
    fn create() -> Result<Self, String> {
        static TEST_DIR_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let pid = std::process::id();
        let base = std::env::temp_dir();
        for _ in 0..32 {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|e| format!("system clock error: {e}"))?
                .as_nanos();
            let seq = TEST_DIR_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = base.join(format!("syntra_cli_test_runner_{pid}_{unique}_{seq}"));
            match fs::create_dir(&dir) {
                Ok(()) => {
                    let verified = ensure_private_cache_dir(&dir)?;
                    return Ok(Self(verified));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(format!("failed to create temp test directory: {e}")),
            }
        }
        Err("failed to allocate unique private temp test directory after 32 attempts".to_string())
    }
}

impl Drop for TempTestBuildDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn is_syntra_test_filename(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    name.ends_with(".syn") && (name.starts_with("test_") || name.ends_with("_test.syn"))
}

fn collect_syntra_test_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("failed to read directory '{}': {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("directory iteration error: {e}"))?;
        let file_type = entry
            .file_type()
            .map_err(|e| format!("failed to inspect entry '{}': {e}", entry.path().display()))?;
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if file_type.is_dir() {
            if matches!(name, ".git" | ".syntra" | "target" | "node_modules") {
                continue;
            }
            collect_syntra_test_files(&path, out)?;
        } else if file_type.is_file() && is_syntra_test_filename(&path) {
            out.push(path);
        }
    }
    Ok(())
}

fn discover_zero_arg_test_functions(program: &syntra_syntax::ast::Program) -> Vec<String> {
    program
        .items
        .iter()
        .filter_map(|item| {
            if let syntra_syntax::ast::Item::Function(f) = item {
                if f.name.starts_with("test_") && f.params.is_empty() {
                    return Some(f.name.clone());
                }
            }
            None
        })
        .collect()
}

fn program_has_main(program: &syntra_syntax::ast::Program) -> bool {
    program
        .items
        .iter()
        .any(|item| matches!(item, syntra_syntax::ast::Item::Function(f) if f.name == "main"))
}

fn synthesize_filtered_test_program(
    program: &syntra_syntax::ast::Program,
    selected_tests: &[String],
) -> Result<syntra_syntax::ast::Program, String> {
    let mut harness_src = String::from("func main(): int {\n");
    for fn_name in selected_tests {
        let ret_ty = program.items.iter().find_map(|item| {
            if let syntra_syntax::ast::Item::Function(f) = item {
                if &f.name == fn_name {
                    return Some(
                        f.return_type
                            .as_ref()
                            .map(|t| t.name.as_str())
                            .unwrap_or("void"),
                    );
                }
            }
            None
        });
        match ret_ty {
            Some("int") => {
                harness_src.push_str(&format!(
                    "    int __res_{fn_name} = {fn_name}();\n    if (__res_{fn_name} != 0) {{ return __res_{fn_name}; }}\n"
                ));
            }
            Some("bool") => {
                harness_src.push_str(&format!("    if (!{fn_name}()) {{ return 1; }}\n"));
            }
            _ => {
                harness_src.push_str(&format!("    {fn_name}();\n"));
            }
        }
    }
    harness_src.push_str("    return 0;\n}\n");

    let harness_prog = syntra_syntax::parse(&harness_src)
        .map_err(|diags| format!("internal test harness parse failure: {diags:?}"))?;
    let mut items: Vec<syntra_syntax::ast::Item> = program
        .items
        .iter()
        .filter(|item| !matches!(item, syntra_syntax::ast::Item::Function(f) if f.name == "main"))
        .cloned()
        .collect();
    items.extend(harness_prog.items);
    Ok(syntra_syntax::ast::Program { items })
}

fn execute_single_test_file(
    file: &Path,
    native: bool,
    allow_ffi: bool,
    fn_filter: Option<&str>,
    temp_dir: Option<&Path>,
    index: usize,
) -> Result<(), String> {
    let loaded = try_load_program_full(file).map_err(|err| match err {
        LoadFailure::Security(errors) => {
            format!("package verification failed: {}", errors.join("; "))
        }
        LoadFailure::Diagnostics { diagnostics, .. } => diagnostics
            .into_iter()
            .map(|d| format!("[{}] {}", d.code, d.message))
            .collect::<Vec<_>>()
            .join("; "),
    })?;

    let test_fns = discover_zero_arg_test_functions(&loaded.program);
    let effective_program = if let Some(pat) = fn_filter {
        let matching: Vec<String> = test_fns
            .iter()
            .filter(|name| name.contains(pat))
            .cloned()
            .collect();
        if !matching.is_empty() {
            synthesize_filtered_test_program(&loaded.program, &matching)?
        } else if program_has_main(&loaded.program) {
            loaded.program.clone()
        } else {
            return Err(format!(
                "no test_* function matching '{pat}' found in '{}'",
                file.display()
            ));
        }
    } else if !program_has_main(&loaded.program) && !test_fns.is_empty() {
        synthesize_filtered_test_program(&loaded.program, &test_fns)?
    } else {
        loaded.program.clone()
    };

    let strict_domains = loaded
        .manifest
        .as_ref()
        .is_some_and(syntra_frontend::PackageManifest::strict_memory_domains);
    syntra_frontend::check_with_domains(&effective_program, strict_domains).map_err(|diags| {
        diags
            .into_iter()
            .map(|d| format!("[{}] {}", d.code, d.message))
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    check_ffi_capability(&effective_program, loaded.manifest.as_ref(), allow_ffi)?;

    if !native {
        if strict_domains {
            let sir_module = syntra_sir::lower_and_verify(&effective_program).map_err(|diags| {
                diags
                    .into_iter()
                    .map(|d| format!("[{}] {}", d.code, d.message))
                    .collect::<Vec<_>>()
                    .join("; ")
            })?;
            syntra_analysis::EscapeAnalyzer::verify_strict_domains(&sir_module)
                .map_err(|errs| errs.join("; "))?;
        }
        return match syntra_runtime::run_with_args(&effective_program, Vec::new()) {
            Ok(
                syntra_runtime::Value::Void
                | syntra_runtime::Value::Int(0)
                | syntra_runtime::Value::Bool(true),
            ) => Ok(()),
            Ok(syntra_runtime::Value::Int(code)) => {
                Err(format!("main exited with non-zero code {code}"))
            }
            Ok(syntra_runtime::Value::Bool(false)) => Err("main returned false".to_string()),
            Ok(other) => Err(format!("unexpected test return value: {other}")),
            Err(err) => Err(format!("runtime error: {err}")),
        };
    }

    let mut sir_module = syntra_sir::lower_and_verify(&effective_program).map_err(|diags| {
        diags
            .into_iter()
            .map(|d| format!("[{}] {}", d.code, d.message))
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    if strict_domains {
        syntra_analysis::EscapeAnalyzer::verify_strict_domains(&sir_module)
            .map_err(|errs| errs.join("; "))?;
    }
    syntra_opt::OptimizationPipeline::default_pipeline()
        .optimize_with_report(&mut sir_module)
        .map_err(|diags| {
            diags
                .into_iter()
                .map(|d| format!("[{}] {}", d.code, d.message))
                .collect::<Vec<_>>()
                .join("; ")
        })?;

    let build_dir = temp_dir.ok_or_else(|| "missing native test temp directory".to_string())?;
    let target = host_target_triple();
    let obj_path = build_dir.join(format!("test_{index}.o"));
    let bin_path = build_dir.join(format!("test_{index}{}", std::env::consts::EXE_SUFFIX));

    let resolved_link_libs = validate_and_merge_link_libs(&[], loaded.manifest.as_ref());
    syntra_backend_cranelift::compile_module_to_object_target(&sir_module, &obj_path, Some(target))
        .map_err(|e| format!("native compile failed: {e}"))?;
    if resolved_link_libs.is_empty() {
        syntra_backend_cranelift::link_executable_target(&obj_path, &bin_path, Some(target))
            .map_err(|e| format!("native link failed: {e}"))?;
    } else {
        syntra_backend_cranelift::link_executable_with_libs(
            &obj_path,
            &bin_path,
            Some(target),
            &resolved_link_libs,
        )
        .map_err(|e| format!("native link failed: {e}"))?;
    }
    let _ = fs::remove_file(&obj_path);

    let output = std::process::Command::new(&bin_path)
        .output()
        .map_err(|e| format!("failed to execute native test binary: {e}"))?;
    let _ = fs::remove_file(&bin_path);
    if output.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.trim();
        if detail.is_empty() {
            Err(format!(
                "native binary exited with status {}",
                output.status
            ))
        } else {
            Err(format!(
                "native binary exited with status {}: {detail}",
                output.status
            ))
        }
    }
}

fn run_tests(path: Option<PathBuf>, filter: Option<String>, native: bool, allow_ffi: bool) {
    let target_root = match path {
        Some(p) => p,
        None => {
            let default_tests = PathBuf::from("tests");
            if default_tests.is_dir() {
                default_tests
            } else {
                PathBuf::from(".")
            }
        }
    };

    let mut discovered = Vec::new();
    if target_root.is_file() {
        discovered.push(target_root);
    } else if target_root.is_dir() {
        if let Err(err) = collect_syntra_test_files(&target_root, &mut discovered) {
            eprintln!("❌ Test discovery failed: {err}");
            exit(1);
        }
    } else {
        eprintln!(
            "❌ Test path '{}' does not exist.",
            target_root.to_string_lossy()
        );
        exit(1);
    }

    discovered.sort();
    let mut fn_filter_active: Option<String> = None;
    if let Some(ref pat) = filter {
        // Support `file::test_fn`, bare file substring, or bare `test_*` function name filtering.
        if let Some((file_part, fn_part)) = pat.split_once("::") {
            if !file_part.is_empty() {
                discovered.retain(|p| p.to_string_lossy().contains(file_part));
            }
            if !fn_part.is_empty() {
                fn_filter_active = Some(fn_part.to_string());
            }
        } else {
            let path_matched: Vec<PathBuf> = discovered
                .iter()
                .filter(|p| p.to_string_lossy().contains(pat.as_str()))
                .cloned()
                .collect();
            let fn_matched: Vec<PathBuf> = discovered
                .iter()
                .filter(|p| {
                    fs::read_to_string(p)
                        .ok()
                        .and_then(|s| syntra_syntax::parse(&s).ok())
                        .is_some_and(|prog| {
                            discover_zero_arg_test_functions(&prog)
                                .iter()
                                .any(|name| name.contains(pat.as_str()))
                        })
                })
                .cloned()
                .collect();
            if !fn_matched.is_empty() {
                discovered = fn_matched;
                fn_filter_active = Some(pat.clone());
            } else {
                discovered = path_matched;
            }
        }
    }
    if discovered.is_empty() {
        eprintln!("❌ No Syntra test files matched.");
        exit(1);
    }

    let temp_dir = if native {
        match TempTestBuildDir::create() {
            Ok(dir) => Some(dir),
            Err(err) => {
                eprintln!("❌ Failed to initialize native test build directory: {err}");
                exit(1);
            }
        }
    } else {
        None
    };

    let mode_label = if native { "native" } else { "interpreter" };
    println!("running {} test(s) ({mode_label})...", discovered.len());

    let suite_start = std::time::Instant::now();
    let mut passed = 0usize;
    let mut failed = 0usize;

    for (idx, test_path) in discovered.iter().enumerate() {
        let start = std::time::Instant::now();
        let display = match &fn_filter_active {
            Some(fn_pat) => format!("{}::{fn_pat}", test_path.display()),
            None => test_path.display().to_string(),
        };
        match execute_single_test_file(
            test_path,
            native,
            allow_ffi,
            fn_filter_active.as_deref(),
            temp_dir.as_ref().map(|d| d.0.as_path()),
            idx,
        ) {
            Ok(()) => {
                passed += 1;
                println!("test {display} ... ok ({}ms)", start.elapsed().as_millis());
            }
            Err(err) => {
                failed += 1;
                eprintln!(
                    "test {display} ... FAILED ({}ms): {err}",
                    start.elapsed().as_millis()
                );
            }
        }
    }

    let status_word = if failed == 0 { "ok" } else { "FAILED" };
    println!(
        "\ntest result: {status_word}. {passed} passed; {failed} failed; {}ms total",
        suite_start.elapsed().as_millis()
    );
    if failed > 0 {
        exit(1);
    }
}

fn generate_docs(file: &Path, format: &str, output: Option<PathBuf>) {
    doc::generate_docs(file, format, output);
}

fn start_repl() {
    println!("🔮 Syntra v{} Interactive REPL", env!("CARGO_PKG_VERSION"));
    println!("Type Syntra expressions or statements. Type 'exit' or Ctrl+D to exit.\n");

    let stdin = std::io::stdin();
    let mut interp = syntra_runtime::Interpreter::new();
    interp.set_allow_ffi(false);

    loop {
        use std::io::Write;
        print!("syn> ");
        let _ = std::io::stdout().flush();

        let mut line = String::new();
        match stdin.read_line(&mut line) {
            Ok(0) => {
                println!("\nGoodbye!");
                break;
            }
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed == "exit" || trimmed == "quit" {
                    println!("Goodbye!");
                    break;
                }
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(parsed) = syntra_syntax::parse(trimmed) {
                    if let Err(ffi_err) = check_ffi_capability(&parsed, None, false) {
                        eprintln!("❌ {ffi_err}");
                        continue;
                    }
                }
                match interp.eval_line(trimmed) {
                    Ok(Some(val)) => {
                        if !matches!(val, syntra_runtime::Value::Void) {
                            println!("{val}");
                        }
                    }
                    Ok(None) => {}
                    Err(err) => {
                        eprintln!("❌ {err}");
                    }
                }
            }
            Err(e) => {
                eprintln!("Error reading input: {e}");
                break;
            }
        }
    }
}

fn init_package(name: Option<String>) {
    let manifest_syn = Path::new("Package.syn");
    let manifest_toml = Path::new("syntra.toml");
    if manifest_syn.exists() || manifest_toml.exists() {
        eprintln!("❌ Error: Package manifest ('Package.syn' or 'syntra.toml') already exists in current directory.");
        exit(1);
    }

    let raw_pkg_name = name.unwrap_or_else(|| {
        std::env::current_dir()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
            .unwrap_or_else(|| "my_syntra_project".to_string())
    });
    let pkg_name = sanitize_package_name(&raw_pkg_name);
    if !valid_package_identifier(&pkg_name) {
        eprintln!("❌ Error: Invalid package name '{raw_pkg_name}'. Use ASCII letters, digits, '_' or '-'.");
        exit(1);
    }

    let manifest_content = format!(
        r#"// Package.syn - Syntra Package Manifest
package Config {{
    name = "{pkg_name}"
    version = "0.1.0"
    edition = "2026"

    dependencies = [
    ]
}}
"#
    );

    if let Err(e) = fs::write(manifest_syn, manifest_content) {
        eprintln!("❌ Failed to write Package.syn: {e}");
        exit(1);
    }

    let _ = fs::create_dir_all("src");
    let main_path = Path::new("src/main.syn");
    if !main_path.exists() {
        let main_content = r#"fn main(): void {
    println("Hello from Syntra!");
}
"#;
        let _ = fs::write(main_path, main_content);
    }

    let gitignore_path = Path::new(".gitignore");
    if !gitignore_path.exists() {
        let _ = fs::write(
            gitignore_path,
            "/target/\n/.syntra/\nPackage.lock\nsyntra.lock\n",
        );
    }

    println!("✨ Initialized Syntra package '{pkg_name}'");
    println!("   Created Package.syn");
    println!("   Created src/main.syn");
}

fn new_project(path: PathBuf) {
    if path.exists()
        && fs::read_dir(&path)
            .map(|mut d| d.next().is_some())
            .unwrap_or(false)
    {
        eprintln!(
            "❌ Error: Target directory '{}' already exists and is not empty.",
            path.display()
        );
        exit(1);
    }

    if let Err(e) = fs::create_dir_all(&path) {
        eprintln!("❌ Failed to create directory '{}': {}", path.display(), e);
        exit(1);
    }

    let raw_pkg_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "my_syntra_project".to_string());
    let pkg_name = sanitize_package_name(&raw_pkg_name);
    if !valid_package_identifier(&pkg_name) {
        eprintln!("❌ Error: Invalid project name '{raw_pkg_name}'. Use ASCII letters, digits, '_' or '-'.");
        exit(1);
    }

    let manifest_content = format!(
        r#"// Package.syn - Syntra Package Manifest
package Config {{
    name = "{pkg_name}"
    version = "0.1.0"
    edition = "2026"

    dependencies = [
    ]
}}
"#
    );

    let manifest_path = path.join("Package.syn");
    if let Err(e) = fs::write(&manifest_path, manifest_content) {
        eprintln!("❌ Failed to write Package.syn: {e}");
        exit(1);
    }

    let src_dir = path.join("src");
    let _ = fs::create_dir_all(&src_dir);
    let main_path = src_dir.join("main.syn");
    let main_content = r#"fn main(): void {
    println("Hello from Syntra!");
}
"#;
    let _ = fs::write(main_path, main_content);

    let gitignore_path = path.join(".gitignore");
    let _ = fs::write(
        gitignore_path,
        "/target/\n/.syntra/\nPackage.lock\nsyntra.lock\n",
    );

    println!(
        "✨ Created new Syntra project '{}' at '{}'",
        pkg_name,
        path.display()
    );
}

fn add_dependency(
    package_opt: Option<String>,
    path_opt: Option<String>,
    ver_opt: Option<String>,
    git_opt: Option<String>,
    branch_opt: Option<String>,
    tag_opt: Option<String>,
    rev_opt: Option<String>,
) {
    let manifest_path = match syntra_frontend::find_package_manifest(Path::new(".")) {
        Some(p) => p,
        None => {
            eprintln!("❌ Error: No package manifest found ('Package.syn' or 'syntra.toml'). Run 'syn init' to create a package.");
            exit(1);
        }
    };

    let package = match package_opt {
        Some(p) if !p.trim().is_empty() => p,
        _ => {
            if let Some(url) = &git_opt {
                let trimmed_url = url.trim_end_matches('/').trim_end_matches(".git");
                let name = trimmed_url.rsplit('/').next().unwrap_or(trimmed_url);
                name.to_string()
            } else {
                eprintln!("❌ Error: Package name is required unless --git <url> is provided.");
                exit(1);
            }
        }
    };

    if !valid_package_identifier(&package) {
        eprintln!("❌ Error: Invalid package name '{package}'. Use ASCII letters, digits, '_' or '-' and begin with a letter or digit.");
        exit(1);
    }
    for (label, value) in [
        ("path", path_opt.as_deref()),
        ("version", ver_opt.as_deref()),
        ("git URL", git_opt.as_deref()),
        ("branch", branch_opt.as_deref()),
        ("tag", tag_opt.as_deref()),
        ("revision", rev_opt.as_deref()),
    ] {
        if value.is_some_and(|value| value.trim().is_empty() || value.chars().any(char::is_control))
        {
            eprintln!(
                "❌ Error: Dependency {label} cannot be empty or contain control characters."
            );
            exit(1);
        }
    }
    if (git_opt.is_some() && path_opt.is_some())
        || (git_opt.is_some() && ver_opt.is_some())
        || (git_opt.is_none() && (branch_opt.is_some() || tag_opt.is_some() || rev_opt.is_some()))
        || [branch_opt.is_some(), tag_opt.is_some(), rev_opt.is_some()]
            .into_iter()
            .filter(|present| *present)
            .count()
            > 1
    {
        eprintln!("❌ Error: Dependency source and git revision options conflict.");
        exit(1);
    }

    let content = match fs::read_to_string(&manifest_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "❌ Failed to read manifest {}: {}",
                manifest_path.display(),
                e
            );
            exit(1);
        }
    };

    if let Err(errors) = syntra_frontend::PackageManifest::parse_checked(&content) {
        for error in errors {
            eprintln!(
                "❌ Invalid package manifest '{}': {error}",
                manifest_path.display()
            );
        }
        exit(1);
    }

    let is_syn_manifest = manifest_path
        .extension()
        .map(|e| e == "syn")
        .unwrap_or(false)
        || manifest_path
            .file_name()
            .map(|n| n == "Package.syn")
            .unwrap_or(false);

    let mut lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();
    let quote = |value: &str| format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""));

    if is_syn_manifest {
        let dep_entry = if let Some(git) = &git_opt {
            if let Some(b) = &branch_opt {
                format!(
                    "        Dependency.gitBranch({}, {}, {}),",
                    quote(&package),
                    quote(git),
                    quote(b)
                )
            } else if let Some(t) = &tag_opt {
                format!(
                    "        Dependency.gitTag({}, {}, {}),",
                    quote(&package),
                    quote(git),
                    quote(t)
                )
            } else if let Some(r) = &rev_opt {
                format!(
                    "        Dependency.gitRev({}, {}, {}),",
                    quote(&package),
                    quote(git),
                    quote(r)
                )
            } else {
                format!(
                    "        Dependency.git({}, {}),",
                    quote(&package),
                    quote(git)
                )
            }
        } else if let Some(p) = &path_opt {
            if let Some(v) = &ver_opt {
                format!(
                    "        Dependency.package({}, {}, {}),",
                    quote(&package),
                    quote(v),
                    quote(p)
                )
            } else {
                format!(
                    "        Dependency.path({}, {}),",
                    quote(&package),
                    quote(p)
                )
            }
        } else if let Some(v) = &ver_opt {
            format!(
                "        Dependency.version({}, {}),",
                quote(&package),
                quote(v)
            )
        } else {
            format!(
                "        Dependency.version({}, \"0.1.0\"),",
                quote(&package)
            )
        };

        let mut in_deps = false;
        let mut replaced = false;
        let mut insert_idx = None;
        let mut inline_empty_idx = None;

        for (i, line) in lines.iter_mut().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("dependencies") && trimmed.contains('[') {
                if trimmed.contains(']') {
                    // Handle single-line `dependencies = []` or `dependencies = [...]`.
                    let inner = trimmed
                        .split_once('[')
                        .and_then(|(_, rest)| rest.rsplit_once(']').map(|(m, _)| m.trim()))
                        .unwrap_or("");
                    if inner.is_empty() {
                        inline_empty_idx = Some(i);
                        break;
                    }
                    // Expand inline entries onto multiple lines for clean updates.
                    let indent = line[..line.len() - line.trim_start().len()].to_string();
                    let existing_entries: Vec<String> = inner
                        .split("),")
                        .map(|s| s.trim().trim_end_matches(',').to_string())
                        .filter(|s| !s.is_empty())
                        .map(|mut s| {
                            if !s.ends_with(')') {
                                s.push(')');
                            }
                            format!("{indent}    {s},")
                        })
                        .collect();
                    *line = format!("{indent}dependencies = [");
                    let mut expanded = Vec::new();
                    let mut found_inline = false;
                    for entry in existing_entries {
                        if dependency_line_matches_package(&entry, &package) {
                            expanded.push(dep_entry.clone());
                            found_inline = true;
                        } else {
                            expanded.push(entry);
                        }
                    }
                    if !found_inline {
                        expanded.push(dep_entry.clone());
                    }
                    expanded.push(format!("{indent}]"));
                    let tail = lines.split_off(i + 1);
                    lines.extend(expanded);
                    lines.extend(tail);
                    replaced = true;
                    break;
                }
                in_deps = true;
                continue;
            }
            if in_deps {
                if trimmed.starts_with(']') || trimmed.starts_with("];") {
                    insert_idx = Some(i);
                    break;
                }
                if dependency_line_matches_package(trimmed, &package) {
                    *line = dep_entry.clone();
                    replaced = true;
                    break;
                }
            }
        }

        if let Some(idx) = inline_empty_idx {
            let indent = lines[idx][..lines[idx].len() - lines[idx].trim_start().len()].to_string();
            lines[idx] = format!("{indent}dependencies = [");
            lines.insert(idx + 1, dep_entry);
            lines.insert(idx + 2, format!("{indent}]"));
        } else if !replaced {
            if let Some(idx) = insert_idx {
                lines.insert(idx, dep_entry);
            } else {
                // If dependencies array not found, insert before closing `}` of package Config
                if let Some(close_idx) = lines.iter().rposition(|l| l.trim() == "}") {
                    lines.insert(close_idx, "    ]".to_string());
                    lines.insert(close_idx, dep_entry);
                    lines.insert(close_idx, "    dependencies = [".to_string());
                } else {
                    lines.push("    dependencies = [".to_string());
                    lines.push(dep_entry);
                    lines.push("    ]".to_string());
                }
            }
        }
    } else {
        // TOML fallback
        let dep_entry = if let Some(git) = &git_opt {
            let mut parts = vec![format!("git = {}", quote(git))];
            if let Some(b) = &branch_opt {
                parts.push(format!("branch = {}", quote(b)));
            }
            if let Some(t) = &tag_opt {
                parts.push(format!("tag = {}", quote(t)));
            }
            if let Some(r) = &rev_opt {
                parts.push(format!("rev = {}", quote(r)));
            }
            format!("{} = {{ {} }}", package, parts.join(", "))
        } else if let Some(p) = path_opt.as_ref() {
            if let Some(v) = ver_opt.as_ref() {
                format!(
                    "{package} = {{ path = {}, version = {} }}",
                    quote(p),
                    quote(v)
                )
            } else {
                format!("{package} = {{ path = {} }}", quote(p))
            }
        } else if let Some(v) = ver_opt.as_ref() {
            format!("{package} = {}", quote(v))
        } else {
            format!("{package} = \"0.1.0\"")
        };

        let mut in_deps = false;
        let mut deps_found = false;
        let mut replaced = false;

        for line in &mut lines {
            let trimmed = line.trim();
            if trimmed == "[dependencies]" {
                in_deps = true;
                deps_found = true;
                continue;
            }
            if trimmed.starts_with('[') && in_deps {
                in_deps = false;
            }

            if in_deps {
                if let Some((k, _)) = trimmed.split_once('=') {
                    if k.trim() == package {
                        *line = dep_entry.clone();
                        replaced = true;
                        break;
                    }
                }
            }
        }

        if !replaced {
            if deps_found {
                let idx = lines
                    .iter()
                    .position(|l| l.trim() == "[dependencies]")
                    .unwrap();
                lines.insert(idx + 1, dep_entry);
            } else {
                lines.push("[dependencies]".to_string());
                lines.push(dep_entry);
            }
        }
    }

    let updated = lines.join("\n") + "\n";
    if let Err(errors) = syntra_frontend::PackageManifest::parse_checked(&updated) {
        for error in errors {
            eprintln!("❌ Updated package manifest would be invalid: {error}");
        }
        exit(1);
    }
    if let Err(e) = package::atomic_write_file(&manifest_path, &updated) {
        eprintln!("❌ Failed to update {}: {}", manifest_path.display(), e);
        exit(1);
    }

    println!(
        "➕ Added dependency '{}' to {}",
        package,
        manifest_path.display()
    );

    let manifest_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    if git_opt.is_some() {
        let dep = syntra_frontend::PackageDependency {
            name: package.clone(),
            version: ver_opt,
            path: path_opt,
            git: git_opt,
            branch: branch_opt,
            tag: tag_opt,
            rev: rev_opt,
        };
        println!("⬇️  Resolving remote git repository for '{package}'...");
        match syntra_frontend::resolve_git_dependency(manifest_dir, &dep) {
            Ok(cloned_path) => {
                let commit = std::process::Command::new("git")
                    .current_dir(&cloned_path)
                    .args(["rev-parse", "HEAD"])
                    .output()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_else(|_| "HEAD".to_string());
                println!("📦 Cloned into '{}'", cloned_path.display());
                println!("🔒 Locked '{package}' to commit {commit}");
                package::lock_dependencies(false);
            }
            Err(e) => {
                eprintln!("❌ Failed to resolve git dependency '{package}': {e}");
                exit(1);
            }
        }
    }
}

fn sanitize_package_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if valid_package_identifier(trimmed) {
        return trimmed.to_string();
    }
    let cleaned: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    cleaned.trim_matches(|c| c == '-' || c == '_').to_string()
}

fn dependency_line_matches_package(trimmed: &str, package: &str) -> bool {
    // Matches `Dependency.xxx("package", ...)` strictly on the first string argument.
    let Some(paren_idx) = trimmed.find('(') else {
        return false;
    };
    let after_paren = trimmed[paren_idx + 1..].trim_start();
    let expected = format!("\"{package}\"");
    if let Some(rest) = after_paren.strip_prefix(&expected) {
        let next = rest.trim_start();
        return next.is_empty() || next.starts_with(',') || next.starts_with(')');
    }
    false
}

fn valid_package_identifier(value: &str) -> bool {
    let bytes = value.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 128
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(*byte, b'_' | b'-'))
}

fn remove_dependency(package: String) {
    let manifest_path = match syntra_frontend::find_package_manifest(Path::new(".")) {
        Some(p) => p,
        None => {
            eprintln!("❌ Error: No package manifest found ('Package.syn' or 'syntra.toml').");
            exit(1);
        }
    };

    let content = match fs::read_to_string(&manifest_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "❌ Failed to read manifest {}: {}",
                manifest_path.display(),
                e
            );
            exit(1);
        }
    };

    if !valid_package_identifier(&package) {
        eprintln!("❌ Error: Invalid package name '{package}'.");
        exit(1);
    }
    if let Err(errors) = syntra_frontend::PackageManifest::parse_checked(&content) {
        for error in errors {
            eprintln!(
                "❌ Invalid package manifest '{}': {error}",
                manifest_path.display()
            );
        }
        exit(1);
    }

    let is_syn_manifest = manifest_path
        .extension()
        .map(|e| e == "syn")
        .unwrap_or(false)
        || manifest_path
            .file_name()
            .map(|n| n == "Package.syn")
            .unwrap_or(false);

    let mut lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();
    let mut removed = false;

    if is_syn_manifest {
        let mut in_deps = false;
        lines.retain(|line| {
            let trimmed = line.trim();
            if trimmed.starts_with("dependencies") && trimmed.contains('[') {
                if !trimmed.contains(']') {
                    in_deps = true;
                }
                return true;
            }
            if in_deps {
                if trimmed.starts_with(']') || trimmed.starts_with("];") {
                    in_deps = false;
                    return true;
                }
                if dependency_line_matches_package(trimmed, &package) {
                    removed = true;
                    return false;
                }
            }
            true
        });
    } else {
        let mut in_deps = false;
        lines.retain(|line| {
            let trimmed = line.trim();
            if trimmed == "[dependencies]" {
                in_deps = true;
                return true;
            }
            if trimmed.starts_with('[') && in_deps {
                in_deps = false;
            }

            if in_deps {
                if let Some((k, _)) = trimmed.split_once('=') {
                    if k.trim() == package {
                        removed = true;
                        return false;
                    }
                }
            }
            true
        });
    }

    if !removed {
        println!(
            "⚠️ Dependency '{}' was not found in {}",
            package,
            manifest_path.display()
        );
        return;
    }

    let updated = lines.join("\n") + "\n";
    if let Err(errors) = syntra_frontend::PackageManifest::parse_checked(&updated) {
        for error in errors {
            eprintln!("❌ Updated package manifest would be invalid: {error}");
        }
        exit(1);
    }
    if let Err(e) = package::atomic_write_file(&manifest_path, &updated) {
        eprintln!("❌ Failed to update {}: {}", manifest_path.display(), e);
        exit(1);
    }

    println!(
        "➖ Removed dependency '{}' from {}",
        package,
        manifest_path.display()
    );
}

fn install_dependencies(
    registry: Option<PathBuf>,
    expected_signer: Option<String>,
    allow_untrusted_signer: bool,
) {
    let manifest_path = match syntra_frontend::find_package_manifest(Path::new(".")) {
        Some(p) => p,
        None => {
            eprintln!("❌ Error: No package manifest found ('Package.syn' or 'syntra.toml'). Run 'syn init' first.");
            exit(1);
        }
    };

    let content = match fs::read_to_string(&manifest_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "❌ Failed to read manifest {}: {}",
                manifest_path.display(),
                e
            );
            exit(1);
        }
    };

    let manifest = match syntra_frontend::PackageManifest::parse_checked(&content) {
        Ok(manifest) => manifest,
        Err(errors) => {
            for error in errors {
                eprintln!(
                    "❌ Invalid package manifest '{}': {error}",
                    manifest_path.display()
                );
            }
            exit(1);
        }
    };
    let manifest_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let packages_dir = manifest_dir.join(".syntra").join("packages");
    if let Err(error) = package::make_tree_writable(&packages_dir) {
        eprintln!(
            "❌ Failed to unlock package directory '{}': {error}",
            packages_dir.display()
        );
        exit(1);
    }
    if let Err(error) = fs::create_dir_all(&packages_dir) {
        eprintln!(
            "❌ Failed to create package directory '{}': {error}",
            packages_dir.display()
        );
        exit(1);
    }

    let resolved_registry = registry.or_else(|| {
        std::env::var_os("SYNTRA_REGISTRY_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    });
    let resolved_signer = expected_signer.or_else(|| {
        std::env::var("SYNTRA_REGISTRY_SIGNER")
            .ok()
            .filter(|v| !v.trim().is_empty())
    });

    // Resolve remote git or signed registry dependencies
    for dep in &manifest.dependencies {
        if dep.git.is_some() {
            if let Err(e) = syntra_frontend::resolve_git_dependency(manifest_dir, dep) {
                eprintln!("❌ Failed to resolve git dependency '{}': {e}", dep.name);
                exit(1);
            }
        } else if dep.path.is_none() {
            if let Some(ref reg_dir) = resolved_registry {
                if let Err(e) = package::install_registry_dependency_with_policy(
                    manifest_dir,
                    dep,
                    reg_dir,
                    resolved_signer.as_deref(),
                    allow_untrusted_signer,
                ) {
                    eprintln!(
                        "❌ Failed to install signed registry dependency '{}': {e}",
                        dep.name
                    );
                    exit(1);
                }
            }
        }
    }

    let is_syn = manifest_path
        .file_name()
        .map(|n| n == "Package.syn")
        .unwrap_or(false);
    let primary_lock = if is_syn {
        "Package.lock"
    } else {
        "syntra.lock"
    };
    let lock_path = manifest_dir.join(primary_lock);

    // Verify existing lockfile integrity if present
    if lock_path.exists() {
        let existing = match fs::read_to_string(&lock_path) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("❌ Error reading lockfile {}: {e}", lock_path.display());
                exit(1);
            }
        };

        if let Err(mismatches) =
            package::verify_locked_dependencies(manifest_dir, &manifest, &existing)
        {
            let _ = package::protect_package_store_readonly(&packages_dir);
            for m in &mismatches {
                eprintln!("❌ Security Error: {m}");
            }
            eprintln!("❌ Dependency verification failed! Run 'syn lock' to update if changes were intentional.");
            exit(1);
        }
        println!("✅ Verified dependencies against {primary_lock}");
        if let Err(error) = package::protect_package_store_readonly(&packages_dir) {
            eprintln!(
                "❌ Failed to harden package store '{}': {error}",
                packages_dir.display()
            );
            exit(1);
        }
    } else {
        let (lock_content, resolved_count) =
            match package::generate_lock_content(manifest_dir, &manifest) {
                Ok(res) => res,
                Err(e) => {
                    eprintln!("❌ Error resolving dependencies: {e}");
                    exit(1);
                }
            };
        if let Err(e) =
            package::write_lockfile_atomic(manifest_dir, primary_lock, &lock_content, is_syn)
        {
            eprintln!("❌ Failed to write {primary_lock} atomically: {e}");
            exit(1);
        }

        println!(
            "📦 Resolved {} dependenc{}.",
            resolved_count,
            if resolved_count == 1 { "y" } else { "ies" }
        );
        if let Err(error) = package::protect_package_store_readonly(&packages_dir) {
            eprintln!(
                "❌ Failed to harden package store '{}': {error}",
                packages_dir.display()
            );
            exit(1);
        }
        println!("🔒 Generated {primary_lock}");
    }
}

fn analyze_file(file: &Path) {
    let filename = file.display().to_string();
    println!("🔍 Performing Whole-Program Analysis for '{filename}'...\n");

    let (program, source, manifest) = load_program_or_exit(file);
    let strict_domains =
        enforce_frontend_and_strict_domains(&filename, &program, &source, manifest.as_ref());

    let sir_module = lower_verify_and_check_strict_domains(&program, strict_domains);

    let report = syntra_analysis::analyze_module(&sir_module);
    println!("{}", report.print_summary());
}

fn experiment_file(file: &Path, iterations: usize, allow_ffi: bool) {
    let filename = file.display().to_string();
    println!("⚡ Launching Syntra Experimental Compilation Engine (SECE)...");
    println!("   Target: {filename}");
    println!("   Benchmark Iterations: {iterations}\n");

    let (program, source, manifest) = load_program_or_exit(file);
    let strict_domains =
        enforce_frontend_and_strict_domains(&filename, &program, &source, manifest.as_ref());
    enforce_ffi_capability(&program, manifest.as_ref(), allow_ffi);

    let sir_module = lower_verify_and_check_strict_domains(&program, strict_domains);

    match syntra_sandbox::ExperimentalCompilationEngine::run_experiment(
        &filename,
        &sir_module,
        iterations,
    ) {
        Ok(report) => {
            println!("{}", report.format_report());
        }
        Err(err) => {
            eprintln!("❌ SECE Experiment failed: {err}");
            exit(1);
        }
    }
}

fn approve_candidate(candidate_id: String, dir_opt: Option<PathBuf>, source_opt: Option<PathBuf>) {
    let dir = dir_opt.unwrap_or_else(|| PathBuf::from("."));
    match syntra_sandbox::ExperimentalCompilationEngine::approve_candidate_for_source(
        &candidate_id,
        &dir,
        source_opt.as_deref(),
    ) {
        Ok(path) => {
            println!("✅ Successfully approved strategy '{candidate_id}'!");
            println!("🔒 Manifest recorded at: {}", path.display());
        }
        Err(err) => {
            eprintln!("❌ Approval failed: {err}");
            exit(1);
        }
    }
}

fn profile_file(
    file: &Path,
    output: Option<PathBuf>,
    lock: bool,
    allow_ffi: bool,
    args: Vec<String>,
) {
    let filename = file.display().to_string();
    println!("⏱️ Profiling runtime execution for '{filename}'...\n");

    let (program, source, manifest) = load_program_or_exit(file);
    let strict_domains =
        enforce_frontend_and_strict_domains(&filename, &program, &source, manifest.as_ref());
    enforce_ffi_capability(&program, manifest.as_ref(), allow_ffi);
    if strict_domains {
        let _ = lower_verify_and_check_strict_domains(&program, true);
    }

    match syntra_runtime::run_with_profiling(&program, args) {
        Ok((result, profile)) => {
            println!("{}", profile.format_table());

            let stem = file.file_stem().and_then(|s| s.to_str()).unwrap_or("app");
            let profiles_dir = Path::new(".syntra").join("profiles");
            let profile_path = profiles_dir.join(format!("{stem}.profile.json"));
            let json_str = profile.to_json();
            if let Err(error) = package::atomic_write_file(&profile_path, &json_str) {
                eprintln!(
                    "❌ Failed to save profile snapshot '{}': {error}",
                    profile_path.display()
                );
                exit(1);
            }
            println!("💾 Profile snapshot saved: {}", profile_path.display());

            if lock {
                let synlock_str = profile.to_synlock();
                let synlock_path = Path::new("profile.synlock");
                if let Err(e) = package::atomic_write_file(synlock_path, &synlock_str) {
                    eprintln!("❌ Failed to write profile.synlock: {e}");
                    exit(1);
                } else {
                    println!(
                        "🔒 Generated deterministic profile lockfile: {}",
                        synlock_path.display()
                    );
                }
            }

            if let Some(out_p) = output {
                if let Err(error) = package::atomic_write_file(&out_p, &json_str) {
                    eprintln!("❌ Failed to export profile '{}': {error}", out_p.display());
                    exit(1);
                }
                println!("💾 Profile exported to: {}", out_p.display());
            }

            // Demonstrate PGO feedback loop into Whole-Program Analysis (Subsystems 9 -> 3)
            if let Ok(sir_module) = syntra_sir::lower_and_verify(&program) {
                let report =
                    syntra_analysis::analyze_module_with_profile(&sir_module, Some(profile));
                println!("\n{}", report.print_summary());
            }

            match result {
                syntra_runtime::Value::Void => {}
                syntra_runtime::Value::Int(code) => {
                    println!("\n[Program exited with code: {code}]");
                }
                other => {
                    println!("\n[Program returned: {other}]");
                }
            }
        }
        Err(err) => {
            eprintln!("❌ Runtime Error during profiling: {err}");
            exit(1);
        }
    }
}

fn tune_file(
    file: &Path,
    iterations: usize,
    output: Option<PathBuf>,
    allow_ffi: bool,
    args: Vec<String>,
) {
    let filename = file.display().to_string();
    println!("═════════════════════════════════════════════════════════════════════════");
    println!("       Syntra Autonomous PGO Tuning Engine (syn tune)                    ");
    println!("═════════════════════════════════════════════════════════════════════════");
    println!("🎯 Target Application: {filename}");
    println!("🔄 Sandbox Iterations: {iterations}\n");

    // Phase 1: Runtime Profiling & Lockfile Generation (Subsystem 9 SAR)
    println!("--- [Phase 1/4] Profiling Runtime Workload (SAR Telemetry) ---");
    let (program, source, manifest) = load_program_or_exit(file);
    let strict_domains =
        enforce_frontend_and_strict_domains(&filename, &program, &source, manifest.as_ref());
    enforce_ffi_capability(&program, manifest.as_ref(), allow_ffi);
    if strict_domains {
        let _ = lower_verify_and_check_strict_domains(&program, true);
    }

    match syntra_runtime::run_with_profiling(&program, args) {
        Ok((_, profile)) => {
            println!(
                "✅ Execution profiling completed ({} functions tracked).",
                profile.functions.len()
            );
            let synlock_str = profile.to_synlock();
            let synlock_path = Path::new("profile.synlock");
            if let Err(error) = package::atomic_write_file(synlock_path, &synlock_str) {
                eprintln!("❌ Failed to persist current-run PGO profile: {error}");
                exit(1);
            }
            if syntra_runtime::RuntimeProfileData::from_synlock(&synlock_str).is_none() {
                eprintln!("❌ Generated PGO profile failed integrity/format validation");
                exit(1);
            }
            println!("🔒 Generated canonical profile lockfile: profile.synlock");
        }
        Err(e) => {
            eprintln!("❌ Profiling run failed: {e}");
            exit(1);
        }
    }

    // Phase 2: Ephemeral Sandbox Exploration & Differential Verification (Subsystem 7 Sandbox)
    println!("\n--- [Phase 2/4] Sandbox Differential Testing & Pareto Ranking ---");
    let sir_module = match syntra_sir::lower_and_verify(&program) {
        Ok(m) => m,
        Err(diags) => {
            for d in diags {
                eprintln!("[{}] {}", d.code, d.message);
            }
            exit(1);
        }
    };

    match syntra_sandbox::ExperimentalCompilationEngine::run_experiment(
        &filename,
        &sir_module,
        iterations,
    ) {
        Ok(rep) => {
            println!("{}", rep.format_report());
        }
        Err(err) => {
            eprintln!("❌ Sandbox experiment failed: {err}");
            exit(1);
        }
    }

    // Phase 3: Empirical Model Retraining & Calibration (Subsystem 10 SLS)
    println!("--- [Phase 3/4] Syntra Learning System (SLS Model Calibration) ---");
    let dataset_path = Path::new(".syntra/datasets/training_records.jsonl");
    if dataset_path.is_file() {
        let dataset = match syntra_intelligence::OptimizationDataset::load_validated_from_file(
            dataset_path,
        ) {
            Ok(ds) => ds,
            Err(e) => {
                eprintln!("❌ Failed to load training dataset: {e}");
                exit(1);
            }
        };
        let (train_set, test_set) = dataset.split_train_test(0.20);
        if let Some(trained_model) =
            syntra_intelligence::ModelPredictor::train_from_dataset(&train_set)
        {
            let audit_path = Path::new(".syntra/models/audit.log");
            let reg_path = Path::new(".syntra/models/registry.json");
            let mut reg = match syntra_intelligence::VersionedModelRegistry::load_or_init(reg_path)
            {
                Ok(reg) => reg,
                Err(e) => {
                    eprintln!("❌ Failed to load model registry: {e}");
                    exit(1);
                }
            };
            let baseline = syntra_intelligence::SupervisedEnsembleModel::new_default_baseline(
                &trained_model.metadata.target_architecture,
            );
            let decision = match reg.promote_candidate(
                trained_model,
                &baseline,
                &test_set,
                Some(audit_path),
            ) {
                Ok(decision) => decision,
                Err(e) => {
                    eprintln!("❌ Failed to record model promotion gate decision: {e}");
                    exit(1);
                }
            };
            match decision {
                syntra_intelligence::PromotionGateDecision::Approved(report) => {
                    println!(
                        "🧠 Model promoted: {} (RMSE: {:.2}%, Calibration Error: {:.3})",
                        report.version, report.rmse_speedup_pct, report.expected_calibration_error
                    );
                }
                syntra_intelligence::PromotionGateDecision::Rejected { reason, .. } => {
                    println!(
                        "ℹ️  Candidate model failed promotion gate ({reason}); retaining active version {}",
                        reg.active_version()
                    );
                }
            }
            if let Err(e) = reg.save_registry_manifest(reg_path) {
                eprintln!("❌ Failed to save model registry manifest: {e}");
                exit(1);
            }
        }
    }

    // Phase 4: Final Release Native Build with Verified PGO (Subsystem 5 Optimizer)
    println!("\n--- [Phase 4/4] Compiling Optimized Release Executable (PGO Enforced) ---");
    let pgo_applied = build_native_binary(
        file,
        NativeBuildOptions {
            output,
            target: None,
            pgo: true,
            profile_override: Some(PathBuf::from("profile.synlock")),
            debug_map: false,
            debug_info: false,
            release: false,
            native_cpu: false,
            allow_ffi,
            link_libs: Vec::new(),
        },
    );

    if !pgo_applied {
        eprintln!("❌ Final build did not consume the current-run PGO profile");
        exit(1);
    }

    println!("\n═════════════════════════════════════════════════════════════════════════");
    println!("✅ AUTONOMOUS TUNING COMPLETE: Release binary optimized with empirical PGO!");
    println!("═════════════════════════════════════════════════════════════════════════");
}

pub fn run() {
    match std::thread::Builder::new()
        .name("syn-driver".to_string())
        .stack_size(64 * 1024 * 1024)
        .spawn(run_inner)
    {
        Ok(handle) => {
            if let Err(err) = handle.join() {
                std::panic::resume_unwind(err);
            }
        }
        Err(_) => run_inner(),
    }
}

fn run_inner() {
    let cli = Cli::parse();

    match cli.command {
        Some(Commands::Run {
            file,
            sar,
            fast,
            allow_ffi,
            args,
        }) => {
            if fast {
                execute_file_fast(&file, args, allow_ffi);
            } else {
                execute_file(&file, args, sar, allow_ffi);
            }
        }
        Some(Commands::Build {
            file,
            output,
            target,
            pgo,
            profile,
            debug_map,
            debug_info,
            release,
            cpu,
            allow_ffi,
            link_libs,
        }) => {
            build_native_binary(
                &file,
                NativeBuildOptions {
                    output,
                    target,
                    pgo,
                    profile_override: profile,
                    debug_map,
                    debug_info,
                    release,
                    native_cpu: cpu == "native",
                    allow_ffi,
                    link_libs,
                },
            );
        }
        Some(Commands::Check {
            file,
            dump_ast,
            dump_sir,
        }) => {
            check_file(&file, dump_ast, dump_sir);
        }
        Some(Commands::Sir { file }) => {
            let filename = file.display().to_string();
            let (program, source, manifest) = load_program_or_exit(&file);
            let strict_domains = enforce_frontend_and_strict_domains(
                &filename,
                &program,
                &source,
                manifest.as_ref(),
            );
            emit_sir(&program, strict_domains);
        }
        Some(Commands::Opt { file }) => {
            optimize_file(&file);
        }
        Some(Commands::Plan { file }) => {
            plan_file(&file);
        }
        Some(Commands::Manifest {
            file,
            target,
            pgo,
            profile,
            json,
            sign_key,
            verify_manifest,
            expected_signer,
            require_signature,
        }) => {
            manifest_file(ManifestOptions {
                file,
                target,
                pgo,
                profile_override: profile,
                json,
                sign_key,
                verify_manifest,
                expected_signer,
                require_signature,
            });
        }
        Some(Commands::Doc {
            file,
            format,
            output,
        }) => {
            generate_docs(&file, &format, output);
        }
        Some(Commands::Init { name }) => {
            init_package(name);
        }
        Some(Commands::New { path }) => {
            new_project(path);
        }
        Some(Commands::Add {
            package,
            path,
            version,
            git,
            branch,
            tag,
            rev,
        }) => {
            add_dependency(package, path, version, git, branch, tag, rev);
        }
        Some(Commands::Remove { package }) => {
            remove_dependency(package);
        }
        Some(Commands::Install {
            registry,
            expected_signer,
            allow_untrusted_signer,
        }) => {
            install_dependencies(registry, expected_signer, allow_untrusted_signer);
        }
        Some(Commands::Publish {
            registry,
            sign_key,
            vendor,
        }) => match package::publish_package(&registry, &sign_key, vendor) {
            Ok((archive_path, sig_path, signer_pub)) => {
                println!(
                    "✅ Published signed package archive: {}",
                    archive_path.display()
                );
                println!("🔏 Signature manifest: {}", sig_path.display());
                println!("🔑 Signer public key:  {signer_pub}");
            }
            Err(err) => {
                eprintln!("❌ Publish failed: {err}");
                exit(1);
            }
        },
        Some(Commands::Lock { check }) => {
            package::lock_dependencies(check);
        }
        Some(Commands::Pack { out, vendor }) => {
            package::pack_project(out, vendor);
        }
        Some(Commands::Fmt { file, stdin, check }) => {
            if stdin {
                if check {
                    eprintln!("❌ --check cannot be combined with --stdin.");
                    exit(2);
                }
                if let Err(error) = fmt::format_stdin() {
                    eprintln!("❌ {error}");
                    exit(1);
                }
            } else {
                fmt::format_files(file, check);
            }
        }
        Some(Commands::Lsp) => {
            lsp::run_server();
        }
        Some(Commands::Test {
            path,
            filter,
            native,
            allow_ffi,
        }) => {
            run_tests(path, filter, native, allow_ffi);
        }
        Some(Commands::Analyze { file }) => {
            analyze_file(&file);
        }
        Some(Commands::Experiment {
            file,
            iterations,
            allow_ffi,
        }) => {
            experiment_file(&file, iterations, allow_ffi);
        }
        Some(Commands::Approve {
            candidate_id,
            dir,
            source,
        }) => {
            approve_candidate(candidate_id, dir, source);
        }
        Some(Commands::Profile {
            file,
            output,
            lock,
            allow_ffi,
            args,
        }) => {
            profile_file(&file, output, lock, allow_ffi, args);
        }
        Some(Commands::Tune {
            file,
            iterations,
            output,
            allow_ffi,
            args,
        }) => {
            tune_file(&file, iterations, output, allow_ffi, args);
        }
        Some(Commands::Debug {
            file,
            dap,
            allow_ffi,
            args,
        }) => {
            if dap {
                debug::run_dap_server_with_policy(allow_ffi);
            } else if let Some(file) = file {
                if let Err(err) = debug::run_cli_debugger_with_policy(
                    file.to_str().unwrap_or(""),
                    args,
                    allow_ffi,
                ) {
                    eprintln!("❌ Debugger error: {err}");
                    exit(1);
                }
            } else {
                eprintln!(
                    "❌ Error: A source file is required for debugging unless --dap is specified."
                );
                eprintln!("Usage: syn debug <file.syn> [args...] OR syn debug --dap");
                exit(1);
            }
        }
        Some(Commands::Learn { command }) => {
            handle_learn_command(command);
        }
        Some(Commands::Mail { command }) => {
            handle_mail_command(command);
        }
        None => {
            if let Some(file) = cli.file {
                execute_file(&file, cli.args, false, false);
            } else {
                start_repl();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cli_parse_check_and_run_subcommands() {
        let check_args = ["syn", "check", "test.syn", "--dump-ast"];
        let cli = Cli::try_parse_from(check_args).expect("Parse check command");
        match cli.command {
            Some(Commands::Check {
                file,
                dump_ast,
                dump_sir,
            }) => {
                assert_eq!(file, PathBuf::from("test.syn"));
                assert!(dump_ast);
                assert!(!dump_sir);
            }
            _ => panic!("Expected Commands::Check"),
        }

        let run_args = ["syn", "run", "--sar", "test.syn", "arg1", "arg2"];
        let cli_run = Cli::try_parse_from(run_args).expect("Parse run command");
        match cli_run.command {
            Some(Commands::Run {
                file,
                sar,
                fast,
                args,
                ..
            }) => {
                assert_eq!(file, PathBuf::from("test.syn"));
                assert!(sar);
                assert!(!fast);
                assert_eq!(args, vec!["arg1", "arg2"]);
            }
            _ => panic!("Expected Commands::Run"),
        }

        let fast_args = ["syn", "run", "--fast", "test.syn", "arg1"];
        let cli_fast = Cli::try_parse_from(fast_args).expect("Parse fast run command");
        match cli_fast.command {
            Some(Commands::Run {
                file,
                sar,
                fast,
                args,
                ..
            }) => {
                assert_eq!(file, PathBuf::from("test.syn"));
                assert!(!sar);
                assert!(fast);
                assert_eq!(args, vec!["arg1"]);
            }
            _ => panic!("Expected Commands::Run --fast"),
        }
    }

    #[test]
    fn test_cli_parse_build_and_sir() {
        let build_args = [
            "syn",
            "build",
            "main.syn",
            "-o",
            "out_bin",
            "--pgo",
            "--release",
            "--cpu=native",
        ];
        let cli_b = Cli::try_parse_from(build_args).expect("Parse build command");
        match cli_b.command {
            Some(Commands::Build {
                file,
                output,
                pgo,
                release,
                cpu,
                ..
            }) => {
                assert_eq!(file, PathBuf::from("main.syn"));
                assert_eq!(output, Some(PathBuf::from("out_bin")));
                assert!(pgo);
                assert!(release);
                assert_eq!(cpu, "native");
            }
            _ => panic!("Expected Commands::Build"),
        }

        // Test primary SIR command without backwards-compatible AIR aliases
        let sir_args = ["syn", "sir", "main.syn"];
        let cli_sir = Cli::try_parse_from(sir_args).expect("Parse sir command");
        match cli_sir.command {
            Some(Commands::Sir { file }) => {
                assert_eq!(file, PathBuf::from("main.syn"));
            }
            _ => panic!("Expected Commands::Sir"),
        }

        assert!(
            !matches!(
                Cli::try_parse_from(["syn", "air", "main.syn"]),
                Ok(Cli {
                    command: Some(_),
                    ..
                })
            ),
            "legacy 'air' subcommand must not be accepted"
        );
        assert!(
            Cli::try_parse_from(["syn", "check", "--dump-air", "main.syn"]).is_err(),
            "legacy '--dump-air' flag must not be accepted"
        );
    }

    #[test]
    fn test_cli_parse_approve_and_package() {
        let approve_args = [
            "syn",
            "approve",
            "cand_99_test",
            "--dir",
            ".syntra",
            "--source",
            "app.syn",
        ];
        let cli_appr = Cli::try_parse_from(approve_args).expect("Parse approve command");
        match cli_appr.command {
            Some(Commands::Approve {
                candidate_id,
                dir,
                source,
            }) => {
                assert_eq!(candidate_id, "cand_99_test");
                assert_eq!(dir, Some(PathBuf::from(".syntra")));
                assert_eq!(source, Some(PathBuf::from("app.syn")));
            }
            _ => panic!("Expected Commands::Approve"),
        }

        let manifest_args = [
            "syn",
            "manifest",
            "main.syn",
            "--target",
            "x86_64-unknown-linux-gnu",
            "--json",
        ];
        let cli_manifest = Cli::try_parse_from(manifest_args).expect("Parse manifest command");
        match cli_manifest.command {
            Some(Commands::Manifest {
                file,
                target,
                pgo,
                profile,
                json,
                ..
            }) => {
                assert_eq!(file, Some(PathBuf::from("main.syn")));
                assert_eq!(target.as_deref(), Some("x86_64-unknown-linux-gnu"));
                assert!(!pgo);
                assert!(profile.is_none());
                assert!(json);
            }
            _ => panic!("Expected Commands::Manifest"),
        }

        let lock_args = ["syn", "lock", "--check"];
        let cli_pkg = Cli::try_parse_from(lock_args).expect("Parse lock");
        match cli_pkg.command {
            Some(Commands::Lock { check }) => {
                assert!(check);
            }
            _ => panic!("Expected Commands::Lock"),
        }

        let test_args = ["syn", "test", "tests/", "--filter", "smoke", "--native"];
        let cli_test = Cli::try_parse_from(test_args).expect("Parse test command");
        match cli_test.command {
            Some(Commands::Test {
                path,
                filter,
                native,
                allow_ffi,
            }) => {
                assert_eq!(path, Some(PathBuf::from("tests/")));
                assert_eq!(filter.as_deref(), Some("smoke"));
                assert!(native);
                assert!(!allow_ffi);
            }
            _ => panic!("Expected Commands::Test"),
        }

        let ver_err = Cli::try_parse_from(["syn", "--version"])
            .err()
            .expect("--version should trigger clap DisplayVersion");
        assert_eq!(ver_err.kind(), clap::error::ErrorKind::DisplayVersion);
    }

    #[test]
    fn atomic_profile_export_supports_relative_output_paths() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time should be after epoch")
            .as_nanos();
        let path = PathBuf::from(format!(
            ".syntra-profile-export-test-{}-{unique}.json",
            std::process::id()
        ));

        package::atomic_write_file(&path, "profile-data")
            .expect("relative output path should be atomically written");
        assert_eq!(
            fs::read_to_string(&path).expect("profile should be readable"),
            "profile-data"
        );
        fs::remove_file(path).expect("test profile should be cleaned up");
    }
}
