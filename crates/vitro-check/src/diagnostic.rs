use std::fmt::Write as _;
use vitro_syntax::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fix {
    AddEffect { target_fn: String, effect: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: &'static str,
    pub severity: Severity,
    pub file: String,
    pub span: Span,
    pub message: String,
    pub hint: Option<String>,
    pub fix: Option<Fix>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckReport {
    pub files_checked: usize,
    pub diagnostics: Vec<Diagnostic>,
}

impl CheckReport {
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

    pub fn is_ok(&self) -> bool {
        self.error_count() == 0
    }

    pub fn to_human(&self) -> String {
        if self.diagnostics.is_empty() {
            return format!(
                "OK: checked {} file(s), 0 errors, 0 warnings",
                self.files_checked
            );
        }

        let mut out = String::new();
        for d in &self.diagnostics {
            let _ = writeln!(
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
                let _ = writeln!(out, "  hint: {hint}");
            }
            if let Some(fix) = &d.fix {
                match fix {
                    Fix::AddEffect { target_fn, effect } => {
                        let _ = writeln!(
                            out,
                            "  fix: add `{effect}` to `effects [...]` of `{target_fn}`"
                        );
                    }
                }
            }
        }
        let _ = write!(
            out,
            "Checked {} file(s): {} error(s), {} warning(s)",
            self.files_checked,
            self.error_count(),
            self.warning_count()
        );
        out
    }

    pub fn to_json(&self) -> String {
        let mut out = String::from("{\n");
        out.push_str("  \"schema_version\": \"0.1\",\n");
        let _ = writeln!(out, "  \"ok\": {},", self.is_ok());
        let _ = writeln!(out, "  \"files_checked\": {},", self.files_checked);
        let _ = writeln!(out, "  \"error_count\": {},", self.error_count());
        let _ = writeln!(out, "  \"warning_count\": {},", self.warning_count());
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
                    d.span.start, d.span.end, d.span.line, d.span.col, d.span.end_line, d.span.end_col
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
            out.push_str("  ]\n");
        } else {
            out.push_str("]\n");
        }
        out.push('}');
        out
    }
}

pub fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}
