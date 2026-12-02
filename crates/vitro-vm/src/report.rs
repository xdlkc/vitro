use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::error::{RuntimeError, RuntimeErrorKind};
use crate::json::{JsonValue, json_escape, json_to_value, parse_json, value_to_json};
use crate::value::{LogEntry, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct CapabilityTraceEvent {
    pub seq: usize,
    pub capability: String,
    pub method: String,
    pub args: Vec<Value>,
    pub result: Value,
}

impl CapabilityTraceEvent {
    pub fn to_json_value(&self) -> JsonValue {
        let mut obj = BTreeMap::new();
        obj.insert("seq".into(), JsonValue::Int(self.seq as i64));
        obj.insert("capability".into(), JsonValue::String(self.capability.clone()));
        obj.insert("method".into(), JsonValue::String(self.method.clone()));
        obj.insert(
            "args".into(),
            JsonValue::Array(self.args.iter().map(value_to_json).collect()),
        );
        obj.insert("result".into(), value_to_json(&self.result));
        JsonValue::Object(obj)
    }

    pub fn from_json_value(json: &JsonValue) -> Result<Self, RuntimeError> {
        let seq = json
            .get("seq")
            .and_then(JsonValue::as_i64)
            .ok_or_else(|| RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing event seq"))?
            as usize;
        let capability = json
            .get("capability")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing event capability")
            })?
            .to_string();
        let method = json
            .get("method")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing event method")
            })?
            .to_string();
        let args_json = json
            .get("args")
            .and_then(JsonValue::as_array)
            .ok_or_else(|| RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing event args"))?;
        let mut args = Vec::with_capacity(args_json.len());
        for a in args_json {
            args.push(json_to_value(a)?);
        }
        let result = json_to_value(json.get("result").ok_or_else(|| {
            RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing event result")
        })?)?;
        Ok(Self {
            seq,
            capability,
            method,
            args,
            result,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TraceDocument {
    pub file: String,
    pub module_name: String,
    pub target_kind: String,
    pub target_name: String,
    pub args: Vec<Value>,
    pub passed: bool,
    pub return_value: Option<Value>,
    pub error: Option<String>,
    pub stdout: Vec<String>,
    pub logs: Vec<LogEntry>,
    pub events: Vec<CapabilityTraceEvent>,
}

impl TraceDocument {
    pub fn to_json(&self) -> String {
        let mut obj = BTreeMap::new();
        obj.insert("schema_version".into(), JsonValue::String("0.1".into()));
        obj.insert("file".into(), JsonValue::String(self.file.clone()));
        obj.insert("module".into(), JsonValue::String(self.module_name.clone()));
        obj.insert(
            "target_kind".into(),
            JsonValue::String(self.target_kind.clone()),
        );
        obj.insert(
            "target_name".into(),
            JsonValue::String(self.target_name.clone()),
        );
        obj.insert(
            "args".into(),
            JsonValue::Array(self.args.iter().map(value_to_json).collect()),
        );
        obj.insert("passed".into(), JsonValue::Bool(self.passed));
        let mut outcome = BTreeMap::new();
        if let Some(val) = &self.return_value {
            outcome.insert("status".into(), JsonValue::String("ok".into()));
            outcome.insert("value".into(), value_to_json(val));
        } else {
            outcome.insert("status".into(), JsonValue::String("err".into()));
            outcome.insert(
                "error".into(),
                JsonValue::String(self.error.clone().unwrap_or_default()),
            );
        }
        obj.insert("outcome".into(), JsonValue::Object(outcome));
        obj.insert(
            "stdout".into(),
            JsonValue::Array(self.stdout.iter().cloned().map(JsonValue::String).collect()),
        );
        obj.insert(
            "logs".into(),
            JsonValue::Array(
                self.logs
                    .iter()
                    .map(|l| {
                        let mut m = BTreeMap::new();
                        m.insert("level".into(), JsonValue::String(l.level.clone()));
                        m.insert("event".into(), JsonValue::String(l.event.clone()));
                        m.insert("detail".into(), JsonValue::String(l.detail.clone()));
                        JsonValue::Object(m)
                    })
                    .collect(),
            ),
        );
        obj.insert(
            "events".into(),
            JsonValue::Array(
                self.events
                    .iter()
                    .map(CapabilityTraceEvent::to_json_value)
                    .collect(),
            ),
        );
        JsonValue::Object(obj).to_pretty_string()
    }

    pub fn from_json(input: &str) -> Result<Self, RuntimeError> {
        let root = parse_json(input)?;
        let file = root
            .get("file")
            .and_then(JsonValue::as_str)
            .unwrap_or("<unknown>")
            .to_string();
        let module_name = root
            .get("module")
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_string();
        let target_kind = root
            .get("target_kind")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing `target_kind`")
            })?
            .to_string();
        let target_name = root
            .get("target_name")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing `target_name`")
            })?
            .to_string();
        let args_arr = root
            .get("args")
            .and_then(JsonValue::as_array)
            .map(|s| s.to_vec())
            .unwrap_or_default();
        let mut args = Vec::with_capacity(args_arr.len());
        for a in &args_arr {
            args.push(json_to_value(a)?);
        }
        let passed = root
            .get("passed")
            .and_then(JsonValue::as_bool)
            .ok_or_else(|| RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing `passed`"))?;

        let outcome = root.get("outcome").ok_or_else(|| {
            RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing `outcome`")
        })?;
        let status = outcome
            .get("status")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing `outcome.status`")
            })?;
        let (return_value, error) = match status {
            "ok" => {
                let val_json = outcome.get("value").ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing `outcome.value`")
                })?;
                (Some(json_to_value(val_json)?), None)
            }
            "err" => {
                let msg = outcome
                    .get("error")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .to_string();
                (None, Some(msg))
            }
            other => {
                return Err(RuntimeError::new(
                    RuntimeErrorKind::InvalidTrace,
                    format!("unknown outcome status `{other}`"),
                ));
            }
        };

        let stdout = root
            .get("stdout")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(JsonValue::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();

        let logs = root
            .get("logs")
            .and_then(JsonValue::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|item| {
                        Some(LogEntry {
                            level: item.get("level")?.as_str()?.to_string(),
                            event: item.get("event")?.as_str()?.to_string(),
                            detail: item.get("detail")?.as_str()?.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let events_json = root
            .get("events")
            .and_then(JsonValue::as_array)
            .ok_or_else(|| RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing `events`"))?;
        let mut events = Vec::with_capacity(events_json.len());
        for ev in events_json {
            events.push(CapabilityTraceEvent::from_json_value(ev)?);
        }

        Ok(Self {
            file,
            module_name,
            target_kind,
            target_name,
            args,
            passed,
            return_value,
            error,
            stdout,
            logs,
            events,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RunReport {
    pub file: String,
    pub module_name: String,
    pub return_value: Value,
    pub stdout: Vec<String>,
    pub logs: Vec<LogEntry>,
    pub trace: Vec<CapabilityTraceEvent>,
}

impl RunReport {
    pub fn to_trace_json(&self) -> String {
        TraceDocument {
            file: self.file.clone(),
            module_name: self.module_name.clone(),
            target_kind: "fn".into(),
            target_name: "main".into(),
            args: Vec::new(),
            passed: true,
            return_value: Some(self.return_value.clone()),
            error: None,
            stdout: self.stdout.clone(),
            logs: self.logs.clone(),
            events: self.trace.clone(),
        }
        .to_json()
    }

    pub fn to_human(&self) -> String {
        let mut out = String::new();
        for line in &self.stdout {
            let _ = writeln!(out, "{line}");
        }
        for log in &self.logs {
            let _ = writeln!(out, "[{}] {}: {}", log.level, log.event, log.detail);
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
        obj.insert("return_value".into(), value_to_json(&self.return_value));
        obj.insert(
            "return_display".into(),
            JsonValue::String(self.return_value.to_string()),
        );
        obj.insert(
            "stdout".into(),
            JsonValue::Array(self.stdout.iter().cloned().map(JsonValue::String).collect()),
        );
        obj.insert(
            "logs".into(),
            JsonValue::Array(
                self.logs
                    .iter()
                    .map(|l| {
                        let mut m = BTreeMap::new();
                        m.insert("level".into(), JsonValue::String(l.level.clone()));
                        m.insert("event".into(), JsonValue::String(l.event.clone()));
                        m.insert("detail".into(), JsonValue::String(l.detail.clone()));
                        JsonValue::Object(m)
                    })
                    .collect(),
            ),
        );
        obj.insert(
            "trace_events".into(),
            JsonValue::Int(self.trace.len() as i64),
        );
        JsonValue::Object(obj).to_pretty_string()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestKind {
    UnitTest,
    PropertyTest,
}

impl TestKind {
    pub fn as_str(self) -> &'static str {
        match self {
            TestKind::UnitTest => "unit",
            TestKind::PropertyTest => "property",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TestCaseResult {
    pub name: String,
    pub kind: TestKind,
    pub passed: bool,
    pub iterations: usize,
    pub stdout: Vec<String>,
    pub logs: Vec<LogEntry>,
    pub error: Option<String>,
    pub counterexample: Option<String>,
    pub trace: Vec<CapabilityTraceEvent>,
    pub trace_json: Option<String>,
    pub trace_file: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TestReport {
    pub file: String,
    pub module_name: String,
    pub results: Vec<TestCaseResult>,
}

impl TestReport {
    pub fn passed_count(&self) -> usize {
        self.results.iter().filter(|r| r.passed).count()
    }

    pub fn failed_count(&self) -> usize {
        self.results.iter().filter(|r| !r.passed).count()
    }

    pub fn all_passed(&self) -> bool {
        self.results.iter().all(|r| r.passed)
    }

    pub fn to_human(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "Test report for {} ({}):", self.file, self.module_name);
        for res in &self.results {
            let status = if res.passed { "PASS" } else { "FAIL" };
            let _ = writeln!(
                out,
                "  [{status}] ({}, {} iter) {}",
                res.kind.as_str(),
                res.iterations,
                res.name
            );
            if let Some(ce) = &res.counterexample {
                let _ = writeln!(out, "    counterexample: {ce}");
            }
            if let Some(err) = &res.error {
                let _ = writeln!(out, "    error: {err}");
            }
            if let Some(path) = &res.trace_file {
                let _ = writeln!(out, "    trace: {path}");
            }
        }
        let _ = write!(
            out,
            "Summary: {} passed, {} failed, {} total",
            self.passed_count(),
            self.failed_count(),
            self.results.len()
        );
        out
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{\n");
        out.push_str("  \"schema_version\": \"0.1\",\n");
        let _ = writeln!(out, "  \"ok\": {},", self.all_passed());
        let _ = writeln!(out, "  \"file\": \"{}\",", json_escape(&self.file));
        let _ = writeln!(out, "  \"module\": \"{}\",", json_escape(&self.module_name));
        let _ = writeln!(out, "  \"passed\": {},", self.passed_count());
        let _ = writeln!(out, "  \"failed\": {},", self.failed_count());
        let _ = writeln!(out, "  \"total\": {},", self.results.len());
        out.push_str("  \"results\": [");
        if !self.results.is_empty() {
            out.push('\n');
            for (idx, r) in self.results.iter().enumerate() {
                out.push_str("    {\n");
                let _ = writeln!(out, "      \"name\": \"{}\",", json_escape(&r.name));
                let _ = writeln!(out, "      \"kind\": \"{}\",", r.kind.as_str());
                let _ = writeln!(out, "      \"passed\": {},", r.passed);
                let _ = writeln!(out, "      \"iterations\": {},", r.iterations);
                match &r.error {
                    Some(e) => {
                        let _ = writeln!(out, "      \"error\": \"{}\",", json_escape(e));
                    }
                    None => out.push_str("      \"error\": null,\n"),
                }
                match &r.counterexample {
                    Some(c) => {
                        let _ = writeln!(out, "      \"counterexample\": \"{}\",", json_escape(c));
                    }
                    None => out.push_str("      \"counterexample\": null,\n"),
                }
                let _ = writeln!(out, "      \"trace_events\": {},", r.trace.len());
                match &r.trace_file {
                    Some(f) => {
                        let _ = writeln!(out, "      \"trace_file\": \"{}\",", json_escape(f));
                    }
                    None => out.push_str("      \"trace_file\": null,\n"),
                }
                match &r.trace_json {
                    Some(tj) => {
                        let _ = writeln!(out, "      \"trace_json\": \"{}\"", json_escape(tj));
                    }
                    None => out.push_str("      \"trace_json\": null\n"),
                }
                if idx + 1 < self.results.len() {
                    out.push_str("    },\n");
                } else {
                    out.push_str("    }\n");
                }
            }
            out.push_str("  ]\n");
        } else {
            out.push_str("]\n");
        }
        out.push('}');
        out
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ReplayReport {
    pub target_kind: String,
    pub target_name: String,
    pub matched: bool,
    pub recorded_passed: bool,
    pub replayed_passed: bool,
    pub events_replayed: usize,
    pub recorded_outcome: String,
    pub replayed_outcome: String,
    pub stdout: Vec<String>,
    pub logs: Vec<LogEntry>,
    pub mismatch_reason: Option<String>,
}

impl ReplayReport {
    pub fn to_human(&self) -> String {
        let mut out = String::new();
        let status = if self.matched { "MATCH" } else { "MISMATCH" };
        let _ = writeln!(
            out,
            "Replay [{status}] {} `{}` ({} capability event(s))",
            self.target_kind, self.target_name, self.events_replayed
        );
        let _ = writeln!(
            out,
            "  recorded: passed={}, outcome={}",
            self.recorded_passed, self.recorded_outcome
        );
        let _ = write!(
            out,
            "  replayed: passed={}, outcome={}",
            self.replayed_passed, self.replayed_outcome
        );
        if let Some(reason) = &self.mismatch_reason {
            let _ = write!(out, "\n  reason: {reason}");
        }
        out
    }

    pub fn to_json(&self) -> String {
        let mut obj = BTreeMap::new();
        obj.insert("schema_version".into(), JsonValue::String("0.1".into()));
        obj.insert("matched".into(), JsonValue::Bool(self.matched));
        obj.insert(
            "target_kind".into(),
            JsonValue::String(self.target_kind.clone()),
        );
        obj.insert(
            "target_name".into(),
            JsonValue::String(self.target_name.clone()),
        );
        obj.insert(
            "recorded_passed".into(),
            JsonValue::Bool(self.recorded_passed),
        );
        obj.insert(
            "replayed_passed".into(),
            JsonValue::Bool(self.replayed_passed),
        );
        obj.insert(
            "events_replayed".into(),
            JsonValue::Int(self.events_replayed as i64),
        );
        obj.insert(
            "recorded_outcome".into(),
            JsonValue::String(self.recorded_outcome.clone()),
        );
        obj.insert(
            "replayed_outcome".into(),
            JsonValue::String(self.replayed_outcome.clone()),
        );
        obj.insert(
            "stdout".into(),
            JsonValue::Array(self.stdout.iter().cloned().map(JsonValue::String).collect()),
        );
        obj.insert(
            "mismatch_reason".into(),
            self.mismatch_reason
                .as_ref()
                .map(|r| JsonValue::String(r.clone()))
                .unwrap_or(JsonValue::Null),
        );
        JsonValue::Object(obj).to_pretty_string()
    }
}

pub fn sanitize_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_underscore = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_underscore = false;
        } else if !prev_underscore {
            out.push('_');
            prev_underscore = true;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "unnamed".to_string()
    } else {
        trimmed.to_string()
    }
}
