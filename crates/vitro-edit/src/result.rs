use std::fmt::Write as _;

use vitro_check::diagnostic::json_escape;
use vitro_check::{Diagnostic, Fix, Severity};

/// Structured outcome of an AST-backed semantic edit operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditResult {
    pub ok: bool,
    pub applied: bool,
    pub file: String,
    pub operation: String,
    pub formatted_source: Option<String>,
    pub diagnostics: Vec<Diagnostic>,
    pub error: Option<String>,
}

impl EditResult {
    pub fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Error)
            .count()
    }

    pub fn warning_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|d| d.severity == Severity::Warning)
            .count()
    }

    pub fn to_human(&self) -> String {
        let mut out = String::new();
        if !self.applied {
            let reason = self.error.as_deref().unwrap_or("unknown error");
            let _ = write!(
                out,
                "error[edit]: `{}` failed on {}: {}",
                self.operation, self.file, reason
            );
            for d in &self.diagnostics {
                out.push('\n');
                write_diagnostic_human(&mut out, d);
            }
            return out;
        }

        if self.diagnostics.is_empty() {
            let _ = write!(
                out,
                "OK: applied `{}` on {} (0 errors, 0 warnings)",
                self.operation, self.file
            );
            return out;
        }

        for d in &self.diagnostics {
            write_diagnostic_human(&mut out, d);
            out.push('\n');
        }
        let _ = write!(
            out,
            "Applied `{}` on {}: {} error(s), {} warning(s)",
            self.operation,
            self.file,
            self.error_count(),
            self.warning_count()
        );
        out
    }

    pub fn to_json(&self) -> String {
        self.to_json_with_options(true)
    }

    pub fn to_json_compact(&self) -> String {
        self.to_json_with_options(false)
    }

    pub fn to_json_with_options(&self, include_source: bool) -> String {
        let mut out = String::from("{\n");
        out.push_str("  \"schema_version\": \"0.1\",\n");
        let _ = writeln!(out, "  \"ok\": {},", self.ok);
        let _ = writeln!(out, "  \"applied\": {},", self.applied);
        let _ = writeln!(out, "  \"file\": \"{}\",", json_escape(&self.file));
        let _ = writeln!(out, "  \"operation\": \"{}\",", json_escape(&self.operation));
        let _ = writeln!(out, "  \"error_count\": {},", self.error_count());
        let _ = writeln!(out, "  \"warning_count\": {},", self.warning_count());
        if include_source {
            match &self.formatted_source {
                Some(src) => {
                    let _ = writeln!(out, "  \"formatted_source\": \"{}\",", json_escape(src));
                }
                None => out.push_str("  \"formatted_source\": null,\n"),
            }
        }
        out.push_str("  \"diagnostics\": [");
        if !self.diagnostics.is_empty() {
            out.push('\n');
            for (idx, d) in self.diagnostics.iter().enumerate() {
                out.push_str("    {\n");
                let _ = writeln!(out, "      \"code\": \"{}\",", json_escape(d.code));
                let _ = writeln!(out, "      \"severity\": \"{}\",", d.severity.as_str());
                let _ = writeln!(out, "      \"file\": \"{}\",", json_escape(&d.file));
                let _ = writeln!(
                    out,
                    "      \"span\": {{\"start\": {}, \"end\": {}, \"line\": {}, \"col\": {}, \"end_line\": {}, \"end_col\": {}}},",
                    d.span.start,
                    d.span.end,
                    d.span.line,
                    d.span.col,
                    d.span.end_line,
                    d.span.end_col
                );
                let _ = writeln!(out, "      \"message\": \"{}\",", json_escape(&d.message));
                match &d.hint {
                    Some(h) => {
                        let _ = writeln!(out, "      \"hint\": \"{}\",", json_escape(h));
                    }
                    None => out.push_str("      \"hint\": null,\n"),
                }
                match &d.fix {
                    Some(Fix::AddEffect { target_fn, effect }) => {
                        let _ = writeln!(
                            out,
                            "      \"fix\": {{\"kind\": \"add_effect\", \"target_fn\": \"{}\", \"effect\": \"{}\"}}",
                            json_escape(target_fn),
                            json_escape(effect)
                        );
                    }
                    None => out.push_str("      \"fix\": null\n"),
                }
                if idx + 1 < self.diagnostics.len() {
                    out.push_str("    },\n");
                } else {
                    out.push_str("    }\n");
                }
            }
            out.push_str("  ],\n");
        } else {
            out.push_str("],\n");
        }
        match &self.error {
            Some(err) => {
                let _ = writeln!(out, "  \"error\": \"{}\"", json_escape(err));
            }
            None => out.push_str("  \"error\": null\n"),
        }
        out.push('}');
        out
    }
}

fn write_diagnostic_human(out: &mut String, d: &Diagnostic) {
    let _ = write!(
        out,
        "{}[{}]: {} ({}:{}:{})",
        d.severity.as_str(),
        d.code,
        d.message,
        d.file,
        d.span.line,
        d.span.col
    );
    if let Some(hint) = &d.hint {
        let _ = write!(out, "\n  hint: {hint}");
    }
    if let Some(fix) = &d.fix {
        match fix {
            Fix::AddEffect { target_fn, effect } => {
                let _ = write!(
                    out,
                    "\n  fix: add `{effect}` to `effects [...]` of `{target_fn}`"
                );
            }
        }
    }
}
