use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct FunctionProfile {
    pub name: String,
    pub call_count: u64,
    pub total_duration: Duration,
    pub allocation_count: u64,
}

#[derive(Debug, Clone)]
pub struct HardwareProfile {
    pub os: String,
    pub arch: String,
    pub num_cpus: usize,
}

impl HardwareProfile {
    pub fn detect() -> Self {
        Self {
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            num_cpus: std::thread::available_parallelism()
                .map(|p| p.get())
                .unwrap_or(1),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LockedFunctionProfile {
    pub name: String,
    pub call_count: u64,
    pub is_hot: bool,
    pub weight_pct: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProfileLockfile {
    pub version: String,
    pub target_arch: String,
    pub integrity_hash: String,
    pub functions: HashMap<String, LockedFunctionProfile>,
}

impl ProfileLockfile {
    /// Returns whether this profile's architecture matches a target triple.
    pub fn matches_target_triple(&self, target_triple: &str) -> bool {
        fn normalize_arch(arch: &str) -> &str {
            match arch {
                "arm64" => "aarch64",
                "amd64" => "x86_64",
                "i386" | "i486" | "i586" | "i686" => "x86",
                other => other,
            }
        }

        let target_arch = target_triple.split('-').next().unwrap_or_default();
        normalize_arch(&self.target_arch) == normalize_arch(target_arch)
    }
}

#[derive(Debug, Clone)]
pub struct RuntimeProfileData {
    pub total_runtime: Duration,
    pub total_allocations: u64,
    pub total_calls: u64,
    pub functions: HashMap<String, FunctionProfile>,
    pub hardware: HardwareProfile,
}

fn profile_lock_integrity_hash(
    version: &str,
    target_arch: &str,
    functions: &HashMap<String, LockedFunctionProfile>,
) -> String {
    fn add_text(hasher: &mut Sha256, text: &str) {
        hasher.update((text.len() as u64).to_le_bytes());
        hasher.update(text.as_bytes());
    }

    let mut hasher = Sha256::new();
    hasher.update(b"SyntraProfileLock\0v1");
    add_text(&mut hasher, version);
    add_text(&mut hasher, target_arch);

    let mut entries: Vec<_> = functions.iter().collect();
    entries.sort_by(|(a, _), (b, _)| a.cmp(b));
    hasher.update((entries.len() as u64).to_le_bytes());
    for (key, profile) in entries {
        add_text(&mut hasher, key);
        add_text(&mut hasher, &profile.name);
        hasher.update(profile.call_count.to_le_bytes());
        hasher.update([u8::from(profile.is_hot)]);
        hasher.update(profile.weight_pct.to_bits().to_le_bytes());
    }

    let digest = hasher.finalize();
    let mut encoded = String::with_capacity(64);
    for &byte in digest.iter() {
        encoded.push(char::from_digit((byte >> 4) as u32, 16).unwrap());
        encoded.push(char::from_digit((byte & 0x0F) as u32, 16).unwrap());
    }
    encoded
}

impl Default for RuntimeProfileData {
    fn default() -> Self {
        Self {
            total_runtime: Duration::default(),
            total_allocations: 0,
            total_calls: 0,
            functions: HashMap::new(),
            hardware: HardwareProfile::detect(),
        }
    }
}

impl RuntimeProfileData {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_lockfile(lock: &ProfileLockfile) -> Self {
        let mut data = Self::new();
        for (name, fp) in &lock.functions {
            data.total_calls += fp.call_count;
            data.functions.insert(
                name.clone(),
                FunctionProfile {
                    name: fp.name.clone(),
                    call_count: fp.call_count,
                    total_duration: Duration::from_micros(fp.call_count * 10),
                    allocation_count: 0,
                },
            );
        }
        data
    }

    pub fn is_hot(&self, func_name: &str) -> bool {
        if let Some(fp) = self.functions.get(func_name) {
            if self.total_calls > 0 && (fp.call_count as f64 / self.total_calls as f64) >= 0.15 {
                return true;
            }
            if fp.call_count >= 100 {
                return true;
            }
        }
        false
    }

    pub fn to_synlock(&self) -> String {
        let mut sorted_funcs: Vec<&FunctionProfile> = self.functions.values().collect();
        sorted_funcs.sort_by(|a, b| a.name.cmp(&b.name));

        let total_micros = self.total_runtime.as_micros().max(1) as f64;
        let mut functions = HashMap::new();
        let mut funcs_entries = Vec::new();
        for fp in &sorted_funcs {
            let func_micros = fp.total_duration.as_micros() as f64;
            let raw_pct = (func_micros / total_micros) * 100.0;
            let pct = if raw_pct.is_finite() {
                (raw_pct * 10.0).round() / 10.0
            } else {
                0.0
            };
            let is_hot = self.is_hot(&fp.name);
            functions.insert(
                fp.name.clone(),
                LockedFunctionProfile {
                    name: fp.name.clone(),
                    call_count: fp.call_count,
                    is_hot,
                    weight_pct: pct,
                },
            );
            funcs_entries.push(format!(
                r#"    "{}": {{ "calls": {}, "is_hot": {}, "weight_pct": {:.1} }}"#,
                fp.name, fp.call_count, is_hot, pct
            ));
        }

        let integrity_hash = profile_lock_integrity_hash("1.1", &self.hardware.arch, &functions);

        format!(
            r#"{{
  "version": "1.1",
  "integrity_hash": "{}",
  "hardware_arch": "{}",
  "functions": {{
{}
  }}
}}
"#,
            integrity_hash,
            self.hardware.arch,
            funcs_entries.join(",\n")
        )
    }

    pub fn from_synlock(content: &str) -> Option<ProfileLockfile> {
        const MAX_PROFILE_LOCK_BYTES: usize = 16 * 1024 * 1024;
        if content.len() > MAX_PROFILE_LOCK_BYTES {
            return None;
        }
        let mut nonempty_lines = content
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty());
        if nonempty_lines.next() != Some("{") || nonempty_lines.next_back() != Some("}") {
            return None;
        }
        let mut version = None;
        let mut integrity_hash = None;
        let mut target_arch = None;
        let mut functions = HashMap::new();

        let mut in_functions = false;
        let mut saw_functions = false;

        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("\"version\":") {
                if version.is_some() {
                    return None;
                }
                if let Some((_, v)) = trimmed.split_once(':') {
                    version = Some(
                        v.trim()
                            .trim_matches(',')
                            .trim()
                            .trim_matches('"')
                            .to_string(),
                    );
                }
            } else if trimmed.starts_with("\"integrity_hash\":") {
                if integrity_hash.is_some() {
                    return None;
                }
                if let Some((_, v)) = trimmed.split_once(':') {
                    integrity_hash = Some(
                        v.trim()
                            .trim_matches(',')
                            .trim()
                            .trim_matches('"')
                            .to_string(),
                    );
                }
            } else if trimmed.starts_with("\"hardware_arch\":") {
                if target_arch.is_some() {
                    return None;
                }
                if let Some((_, v)) = trimmed.split_once(':') {
                    target_arch = Some(
                        v.trim()
                            .trim_matches(',')
                            .trim()
                            .trim_matches('"')
                            .to_string(),
                    );
                }
            } else if trimmed.starts_with("\"functions\":") {
                if saw_functions {
                    return None;
                }
                saw_functions = true;
                in_functions = true;
            } else if in_functions {
                if trimmed.starts_with('}') {
                    in_functions = false;
                } else if trimmed.contains(':') && trimmed.contains('{') {
                    if let Some((name_part, rest)) = trimmed.split_once(':') {
                        let name = name_part.trim().trim_matches('"').to_string();
                        let calls = rest
                            .find("\"calls\":")
                            .and_then(|p| {
                                rest[p + 8..]
                                    .split_once(',')
                                    .or_else(|| rest[p + 8..].split_once('}'))
                            })
                            .and_then(|(v, _)| v.trim().parse::<u64>().ok())?;

                        let is_hot = if rest.contains("\"is_hot\": true") {
                            true
                        } else if rest.contains("\"is_hot\": false") {
                            false
                        } else {
                            return None;
                        };
                        let weight_pct = rest.find("\"weight_pct\":").and_then(|p| {
                            let after = &rest[p + 13..];
                            let num_str = after.split_whitespace().next().unwrap_or("0");
                            num_str
                                .trim_matches(',')
                                .trim_matches('}')
                                .parse::<f64>()
                                .ok()
                        })?;
                        if !weight_pct.is_finite() || weight_pct < 0.0 || name.is_empty() {
                            return None;
                        }

                        if functions
                            .insert(
                                name.clone(),
                                LockedFunctionProfile {
                                    name,
                                    call_count: calls,
                                    is_hot,
                                    weight_pct,
                                },
                            )
                            .is_some()
                        {
                            return None;
                        }
                    }
                } else {
                    return None;
                }
            } else if trimmed != "{" && trimmed != "}" {
                return None;
            }
        }

        let version = version?;
        let target_arch = target_arch?;
        let integrity_hash = integrity_hash?;
        if in_functions
            || !saw_functions
            || version != "1.1"
            || target_arch.is_empty()
            || integrity_hash.len() != 64
            || !integrity_hash.bytes().all(|byte| byte.is_ascii_hexdigit())
            || profile_lock_integrity_hash(&version, &target_arch, &functions) != integrity_hash
        {
            return None;
        }
        Some(ProfileLockfile {
            version,
            target_arch,
            integrity_hash,
            functions,
        })
    }

    pub fn format_table(&self) -> String {
        let mut out = String::new();
        out.push_str("=========================================================================================\n");
        out.push_str("                       Syntra Adaptive Runtime (SAR) Profile                             \n");
        out.push_str("=========================================================================================\n");
        out.push_str(&format!(
            "• Platform / Arch:   {} ({})\n",
            self.hardware.os, self.hardware.arch
        ));
        out.push_str(&format!(
            "• Logical CPU Cores: {}\n",
            self.hardware.num_cpus
        ));
        out.push_str(&format!(
            "• Total Execution:   {:.2} ms\n",
            self.total_runtime.as_micros() as f64 / 1000.0
        ));
        out.push_str(&format!(
            "• Total Allocations: {}\n",
            self.total_allocations
        ));
        out.push_str(&format!("• Total Calls:       {}\n", self.total_calls));
        out.push_str("-----------------------------------------------------------------------------------------\n");
        out.push_str(
            format!(
                "{:<24} {:<12} {:<16} {:<10} {:<12} {:<8}\n",
                "Function", "Calls", "Time (µs)", "% Time", "Allocs", "PGO Hot"
            )
            .as_str(),
        );
        out.push_str("-----------------------------------------------------------------------------------------\n");

        let mut func_list: Vec<&FunctionProfile> = self.functions.values().collect();
        func_list.sort_by(|a, b| b.total_duration.cmp(&a.total_duration));

        let total_micros = self.total_runtime.as_micros().max(1) as f64;

        for fp in func_list {
            let func_micros = fp.total_duration.as_micros() as f64;
            let pct = (func_micros / total_micros) * 100.0;
            let hot_str = if self.is_hot(&fp.name) {
                "🔥 HOT"
            } else {
                "  -"
            };

            out.push_str(&format!(
                "{:<24} {:<12} {:<16.1} {:<9.1}% {:<12} {:<8}\n",
                fp.name, fp.call_count, func_micros, pct, fp.allocation_count, hot_str
            ));
        }

        out.push_str("=========================================================================================\n");
        out
    }

    pub fn to_json(&self) -> String {
        let mut funcs_json = Vec::new();
        for (name, fp) in &self.functions {
            funcs_json.push(format!(
                r#"    "{}": {{ "calls": {}, "time_us": {}, "allocs": {}, "is_hot": {} }}"#,
                name,
                fp.call_count,
                fp.total_duration.as_micros(),
                fp.allocation_count,
                self.is_hot(name)
            ));
        }

        format!(
            r#"{{
  "total_runtime_us": {},
  "total_allocations": {},
  "total_calls": {},
  "hardware": {{
    "os": "{}",
    "arch": "{}",
    "num_cpus": {}
  }},
  "functions": {{
{}
  }}
}}
"#,
            self.total_runtime.as_micros(),
            self.total_allocations,
            self.total_calls,
            self.hardware.os,
            self.hardware.arch,
            self.hardware.num_cpus,
            funcs_json.join(",\n")
        )
    }
}

pub struct RuntimeProfileCollector {
    pub enabled: bool,
    start_time: Option<Instant>,
    function_calls: HashMap<String, u64>,
    function_times: HashMap<String, Duration>,
    function_allocs: HashMap<String, u64>,
    total_allocations: u64,
    call_stacks: HashMap<ThreadId, Vec<(String, Instant)>>,
}

impl Default for RuntimeProfileCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl RuntimeProfileCollector {
    pub fn new() -> Self {
        Self {
            enabled: false,
            start_time: None,
            function_calls: HashMap::new(),
            function_times: HashMap::new(),
            function_allocs: HashMap::new(),
            total_allocations: 0,
            call_stacks: HashMap::new(),
        }
    }
}

#[derive(Clone)]
pub struct SharedProfileCollector(pub Arc<Mutex<RuntimeProfileCollector>>);

impl Default for SharedProfileCollector {
    fn default() -> Self {
        Self::new()
    }
}

impl SharedProfileCollector {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(RuntimeProfileCollector::new())))
    }

    pub fn start(&self) {
        if let Ok(mut c) = self.0.lock() {
            c.enabled = true;
            c.start_time = Some(Instant::now());
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.0.lock().map(|c| c.enabled).unwrap_or(false)
    }

    pub fn record_call_enter(&self, name: &str) -> bool {
        if let Ok(mut c) = self.0.lock() {
            if !c.enabled {
                return false;
            }
            *c.function_calls.entry(name.to_string()).or_insert(0) += 1;
            c.call_stacks
                .entry(std::thread::current().id())
                .or_default()
                .push((name.to_string(), Instant::now()));
            return true;
        }
        false
    }

    pub fn record_call_exit(&self, name: &str) {
        if let Ok(mut c) = self.0.lock() {
            if !c.enabled {
                return;
            }
            let thread_id = std::thread::current().id();
            let (duration, empty) = if let Some(stack) = c.call_stacks.get_mut(&thread_id) {
                let duration = stack.pop().and_then(|(stack_name, enter_time)| {
                    (stack_name == name).then(|| enter_time.elapsed())
                });
                (duration, stack.is_empty())
            } else {
                (None, false)
            };
            if let Some(duration) = duration {
                *c.function_times
                    .entry(name.to_string())
                    .or_insert(Duration::ZERO) += duration;
            }
            if empty {
                c.call_stacks.remove(&thread_id);
            }
        }
    }

    pub(crate) fn scoped_call<'a>(&self, name: &'a str) -> ProfileCallGuard<'a> {
        let profiler = self.record_call_enter(name).then(|| self.clone());
        ProfileCallGuard { profiler, name }
    }

    pub fn record_alloc(&self, _class_name: &str) {
        if let Ok(mut c) = self.0.lock() {
            if !c.enabled {
                return;
            }
            c.total_allocations += 1;
            let current_func = c
                .call_stacks
                .get(&std::thread::current().id())
                .and_then(|stack| stack.last())
                .map(|(function, _)| function.clone());
            if let Some(func) = current_func {
                *c.function_allocs.entry(func).or_insert(0) += 1;
            }
        }
    }

    pub fn finish(&self) -> RuntimeProfileData {
        let c = self.0.lock().unwrap();
        let total_runtime = c.start_time.map(|t| t.elapsed()).unwrap_or(Duration::ZERO);
        let mut functions = HashMap::new();
        let mut total_calls = 0;

        for (name, &calls) in &c.function_calls {
            total_calls += calls;
            let total_duration = c
                .function_times
                .get(name)
                .cloned()
                .unwrap_or(Duration::ZERO);
            let allocation_count = c.function_allocs.get(name).cloned().unwrap_or(0);
            functions.insert(
                name.clone(),
                FunctionProfile {
                    name: name.clone(),
                    call_count: calls,
                    total_duration,
                    allocation_count,
                },
            );
        }

        RuntimeProfileData {
            total_runtime,
            total_allocations: c.total_allocations,
            total_calls,
            functions,
            hardware: HardwareProfile::detect(),
        }
    }
}

pub(crate) struct ProfileCallGuard<'a> {
    profiler: Option<SharedProfileCollector>,
    name: &'a str,
}

impl Drop for ProfileCallGuard<'_> {
    fn drop(&mut self) {
        if let Some(profiler) = &self.profiler {
            profiler.record_call_exit(self.name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::thread;

    fn sample_lock_profile() -> RuntimeProfileData {
        let mut functions = HashMap::new();
        functions.insert(
            "calculate".to_string(),
            FunctionProfile {
                name: "calculate".to_string(),
                call_count: 500,
                total_duration: Duration::from_micros(80),
                allocation_count: 0,
            },
        );
        RuntimeProfileData {
            total_runtime: Duration::from_micros(100),
            total_allocations: 0,
            total_calls: 500,
            functions,
            hardware: HardwareProfile {
                os: "macos".to_string(),
                arch: "arm64".to_string(),
                num_cpus: 8,
            },
        }
    }

    #[test]
    fn test_profile_synlock_roundtrip() {
        let mut functions = HashMap::new();
        functions.insert(
            "calculate".to_string(),
            FunctionProfile {
                name: "calculate".to_string(),
                call_count: 500,
                total_duration: Duration::from_micros(1250),
                allocation_count: 0,
            },
        );
        functions.insert(
            "add".to_string(),
            FunctionProfile {
                name: "add".to_string(),
                call_count: 20,
                total_duration: Duration::from_micros(50),
                allocation_count: 0,
            },
        );

        let data = RuntimeProfileData {
            total_runtime: Duration::from_micros(1500),
            total_allocations: 0,
            total_calls: 520,
            functions,
            hardware: HardwareProfile {
                os: "macos".to_string(),
                arch: "arm64".to_string(),
                num_cpus: 8,
            },
        };

        let synlock = data.to_synlock();
        assert!(synlock.contains("\"version\": \"1.1\""));
        assert!(synlock.contains("\"integrity_hash\":"));
        assert!(synlock.contains("\"calculate\":"));
        assert!(synlock.contains("\"is_hot\": true"));

        let parsed = RuntimeProfileData::from_synlock(&synlock).expect("failed to parse synlock");
        assert_eq!(parsed.version, "1.1");
        assert_eq!(parsed.target_arch, "arm64");
        assert_eq!(parsed.functions.len(), 2);
        assert_eq!(parsed.functions["calculate"].call_count, 500);
        assert!(parsed.functions["calculate"].is_hot);
        assert_eq!(parsed.functions["add"].call_count, 20);
        assert!(!parsed.functions["add"].is_hot);
    }

    #[test]
    fn synlock_rejects_mutations_to_integrity_bound_fields() {
        let serialized = sample_lock_profile().to_synlock();
        let lock_hash_start = serialized
            .find("\"integrity_hash\": \"")
            .expect("serialized lock should contain integrity hash")
            + "\"integrity_hash\": \"".len();
        let mut bad_hash = serialized.clone();
        let replacement = if &serialized[lock_hash_start..lock_hash_start + 1] == "0" {
            "1"
        } else {
            "0"
        };
        bad_hash.replace_range(lock_hash_start..lock_hash_start + 1, replacement);

        let mutations = [
            serialized.replace("\"version\": \"1.1\"", "\"version\": \"1.2\""),
            serialized.replace(
                "\"hardware_arch\": \"arm64\"",
                "\"hardware_arch\": \"x86_64\"",
            ),
            serialized.replace("\"calls\": 500", "\"calls\": 501"),
            serialized.replace("\"is_hot\": true", "\"is_hot\": false"),
            serialized.replace("\"weight_pct\": 80.0", "\"weight_pct\": 81.0"),
            serialized.replace("\"calculate\":", "\"recalculate\":"),
            bad_hash,
        ];
        for mutated in mutations {
            assert!(
                RuntimeProfileData::from_synlock(&mutated).is_none(),
                "mutated profile should be rejected: {mutated}"
            );
        }
    }

    #[test]
    fn profile_lockfile_checks_build_target_architecture() {
        let serialized = sample_lock_profile().to_synlock();
        let lock = RuntimeProfileData::from_synlock(&serialized).expect("valid profile parses");
        assert!(lock.matches_target_triple("aarch64-apple-darwin"));
        assert!(lock.matches_target_triple("arm64-apple-darwin"));
        assert!(!lock.matches_target_triple("x86_64-unknown-linux-gnu"));
    }

    #[test]
    fn concurrent_profile_frames_are_scoped_to_their_worker_thread() {
        let profiler = SharedProfileCollector::new();
        profiler.start();

        let (alpha_entered_tx, alpha_entered_rx) = mpsc::channel();
        let (alpha_exit_tx, alpha_exit_rx) = mpsc::channel();
        let (alpha_done_tx, alpha_done_rx) = mpsc::channel();
        let (beta_entered_tx, beta_entered_rx) = mpsc::channel();
        let alpha_profiler = profiler.clone();
        let beta_profiler = profiler.clone();

        let alpha = thread::spawn(move || {
            alpha_profiler.record_call_enter("alpha");
            alpha_profiler.record_alloc("AlphaObject");
            alpha_entered_tx.send(()).unwrap();
            alpha_exit_rx.recv_timeout(Duration::from_secs(1)).unwrap();
            thread::sleep(Duration::from_millis(1));
            alpha_profiler.record_call_exit("alpha");
            alpha_done_tx.send(()).unwrap();
        });

        let beta = thread::spawn(move || {
            alpha_entered_rx
                .recv_timeout(Duration::from_secs(1))
                .unwrap();
            beta_profiler.record_call_enter("beta");
            beta_profiler.record_alloc("BetaObject");
            beta_entered_tx.send(()).unwrap();
            alpha_done_rx.recv_timeout(Duration::from_secs(1)).unwrap();
            thread::sleep(Duration::from_millis(1));
            beta_profiler.record_call_exit("beta");
        });

        beta_entered_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap();
        alpha_exit_tx.send(()).unwrap();
        alpha.join().unwrap();
        beta.join().unwrap();

        let profile = profiler.finish();
        assert_eq!(profile.total_calls, 2);
        assert_eq!(profile.total_allocations, 2);
        assert_eq!(profile.functions["alpha"].call_count, 1);
        assert_eq!(profile.functions["alpha"].allocation_count, 1);
        assert!(!profile.functions["alpha"].total_duration.is_zero());
        assert_eq!(profile.functions["beta"].call_count, 1);
        assert_eq!(profile.functions["beta"].allocation_count, 1);
        assert!(!profile.functions["beta"].total_duration.is_zero());
    }

    #[test]
    fn profile_call_guard_cleans_up_frames_during_unwind() {
        let profiler = SharedProfileCollector::new();
        profiler.start();

        let panic_profiler = profiler.clone();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _call = panic_profiler.scoped_call("panicking");
            panic_profiler.record_alloc("PanickingObject");
            panic!("exercise profile frame cleanup");
        }));
        assert!(result.is_err());

        {
            let _call = profiler.scoped_call("after_panic");
            profiler.record_alloc("AfterPanicObject");
        }

        let profile = profiler.finish();
        assert_eq!(profile.total_calls, 2);
        assert_eq!(profile.total_allocations, 2);
        assert_eq!(profile.functions["panicking"].call_count, 1);
        assert_eq!(profile.functions["panicking"].allocation_count, 1);
        assert!(!profile.functions["panicking"].total_duration.is_zero());
        assert_eq!(profile.functions["after_panic"].call_count, 1);
        assert_eq!(profile.functions["after_panic"].allocation_count, 1);
        assert!(!profile.functions["after_panic"].total_duration.is_zero());
    }
}
