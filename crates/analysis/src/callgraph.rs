use std::collections::{HashMap, HashSet};
use syntra_sir::ir::{Op, SirModule};

#[derive(Debug, Clone)]
pub struct CallNode {
    pub name: String,
    pub callees: HashSet<String>,
    pub callers: HashSet<String>,
    pub is_leaf: bool,
    pub is_recursive: bool,
}

#[derive(Debug, Clone)]
pub struct CallGraph {
    pub nodes: HashMap<String, CallNode>,
    pub entry_points: Vec<String>,
}

impl CallGraph {
    pub fn build(module: &SirModule) -> Self {
        let mut nodes: HashMap<String, CallNode> = HashMap::new();

        // 1. Initialize nodes for all functions
        for func in &module.functions {
            nodes.insert(
                func.name.clone(),
                CallNode {
                    name: func.name.clone(),
                    callees: HashSet::new(),
                    callers: HashSet::new(),
                    is_leaf: true,
                    is_recursive: false,
                },
            );
        }

        // 2. Discover edges from instructions
        for func in &module.functions {
            let mut callees = HashSet::new();

            for block in &func.blocks {
                for inst in &block.instructions {
                    match &inst.op {
                        Op::Call { func_name, .. } => {
                            callees.insert(func_name.clone());
                        }
                        Op::FuncAddr { func_name } => {
                            callees.insert(func_name.clone());
                        }
                        Op::NewObject { class_name, .. } => {
                            callees.insert(format!("{class_name}_new"));
                        }
                        _ => {}
                    }
                }
            }

            for callee in &callees {
                if callee == &func.name {
                    if let Some(node) = nodes.get_mut(&func.name) {
                        node.is_recursive = true;
                    }
                }
                if let Some(callee_node) = nodes.get_mut(callee) {
                    callee_node.callers.insert(func.name.clone());
                }
            }

            if let Some(node) = nodes.get_mut(&func.name) {
                node.is_leaf = callees.is_empty();
                node.callees = callees;
            }
        }

        // 3. Detect mutual recursion via Tarjan's Strongly Connected Components (SCC)
        struct TarjanState {
            index_counter: usize,
            stack: Vec<String>,
            on_stack: HashSet<String>,
            indices: HashMap<String, usize>,
            lowlink: HashMap<String, usize>,
            sccs: Vec<Vec<String>>,
        }

        fn strongconnect(v: &str, nodes: &HashMap<String, CallNode>, state: &mut TarjanState) {
            let idx = state.index_counter;
            state.index_counter += 1;
            state.indices.insert(v.to_string(), idx);
            state.lowlink.insert(v.to_string(), idx);
            state.stack.push(v.to_string());
            state.on_stack.insert(v.to_string());

            if let Some(node) = nodes.get(v) {
                for w in &node.callees {
                    if !nodes.contains_key(w) {
                        continue;
                    }
                    if !state.indices.contains_key(w) {
                        strongconnect(w, nodes, state);
                        let lw = state.lowlink[w];
                        let lv = state.lowlink[v];
                        if lw < lv {
                            state.lowlink.insert(v.to_string(), lw);
                        }
                    } else if state.on_stack.contains(w) {
                        let iw = state.indices[w];
                        let lv = state.lowlink[v];
                        if iw < lv {
                            state.lowlink.insert(v.to_string(), iw);
                        }
                    }
                }
            }

            if state.lowlink[v] == state.indices[v] {
                let mut component = Vec::new();
                while let Some(w) = state.stack.pop() {
                    state.on_stack.remove(&w);
                    let done = w == v;
                    component.push(w);
                    if done {
                        break;
                    }
                }
                state.sccs.push(component);
            }
        }

        let mut tarjan = TarjanState {
            index_counter: 0,
            stack: Vec::new(),
            on_stack: HashSet::new(),
            indices: HashMap::new(),
            lowlink: HashMap::new(),
            sccs: Vec::new(),
        };

        let all_names: Vec<String> = nodes.keys().cloned().collect();
        for name in &all_names {
            if !tarjan.indices.contains_key(name) {
                strongconnect(name, &nodes, &mut tarjan);
            }
        }
        for scc in tarjan.sccs {
            if scc.len() > 1 {
                for member in scc {
                    if let Some(node) = nodes.get_mut(&member) {
                        node.is_recursive = true;
                    }
                }
            }
        }

        let mut entry_points = Vec::new();
        for (name, node) in &nodes {
            if name == "main" || node.callers.is_empty() {
                entry_points.push(name.clone());
            }
        }
        entry_points.sort();

        Self {
            nodes,
            entry_points,
        }
    }

    pub fn is_reachable(&self, from: &str, to: &str) -> bool {
        if from == to {
            return true;
        }
        let mut visited = HashSet::new();
        let mut queue = vec![from.to_string()];

        while let Some(current) = queue.pop() {
            if current == to {
                return true;
            }
            if visited.insert(current.clone()) {
                if let Some(node) = self.nodes.get(&current) {
                    for callee in &node.callees {
                        if !visited.contains(callee) {
                            queue.push(callee.clone());
                        }
                    }
                }
            }
        }

        false
    }
}
