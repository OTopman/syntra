//! Deterministic backtracking SemVer 2.0 dependency graph resolver.
//!
//! Resolves arbitrarily deep transitive dependency graphs from sparse registry
//! `index.json` metadata before downloading archives:
//! - Diamond constraint intersection (`^1.0` + `^1.2` -> highest matching `1.2.x`)
//! - Backtracking when a newer candidate pulls in an incompatible transitive requirement
//! - Explicit dependency cycle detection (`a -> b -> a`)
//! - Lockfile pin preservation during `syn install` and selective unlocking during `syn update`
//! - Actionable conflict-chain diagnostics when constraints are unsatisfiable

use crate::package::RegistryDepSpec;
use crate::registry::{PackageIndex, PackageVersionIndexEntry, SemVer, VersionReq};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct ResolvedPackage {
    pub name: String,
    pub version: String,
    pub archive_file: String,
    pub archive_sha256: String,
    pub tree_sha256: String,
    pub signer_public_key: String,
    pub dependencies: Vec<RegistryDepSpec>,
}

#[derive(Debug, Clone)]
pub struct ResolvedGraph {
    /// Packages sorted in topological dependency-first order (leaves first, direct deps last).
    pub packages: Vec<ResolvedPackage>,
    /// Direct root dependency names -> resolved version.
    pub root_edges: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default)]
pub struct ResolveOptions {
    /// Existing lockfile pins (`name -> exact_version`). Preserved when still compatible
    /// unless unlocked by `update_all` or `update_packages`.
    pub locked_versions: HashMap<String, String>,
    /// When true (`syn update` with no args), ignore all existing lockfile pins.
    pub update_all: bool,
    /// Specific packages unlocked for upgrade (`syn update <pkg>`).
    pub update_packages: HashSet<String>,
}

#[derive(Debug, Clone)]
struct Constraint {
    requester: String,
    raw_req: String,
    parsed: VersionReq,
}

struct SolverState<'a, F>
where
    F: FnMut(&str) -> Result<PackageIndex, String>,
{
    fetch_index: &'a mut F,
    index_cache: HashMap<String, PackageIndex>,
    options: &'a ResolveOptions,
    /// Active chosen version per package name during DFS backtracking.
    chosen: BTreeMap<String, PackageVersionIndexEntry>,
    /// Active constraints per package name (`pkg -> list of (requester, VersionReq)`).
    constraints: BTreeMap<String, Vec<Constraint>>,
    /// Best human-readable conflict explanation collected if all branches backtrack.
    last_conflict: Option<String>,
    /// Step budget to prevent exponential blowup on adversarial graphs.
    steps: usize,
}

const MAX_SOLVER_STEPS: usize = 20_000;

impl<'a, F> SolverState<'a, F>
where
    F: FnMut(&str) -> Result<PackageIndex, String>,
{
    fn get_index(&mut self, pkg_name: &str) -> Result<PackageIndex, String> {
        if let Some(cached) = self.index_cache.get(pkg_name) {
            return Ok(cached.clone());
        }
        let idx = (self.fetch_index)(pkg_name)?;
        self.index_cache.insert(pkg_name.to_string(), idx.clone());
        Ok(idx)
    }

    fn candidate_entries(
        &self,
        pkg_name: &str,
        index: &PackageIndex,
        reqs: &[Constraint],
    ) -> Vec<PackageVersionIndexEntry> {
        let any_exact = reqs.iter().any(|c| c.parsed.is_exact());
        let mut matching: Vec<(Option<SemVer>, PackageVersionIndexEntry)> = Vec::new();
        for entry in &index.versions {
            if entry.yanked && !any_exact {
                continue;
            }
            if reqs
                .iter()
                .all(|c| c.parsed.matches_str(entry.version.as_str()))
            {
                matching.push((SemVer::parse(&entry.version).ok(), entry.clone()));
            }
        }

        // Sort descending by SemVer (highest matching first).
        matching.sort_by(|(sa, ea), (sb, eb)| match (sa, sb) {
            (Some(a), Some(b)) => b.cmp(a),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => eb.version.cmp(&ea.version),
        });

        let mut ordered: Vec<PackageVersionIndexEntry> =
            matching.into_iter().map(|(_, e)| e).collect();

        // Preserve existing lockfile pin first if compatible and not unlocked for update.
        let keep_pin = !self.options.update_all && !self.options.update_packages.contains(pkg_name);
        if keep_pin {
            if let Some(pinned) = self.options.locked_versions.get(pkg_name) {
                if let Some(pos) = ordered.iter().position(|e| &e.version == pinned) {
                    let pin_entry = ordered.remove(pos);
                    ordered.insert(0, pin_entry);
                }
            }
        }

        ordered
    }

    fn describe_conflict(pkg_name: &str, reqs: &[Constraint], available: &[String]) -> String {
        let mut lines = vec![format!(
            "Dependency version conflict for package '{pkg_name}':"
        )];
        for c in reqs {
            lines.push(format!("  • {} requires '{}'", c.requester, c.raw_req));
        }
        if available.is_empty() {
            lines.push("  No published versions found in registry.".to_string());
        } else {
            lines.push(format!(
                "  Available non-yanked versions: {}",
                available.join(", ")
            ));
        }
        lines.join("\n")
    }

    fn solve(&mut self) -> Result<bool, String> {
        self.steps += 1;
        if self.steps > MAX_SOLVER_STEPS {
            return Err(
                "Dependency solver exceeded maximum backtracking steps (20000); simplify version constraints."
                    .to_string(),
            );
        }

        // 1. Validate that every already-chosen package still satisfies all current constraints.
        for (pkg_name, entry) in &self.chosen {
            if let Some(reqs) = self.constraints.get(pkg_name) {
                for c in reqs {
                    if !c.parsed.matches_str(&entry.version) {
                        self.last_conflict = Some(format!(
                            "Dependency version conflict for package '{pkg_name}':\n  • selected version '{}' does not satisfy '{}' required by {}",
                            entry.version, c.raw_req, c.requester
                        ));
                        return Ok(false);
                    }
                }
            }
        }

        // 2. Pick the next constrained-but-unchosen package (most constrained first for fast pruning).
        let next_pkg = self
            .constraints
            .iter()
            .filter(|(name, _)| !self.chosen.contains_key(*name))
            .max_by(|(na, ca), (nb, cb)| ca.len().cmp(&cb.len()).then_with(|| nb.cmp(na)))
            .map(|(name, _)| name.clone());

        let Some(pkg_name) = next_pkg else {
            // Every constrained package has a consistent version; now verify acyclicity!
            self.check_cycles()?;
            return Ok(true);
        };

        let index = self.get_index(&pkg_name)?;
        let reqs = self.constraints.get(&pkg_name).cloned().unwrap_or_default();
        let candidates = self.candidate_entries(&pkg_name, &index, &reqs);

        if candidates.is_empty() {
            let avail: Vec<String> = index
                .versions
                .iter()
                .filter(|v| !v.yanked)
                .map(|v| v.version.clone())
                .collect();
            self.last_conflict = Some(Self::describe_conflict(&pkg_name, &reqs, &avail));
            return Ok(false);
        }

        for cand in candidates {
            // Check immediately for direct self-cycle
            if cand.dependencies.iter().any(|d| d.name == pkg_name) {
                return Err(format!(
                    "Dependency cycle detected: {pkg_name}@{} -> {pkg_name}",
                    cand.version
                ));
            }

            // Parse transitive constraints for this candidate
            let mut added_constraints: Vec<(String, Constraint)> = Vec::new();
            let requester = format!("{pkg_name}@{}", cand.version);
            let mut parse_ok = true;
            for dep in &cand.dependencies {
                match VersionReq::parse(&dep.version_req) {
                    Ok(parsed) => {
                        added_constraints.push((
                            dep.name.clone(),
                            Constraint {
                                requester: requester.clone(),
                                raw_req: dep.version_req.clone(),
                                parsed,
                            },
                        ));
                    }
                    Err(e) => {
                        self.last_conflict = Some(format!(
                            "Invalid dependency version requirement '{}' in {} for '{}': {e}",
                            dep.version_req, requester, dep.name
                        ));
                        parse_ok = false;
                        break;
                    }
                }
            }
            if !parse_ok {
                continue;
            }

            // Push choice and transitive constraints
            self.chosen.insert(pkg_name.clone(), cand);
            for (dep_name, constraint) in &added_constraints {
                self.constraints
                    .entry(dep_name.clone())
                    .or_default()
                    .push(constraint.clone());
            }

            // Quick early cycle check on already-chosen subgraph
            if let Err(cycle_err) = self.check_cycles() {
                // Undo and record conflict in case another version breaks the cycle.
                for (dep_name, _) in &added_constraints {
                    if let Some(list) = self.constraints.get_mut(dep_name) {
                        list.pop();
                        if list.is_empty() {
                            self.constraints.remove(dep_name);
                        }
                    }
                }
                self.chosen.remove(&pkg_name);
                self.last_conflict = Some(cycle_err);
                continue;
            }

            if self.solve()? {
                return Ok(true);
            }

            // Backtrack: remove added constraints and choice
            for (dep_name, _) in &added_constraints {
                if let Some(list) = self.constraints.get_mut(dep_name) {
                    list.pop();
                    if list.is_empty() {
                        self.constraints.remove(dep_name);
                    }
                }
            }
            self.chosen.remove(&pkg_name);
        }

        Ok(false)
    }

    fn check_cycles(&self) -> Result<(), String> {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Color {
            Visiting,
            Visited,
        }
        fn dfs(
            node: &str,
            chosen: &BTreeMap<String, PackageVersionIndexEntry>,
            colors: &mut HashMap<String, Color>,
            stack: &mut Vec<String>,
        ) -> Result<(), String> {
            colors.insert(node.to_string(), Color::Visiting);
            stack.push(node.to_string());
            if let Some(entry) = chosen.get(node) {
                for dep in &entry.dependencies {
                    if !chosen.contains_key(&dep.name) {
                        continue;
                    }
                    match colors.get(&dep.name).copied() {
                        Some(Color::Visiting) => {
                            let start = stack.iter().position(|n| n == &dep.name).unwrap_or(0);
                            let mut chain = stack[start..].to_vec();
                            chain.push(dep.name.clone());
                            return Err(format!(
                                "Dependency cycle detected: {}",
                                chain.join(" -> ")
                            ));
                        }
                        Some(Color::Visited) => {}
                        None => dfs(&dep.name, chosen, colors, stack)?,
                    }
                }
            }
            stack.pop();
            colors.insert(node.to_string(), Color::Visited);
            Ok(())
        }

        let mut colors = HashMap::new();
        let mut stack = Vec::new();
        for name in self.chosen.keys() {
            if !colors.contains_key(name) {
                dfs(name, &self.chosen, &mut colors, &mut stack)?;
            }
        }
        Ok(())
    }

    fn into_resolved_graph(self, root_dep_names: &[String]) -> ResolvedGraph {
        // Topological sort: leaves first, dependents after.
        let mut visited = BTreeSet::new();
        let mut order = Vec::new();

        fn topo(
            name: &str,
            chosen: &BTreeMap<String, PackageVersionIndexEntry>,
            visited: &mut BTreeSet<String>,
            order: &mut Vec<String>,
        ) {
            if !visited.insert(name.to_string()) {
                return;
            }
            if let Some(entry) = chosen.get(name) {
                let mut dep_names: Vec<&str> =
                    entry.dependencies.iter().map(|d| d.name.as_str()).collect();
                dep_names.sort_unstable();
                for dep in dep_names {
                    if chosen.contains_key(dep) {
                        topo(dep, chosen, visited, order);
                    }
                }
            }
            order.push(name.to_string());
        }

        for name in self.chosen.keys() {
            topo(name, &self.chosen, &mut visited, &mut order);
        }

        let packages = order
            .into_iter()
            .filter_map(|name| {
                self.chosen.get(&name).map(|e| ResolvedPackage {
                    name,
                    version: e.version.clone(),
                    archive_file: e.archive_file.clone(),
                    archive_sha256: e.archive_sha256.clone(),
                    tree_sha256: e.tree_sha256.clone(),
                    signer_public_key: e.signer_public_key.clone(),
                    dependencies: e.dependencies.clone(),
                })
            })
            .collect();

        let root_edges = root_dep_names
            .iter()
            .filter_map(|name| {
                self.chosen
                    .get(name)
                    .map(|e| (name.clone(), e.version.clone()))
            })
            .collect();

        ResolvedGraph {
            packages,
            root_edges,
        }
    }
}

/// Resolves all direct and transitive registry dependencies using backtracking SemVer
/// constraint satisfaction.
pub fn resolve_dependency_graph<F>(
    root_name: &str,
    root_deps: &[RegistryDepSpec],
    options: &ResolveOptions,
    mut fetch_index: F,
) -> Result<ResolvedGraph, String>
where
    F: FnMut(&str) -> Result<PackageIndex, String>,
{
    let mut constraints: BTreeMap<String, Vec<Constraint>> = BTreeMap::new();
    let mut root_dep_names = Vec::new();
    for dep in root_deps {
        let parsed = VersionReq::parse(&dep.version_req).map_err(|e| {
            format!(
                "Invalid version requirement '{}' for dependency '{}': {e}",
                dep.version_req, dep.name
            )
        })?;
        root_dep_names.push(dep.name.clone());
        constraints
            .entry(dep.name.clone())
            .or_default()
            .push(Constraint {
                requester: format!("root package '{root_name}'"),
                raw_req: dep.version_req.clone(),
                parsed,
            });
    }

    let mut state = SolverState {
        fetch_index: &mut fetch_index,
        index_cache: HashMap::new(),
        options,
        chosen: BTreeMap::new(),
        constraints,
        last_conflict: None,
        steps: 0,
    };

    let solved = state.solve()?;
    if !solved {
        return Err(state.last_conflict.unwrap_or_else(|| {
            "Could not find a mutually compatible set of dependency versions.".to_string()
        }));
    }

    Ok(state.into_resolved_graph(&root_dep_names))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_entry(ver: &str, deps: &[(&str, &str)]) -> PackageVersionIndexEntry {
        PackageVersionIndexEntry {
            version: ver.to_string(),
            yanked: false,
            archive_file: format!("pkg-{ver}.synpkg"),
            archive_sha256: "a".repeat(64),
            tree_sha256: "b".repeat(64),
            signer_public_key: "c".repeat(64),
            published_at_ms: 0,
            dependencies: deps
                .iter()
                .map(|(n, r)| RegistryDepSpec {
                    name: (*n).to_string(),
                    version_req: (*r).to_string(),
                })
                .collect(),
        }
    }

    fn mk_index(name: &str, versions: Vec<PackageVersionIndexEntry>) -> PackageIndex {
        PackageIndex {
            format_version: 2,
            name: name.to_string(),
            description: String::new(),
            versions,
            advisories: Vec::new(),
        }
    }

    #[test]
    fn solves_diamond_and_backtracks_when_newest_conflicts() {
        let mut reg: HashMap<String, PackageIndex> = HashMap::new();
        // @org/a 1.1.0 requires shared ^2.0 (conflicts with @org/b), 1.0.0 requires shared ^1.0
        reg.insert(
            "@org/a".to_string(),
            mk_index(
                "@org/a",
                vec![
                    mk_entry("1.0.0", &[("shared", "^1.0.0")]),
                    mk_entry("1.1.0", &[("shared", "^2.0.0")]),
                ],
            ),
        );
        reg.insert(
            "@org/b".to_string(),
            mk_index("@org/b", vec![mk_entry("1.0.0", &[("shared", "^1.2.0")])]),
        );
        reg.insert(
            "shared".to_string(),
            mk_index(
                "shared",
                vec![
                    mk_entry("1.0.0", &[]),
                    mk_entry("1.2.0", &[]),
                    mk_entry("1.2.4", &[]),
                    mk_entry("2.0.0", &[]),
                ],
            ),
        );

        let graph = resolve_dependency_graph(
            "app",
            &[
                RegistryDepSpec {
                    name: "@org/a".to_string(),
                    version_req: "^1.0.0".to_string(),
                },
                RegistryDepSpec {
                    name: "@org/b".to_string(),
                    version_req: "^1.0.0".to_string(),
                },
            ],
            &ResolveOptions::default(),
            |name| {
                reg.get(name)
                    .cloned()
                    .ok_or_else(|| format!("missing {name}"))
            },
        )
        .expect("backtracking solver must pick @org/a@1.0.0 + shared@1.2.4");

        let by_name: HashMap<String, String> = graph
            .packages
            .iter()
            .map(|p| (p.name.clone(), p.version.clone()))
            .collect();
        assert_eq!(by_name.get("@org/a").map(String::as_str), Some("1.0.0"));
        assert_eq!(by_name.get("@org/b").map(String::as_str), Some("1.0.0"));
        assert_eq!(by_name.get("shared").map(String::as_str), Some("1.2.4"));
        // Topological order: shared before @org/a and @org/b
        let pos_shared = graph
            .packages
            .iter()
            .position(|p| p.name == "shared")
            .unwrap();
        let pos_a = graph
            .packages
            .iter()
            .position(|p| p.name == "@org/a")
            .unwrap();
        assert!(pos_shared < pos_a);
    }

    #[test]
    fn detects_dependency_cycles_and_unsatisfiable_conflicts() {
        let mut cyc: HashMap<String, PackageIndex> = HashMap::new();
        cyc.insert(
            "alpha".to_string(),
            mk_index("alpha", vec![mk_entry("1.0.0", &[("beta", "^1.0.0")])]),
        );
        cyc.insert(
            "beta".to_string(),
            mk_index("beta", vec![mk_entry("1.0.0", &[("alpha", "^1.0.0")])]),
        );
        let err = resolve_dependency_graph(
            "app",
            &[RegistryDepSpec {
                name: "alpha".to_string(),
                version_req: "^1.0.0".to_string(),
            }],
            &ResolveOptions::default(),
            |name| {
                cyc.get(name)
                    .cloned()
                    .ok_or_else(|| format!("missing {name}"))
            },
        )
        .unwrap_err();
        assert!(
            err.contains("Dependency cycle detected"),
            "expected cycle diagnostic, got: {err}"
        );

        let mut bad: HashMap<String, PackageIndex> = HashMap::new();
        bad.insert(
            "p1".to_string(),
            mk_index("p1", vec![mk_entry("1.0.0", &[("core", "^1.0.0")])]),
        );
        bad.insert(
            "p2".to_string(),
            mk_index("p2", vec![mk_entry("1.0.0", &[("core", "^2.0.0")])]),
        );
        bad.insert(
            "core".to_string(),
            mk_index("core", vec![mk_entry("1.0.0", &[]), mk_entry("2.0.0", &[])]),
        );
        let conflict = resolve_dependency_graph(
            "app",
            &[
                RegistryDepSpec {
                    name: "p1".to_string(),
                    version_req: "^1.0.0".to_string(),
                },
                RegistryDepSpec {
                    name: "p2".to_string(),
                    version_req: "^1.0.0".to_string(),
                },
            ],
            &ResolveOptions::default(),
            |name| {
                bad.get(name)
                    .cloned()
                    .ok_or_else(|| format!("missing {name}"))
            },
        )
        .unwrap_err();
        assert!(
            conflict.contains("Dependency version conflict for package 'core'"),
            "expected conflict chain for core, got: {conflict}"
        );
    }

    #[test]
    fn preserves_lockfile_pins_until_explicit_update() {
        let mut reg: HashMap<String, PackageIndex> = HashMap::new();
        reg.insert(
            "util".to_string(),
            mk_index("util", vec![mk_entry("1.0.0", &[]), mk_entry("1.3.0", &[])]),
        );
        let mut opts = ResolveOptions::default();
        opts.locked_versions
            .insert("util".to_string(), "1.0.0".to_string());

        let pinned = resolve_dependency_graph(
            "app",
            &[RegistryDepSpec {
                name: "util".to_string(),
                version_req: "^1.0.0".to_string(),
            }],
            &opts,
            |name| {
                reg.get(name)
                    .cloned()
                    .ok_or_else(|| format!("missing {name}"))
            },
        )
        .unwrap();
        assert_eq!(pinned.packages[0].version, "1.0.0");

        opts.update_packages.insert("util".to_string());
        let updated = resolve_dependency_graph(
            "app",
            &[RegistryDepSpec {
                name: "util".to_string(),
                version_req: "^1.0.0".to_string(),
            }],
            &opts,
            |name| {
                reg.get(name)
                    .cloned()
                    .ok_or_else(|| format!("missing {name}"))
            },
        )
        .unwrap();
        assert_eq!(updated.packages[0].version, "1.3.0");
    }
}
