use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fmt::Write as _;

use crate::checker::check_loaded_program_with_audit;
use crate::diagnostic::json_escape;
use crate::project::LoadedProgram;

pub const PRIVILEGED_EFFECTS: &[&str] = &[
    "ffi.unsafe",
    "net.tcp",
    "net.http",
    "fs.write",
    "db.write",
    "sys.signal",
];

/// Returns `true` for privileged capability effects audited by `audit_program_effects`.
/// Non-privileged effects such as `sys.random`, `sys.info`, `fs.read`, `async.io`, and
/// `obs.trace` are still recorded in `direct_effects` and `transitive_effects`.
pub fn is_privileged_effect(effect: &str) -> bool {
    PRIVILEGED_EFFECTS.contains(&effect)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditCallEdge {
    pub module: String,
    pub function: String,
    pub effects: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    pub module: String,
    pub file: String,
    pub function: String,
    pub line: usize,
    pub declared_effects: Vec<String>,
    pub direct_effects: Vec<String>,
    pub transitive_effects: Vec<String>,
    pub privileged_effects: Vec<String>,
    pub direct_calls: Vec<AuditCallEdge>,
    pub transitive_calls: Vec<AuditCallEdge>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditReport {
    pub modules_audited: usize,
    pub functions_audited: usize,
    pub privileged_effects: Vec<String>,
    pub entries: Vec<AuditEntry>,
}

impl AuditReport {
    pub fn is_clean(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn to_human(&self) -> String {
        if self.entries.is_empty() {
            return format!(
                "OK: audited {} module(s), {} function(s), 0 functions touching privileged effects",
                self.modules_audited, self.functions_audited
            );
        }

        let mut out = String::new();
        let _ = writeln!(
            out,
            "Audit: {} function(s) touching privileged effects across {} module(s) ({} function(s) audited):",
            self.entries.len(),
            self.modules_audited,
            self.functions_audited
        );
        for entry in &self.entries {
            let mod_prefix = if entry.module.is_empty() {
                String::new()
            } else {
                format!("{}::", entry.module)
            };
            let _ = writeln!(
                out,
                "  {}{} ({}:{})",
                mod_prefix, entry.function, entry.file, entry.line
            );
            let _ = writeln!(out, "    privileged: {}", entry.privileged_effects.join(", "));
            if !entry.declared_effects.is_empty() {
                let _ = writeln!(out, "    declared: {}", entry.declared_effects.join(", "));
            }
            if !entry.direct_effects.is_empty() {
                let _ = writeln!(out, "    direct: {}", entry.direct_effects.join(", "));
            }
            if !entry.direct_calls.is_empty() {
                let calls: Vec<String> = entry
                    .direct_calls
                    .iter()
                    .map(format_call_edge)
                    .collect();
                let _ = writeln!(out, "    direct_calls: {}", calls.join(", "));
            }
            if !entry.transitive_calls.is_empty() {
                let calls: Vec<String> = entry
                    .transitive_calls
                    .iter()
                    .map(format_call_edge)
                    .collect();
                let _ = writeln!(out, "    transitive_calls: {}", calls.join(", "));
            }
        }
        out.trim_end().to_string()
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{\n");
        out.push_str("  \"schema_version\": \"0.1\",\n");
        let _ = writeln!(out, "  \"modules_audited\": {},", self.modules_audited);
        let _ = writeln!(out, "  \"functions_audited\": {},", self.functions_audited);
        let _ = writeln!(out, "  \"privileged_count\": {},", self.entries.len());
        let _ = writeln!(
            out,
            "  \"privileged_effects\": [{}],",
            format_json_str_list(&self.privileged_effects)
        );
        out.push_str("  \"entries\": [");
        if self.entries.is_empty() {
            out.push_str("]\n");
        } else {
            out.push('\n');
            for (idx, entry) in self.entries.iter().enumerate() {
                out.push_str("    {\n");
                let _ = writeln!(out, "      \"module\": \"{}\",", json_escape(&entry.module));
                let _ = writeln!(out, "      \"file\": \"{}\",", json_escape(&entry.file));
                let _ = writeln!(
                    out,
                    "      \"function\": \"{}\",",
                    json_escape(&entry.function)
                );
                let _ = writeln!(out, "      \"line\": {},", entry.line);
                let _ = writeln!(
                    out,
                    "      \"declared_effects\": [{}],",
                    format_json_str_list(&entry.declared_effects)
                );
                let _ = writeln!(
                    out,
                    "      \"direct_effects\": [{}],",
                    format_json_str_list(&entry.direct_effects)
                );
                let _ = writeln!(
                    out,
                    "      \"transitive_effects\": [{}],",
                    format_json_str_list(&entry.transitive_effects)
                );
                let _ = writeln!(
                    out,
                    "      \"privileged_effects\": [{}],",
                    format_json_str_list(&entry.privileged_effects)
                );
                let _ = writeln!(
                    out,
                    "      \"direct_calls\": [{}],",
                    format_json_edges(&entry.direct_calls)
                );
                let _ = writeln!(
                    out,
                    "      \"transitive_calls\": [{}]",
                    format_json_edges(&entry.transitive_calls)
                );
                if idx + 1 < self.entries.len() {
                    out.push_str("    },\n");
                } else {
                    out.push_str("    }\n");
                }
            }
            out.push_str("  ]\n");
        }
        out.push('}');
        out
    }
}

/// Audits every function and impl method in `program`, returning those that directly
/// or transitively touch privileged effects (`ffi.unsafe`, `net.tcp`, `net.http`,
/// `fs.write`, `db.write`, `sys.signal`).
pub fn audit_program_effects(program: &LoadedProgram) -> AuditReport {
    let (_check_report, raw_audits) = check_loaded_program_with_audit(program);
    let n = raw_audits.len();

    let mut key_to_idx: HashMap<(usize, String), usize> = HashMap::with_capacity(n);
    for (idx, item) in raw_audits.iter().enumerate() {
        key_to_idx.insert((item.mod_idx, item.function.clone()), idx);
    }

    let mut callee_indices: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut transitive: Vec<BTreeSet<String>> = Vec::with_capacity(n);
    for (idx, item) in raw_audits.iter().enumerate() {
        let mut effs = BTreeSet::new();
        effs.extend(item.declared_effects.iter().cloned());
        effs.extend(item.direct_effects.iter().cloned());
        transitive.push(effs);

        let mut targets = Vec::new();
        for callee in &item.direct_callees {
            if let Some(&target_idx) = key_to_idx.get(callee) {
                targets.push(target_idx);
            }
        }
        callee_indices[idx] = targets;
    }

    loop {
        let mut changed = false;
        for idx in 0..n {
            for &callee_idx in &callee_indices[idx] {
                if callee_idx == idx {
                    continue;
                }
                let callee_effs: Vec<String> = transitive[callee_idx].iter().cloned().collect();
                for eff in callee_effs {
                    if transitive[idx].insert(eff) {
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }

    let priv_by_idx: Vec<Vec<String>> = transitive
        .iter()
        .map(|set| {
            set.iter()
                .filter(|eff| is_privileged_effect(eff))
                .cloned()
                .collect()
        })
        .collect();

    let mut all_privileged = BTreeSet::new();
    let mut entries = Vec::new();

    for idx in 0..n {
        if priv_by_idx[idx].is_empty() {
            continue;
        }
        for eff in &priv_by_idx[idx] {
            all_privileged.insert(eff.clone());
        }

        let item = &raw_audits[idx];

        let mut direct_calls = Vec::new();
        for &callee_idx in &callee_indices[idx] {
            if !priv_by_idx[callee_idx].is_empty() {
                let target = &raw_audits[callee_idx];
                direct_calls.push(AuditCallEdge {
                    module: target.module_name.clone(),
                    function: target.function.clone(),
                    effects: priv_by_idx[callee_idx].clone(),
                });
            }
        }
        direct_calls.sort_by(|a, b| a.module.cmp(&b.module).then(a.function.cmp(&b.function)));

        let mut visited = HashSet::new();
        visited.insert(idx);
        let mut queue = VecDeque::new();
        for &callee_idx in &callee_indices[idx] {
            if visited.insert(callee_idx) {
                queue.push_back(callee_idx);
            }
        }
        let mut transitive_calls = Vec::new();
        while let Some(curr) = queue.pop_front() {
            if !priv_by_idx[curr].is_empty() {
                let target = &raw_audits[curr];
                transitive_calls.push(AuditCallEdge {
                    module: target.module_name.clone(),
                    function: target.function.clone(),
                    effects: priv_by_idx[curr].clone(),
                });
            }
            for &next in &callee_indices[curr] {
                if visited.insert(next) {
                    queue.push_back(next);
                }
            }
        }
        transitive_calls.sort_by(|a, b| a.module.cmp(&b.module).then(a.function.cmp(&b.function)));

        entries.push(AuditEntry {
            module: item.module_name.clone(),
            file: item.file.clone(),
            function: item.function.clone(),
            line: item.line,
            declared_effects: item.declared_effects.iter().cloned().collect(),
            direct_effects: item.direct_effects.iter().cloned().collect(),
            transitive_effects: transitive[idx].iter().cloned().collect(),
            privileged_effects: priv_by_idx[idx].clone(),
            direct_calls,
            transitive_calls,
        });
    }

    AuditReport {
        modules_audited: program.modules.len(),
        functions_audited: n,
        privileged_effects: all_privileged.into_iter().collect(),
        entries,
    }
}

fn format_call_edge(edge: &AuditCallEdge) -> String {
    let prefix = if edge.module.is_empty() {
        String::new()
    } else {
        format!("{}::", edge.module)
    };
    format!("{}{} [{}]", prefix, edge.function, edge.effects.join(", "))
}

fn format_json_str_list(items: &[String]) -> String {
    items
        .iter()
        .map(|s| format!("\"{}\"", json_escape(s)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_json_edges(edges: &[AuditCallEdge]) -> String {
    edges
        .iter()
        .map(|e| {
            format!(
                "{{\"module\": \"{}\", \"function\": \"{}\", \"effects\": [{}]}}",
                json_escape(&e.module),
                json_escape(&e.function),
                format_json_str_list(&e.effects)
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}
