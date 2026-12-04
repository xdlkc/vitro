use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Instant;

use crate::json::{JsonValue, value_to_json};
use crate::value::{LogEntry, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FnProfileEntry {
    pub module: String,
    pub name: String,
    pub calls: u64,
    pub total_ns: u64,
    pub self_ns: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProfileReport {
    pub file: String,
    pub module_name: String,
    pub return_value: Value,
    pub total_ns: u64,
    pub entries: Vec<FnProfileEntry>,
    pub folded_stacks: BTreeMap<String, u64>,
    pub stdout: Vec<String>,
    pub logs: Vec<LogEntry>,
}

impl ProfileReport {
    pub fn to_flamegraph(&self) -> String {
        let mut out = String::new();
        for (stack, ns) in &self.folded_stacks {
            let _ = writeln!(out, "{stack} {}", (*ns).max(1));
        }
        out
    }

    pub fn to_human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "Profile for `{}` (module `{}`), total {:.3} ms:",
            self.file,
            self.module_name,
            self.total_ns as f64 / 1_000_000.0
        );
        let _ = writeln!(
            out,
            "{:<32} {:>8} {:>12} {:>12}",
            "Function", "Calls", "Self (ms)", "Total (ms)"
        );
        for e in &self.entries {
            let label = if e.module.is_empty() {
                e.name.clone()
            } else {
                format!("{}::{}", e.module, e.name)
            };
            let _ = writeln!(
                out,
                "{:<32} {:>8} {:>12.3} {:>12.3}",
                label,
                e.calls,
                e.self_ns as f64 / 1_000_000.0,
                e.total_ns as f64 / 1_000_000.0
            );
        }
        let _ = write!(out, "=> {}", self.return_value);
        out
    }

    pub fn to_json(&self) -> String {
        let mut obj = BTreeMap::new();
        obj.insert("schema_version".into(), JsonValue::String("0.1".into()));
        obj.insert("ok".into(), JsonValue::Bool(true));
        obj.insert("file".into(), JsonValue::String(self.file.clone()));
        obj.insert("module".into(), JsonValue::String(self.module_name.clone()));
        obj.insert("total_ns".into(), JsonValue::Int(self.total_ns as i64));
        obj.insert("return_value".into(), value_to_json(&self.return_value));
        obj.insert(
            "return_display".into(),
            JsonValue::String(self.return_value.to_string()),
        );
        let entries_json = self
            .entries
            .iter()
            .map(|e| {
                let mut m = BTreeMap::new();
                m.insert("module".into(), JsonValue::String(e.module.clone()));
                m.insert("name".into(), JsonValue::String(e.name.clone()));
                m.insert("calls".into(), JsonValue::Int(e.calls as i64));
                m.insert("total_ns".into(), JsonValue::Int(e.total_ns as i64));
                m.insert("self_ns".into(), JsonValue::Int(e.self_ns as i64));
                JsonValue::Object(m)
            })
            .collect();
        obj.insert("entries".into(), JsonValue::Array(entries_json));
        let mut folded_obj = BTreeMap::new();
        for (stack, ns) in &self.folded_stacks {
            folded_obj.insert(stack.clone(), JsonValue::Int(*ns as i64));
        }
        obj.insert("folded_stacks".into(), JsonValue::Object(folded_obj));
        JsonValue::Object(obj).to_pretty_string()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ActiveFrame {
    pub module: String,
    pub name: String,
    pub start: Instant,
    pub child_ns: u64,
}

#[derive(Debug, Default)]
pub(crate) struct ProfileCollector {
    pub entries: BTreeMap<(String, String), FnProfileEntry>,
    pub folded_stacks: BTreeMap<String, u64>,
}

impl ProfileCollector {
    pub fn record_exit(
        &mut self,
        frame: &ActiveFrame,
        stack_prefix: &[ActiveFrame],
        elapsed_ns: u64,
        self_ns: u64,
    ) {
        let is_recursive = stack_prefix
            .iter()
            .any(|f| f.module == frame.module && f.name == frame.name);
        let key = (frame.module.clone(), frame.name.clone());
        let entry = self.entries.entry(key).or_insert_with(|| FnProfileEntry {
            module: frame.module.clone(),
            name: frame.name.clone(),
            calls: 0,
            total_ns: 0,
            self_ns: 0,
        });
        entry.calls += 1;
        if !is_recursive {
            entry.total_ns = entry.total_ns.saturating_add(elapsed_ns);
        }
        entry.self_ns = entry.self_ns.saturating_add(self_ns);

        let mut stack_str = String::new();
        for f in stack_prefix {
            if !stack_str.is_empty() {
                stack_str.push(';');
            }
            push_frame_label(&mut stack_str, f);
        }
        if !stack_str.is_empty() {
            stack_str.push(';');
        }
        push_frame_label(&mut stack_str, frame);
        let slot = self.folded_stacks.entry(stack_str).or_insert(0);
        *slot = slot.saturating_add(self_ns);
    }

    pub fn into_sorted_entries_and_stacks(self) -> (Vec<FnProfileEntry>, BTreeMap<String, u64>) {
        let mut entries: Vec<FnProfileEntry> = self.entries.into_values().collect();
        entries.sort_by(|a, b| {
            b.self_ns
                .cmp(&a.self_ns)
                .then_with(|| b.total_ns.cmp(&a.total_ns))
                .then_with(|| a.module.cmp(&b.module))
                .then_with(|| a.name.cmp(&b.name))
        });
        (entries, self.folded_stacks)
    }
}

fn push_frame_label(out: &mut String, frame: &ActiveFrame) {
    if frame.module.is_empty() {
        out.push_str(&frame.name);
    } else {
        out.push_str(&frame.module);
        out.push_str("::");
        out.push_str(&frame.name);
    }
}
