use std::fs;
use std::path::Path;

use vitro_syntax::Span;

use crate::diagnostic::{CheckReport, Diagnostic, Fix, Severity};
use crate::project::{LoadedProgram, check_program, sha256_hex};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedCheckReport {
    pub report: CheckReport,
    pub cache_hit: bool,
    pub digest: String,
}

/// Checks `program`, reusing cached diagnostics stored under `cache_dir` when
/// module sources, dependency metadata, and `vitro.toml` match by SHA-256 digest.
pub fn check_program_cached(program: &LoadedProgram, cache_dir: &Path) -> CachedCheckReport {
    let digest = compute_program_check_digest(program);
    let cache_file = cache_dir.join(format!("check-{digest}.cache"));

    if let Ok(raw) = fs::read(&cache_file)
        && let Some(report) = decode_cached_report(&raw, &digest)
    {
        return CachedCheckReport {
            report,
            cache_hit: true,
            digest,
        };
    }

    let report = check_program(program);
    let encoded = encode_cached_report(&digest, &report);
    if fs::create_dir_all(cache_dir).is_ok() {
        let _ = fs::write(&cache_file, encoded);
    }

    CachedCheckReport {
        report,
        cache_hit: false,
        digest,
    }
}

fn compute_program_check_digest(program: &LoadedProgram) -> String {
    fn push_bytes(payload: &mut Vec<u8>, tag: &[u8], bytes: &[u8]) {
        payload.extend_from_slice(tag);
        payload.push(0);
        payload.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
        payload.push(0);
        payload.extend_from_slice(bytes);
        payload.push(0);
    }

    fn push_u64(payload: &mut Vec<u8>, val: u64) {
        payload.extend_from_slice(&val.to_be_bytes());
    }

    let mut payload = Vec::new();
    push_bytes(&mut payload, b"magic", b"vitro-check-cache-v1");
    push_bytes(&mut payload, b"pkg_ver", env!("CARGO_PKG_VERSION").as_bytes());

    match &program.manifest {
        Some(m) => {
            push_bytes(&mut payload, b"manifest_present", b"1");
            push_bytes(&mut payload, b"manifest_toml", m.to_toml().as_bytes());
        }
        None => push_bytes(&mut payload, b"manifest_present", b"0"),
    }

    let raw_toml_path = program.root_dir.join("vitro.toml");
    if let Ok(raw_toml) = fs::read(&raw_toml_path) {
        push_bytes(&mut payload, b"raw_vitro_toml", &raw_toml);
    } else {
        push_bytes(&mut payload, b"raw_vitro_toml", b"");
    }

    push_bytes(
        &mut payload,
        b"entry_module",
        program.entry_module.join("::").as_bytes(),
    );

    push_u64(&mut payload, program.modules.len() as u64);
    for lm in &program.modules {
        push_bytes(&mut payload, b"mod_file", lm.file.as_bytes());
        push_bytes(&mut payload, b"mod_path", lm.path.join("::").as_bytes());
        push_bytes(&mut payload, b"mod_source", lm.source.as_bytes());
    }

    push_u64(&mut payload, program.dependencies.len() as u64);
    for dep in &program.dependencies {
        push_bytes(&mut payload, b"dep_name", dep.name.as_bytes());
        push_bytes(&mut payload, b"dep_ver", dep.version.as_bytes());
        push_u64(&mut payload, dep.modules.len() as u64);
        for m in &dep.modules {
            push_bytes(&mut payload, b"dep_mod", m.join("::").as_bytes());
        }
    }

    push_u64(&mut payload, program.import_edges.len() as u64);
    for edge_map in &program.import_edges {
        push_u64(&mut payload, edge_map.len() as u64);
        for (path, target_idx) in edge_map {
            push_bytes(&mut payload, b"edge_path", path.join("::").as_bytes());
            push_u64(&mut payload, *target_idx as u64);
        }
    }

    sha256_hex(&payload)
}

fn encode_cached_report(digest: &str, report: &CheckReport) -> Vec<u8> {
    let mut out = Vec::new();
    let push_line = |buf: &mut Vec<u8>, s: &str| {
        buf.extend_from_slice(s.as_bytes());
        buf.push(b'\n');
    };
    let push_len_str = |buf: &mut Vec<u8>, s: &str| {
        let bytes = s.as_bytes();
        buf.extend_from_slice(bytes.len().to_string().as_bytes());
        buf.push(b':');
        buf.extend_from_slice(bytes);
        buf.push(b'\n');
    };

    push_line(&mut out, "vitro-check-cache-v1");
    push_line(&mut out, digest);
    push_line(&mut out, &report.files_checked.to_string());
    push_line(&mut out, &report.diagnostics.len().to_string());

    for d in &report.diagnostics {
        push_len_str(&mut out, d.code);
        push_line(&mut out, d.severity.as_str());
        push_len_str(&mut out, &d.file);
        push_line(
            &mut out,
            &format!(
                "{} {} {} {} {} {}",
                d.span.start,
                d.span.end,
                d.span.line,
                d.span.col,
                d.span.end_line,
                d.span.end_col
            ),
        );
        push_len_str(&mut out, &d.message);
        match &d.hint {
            Some(h) => {
                push_line(&mut out, "1");
                push_len_str(&mut out, h);
            }
            None => push_line(&mut out, "0"),
        }
        match &d.fix {
            Some(Fix::AddEffect { target_fn, effect }) => {
                push_line(&mut out, "1");
                push_len_str(&mut out, target_fn);
                push_len_str(&mut out, effect);
            }
            None => push_line(&mut out, "0"),
        }
    }

    out
}

fn decode_cached_report(raw: &[u8], expected_digest: &str) -> Option<CheckReport> {
    struct Cursor<'a> {
        bytes: &'a [u8],
        pos: usize,
    }

    impl<'a> Cursor<'a> {
        fn next_line(&mut self) -> Option<&'a str> {
            if self.pos >= self.bytes.len() {
                return None;
            }
            let rel_nl = self.bytes[self.pos..].iter().position(|&b| b == b'\n')?;
            let line = std::str::from_utf8(&self.bytes[self.pos..self.pos + rel_nl]).ok()?;
            self.pos += rel_nl + 1;
            Some(line)
        }

        fn next_len_str(&mut self) -> Option<String> {
            let rest = &self.bytes[self.pos..];
            let colon = rest.iter().position(|&b| b == b':')?;
            let len_str = std::str::from_utf8(&rest[..colon]).ok()?;
            let len: usize = len_str.parse().ok()?;
            let start = self.pos + colon + 1;
            let end = start.checked_add(len)?;
            if end >= self.bytes.len() || self.bytes[end] != b'\n' {
                return None;
            }
            let val = std::str::from_utf8(&self.bytes[start..end]).ok()?.to_string();
            self.pos = end + 1;
            Some(val)
        }
    }

    let mut cur = Cursor { bytes: raw, pos: 0 };
    if cur.next_line()? != "vitro-check-cache-v1" {
        return None;
    }
    if cur.next_line()? != expected_digest {
        return None;
    }
    let files_checked: usize = cur.next_line()?.parse().ok()?;
    let diag_count: usize = cur.next_line()?.parse().ok()?;

    let mut diagnostics = Vec::with_capacity(diag_count);
    for _ in 0..diag_count {
        let code_str = cur.next_len_str()?;
        let code = static_diag_code(&code_str)?;
        let severity = match cur.next_line()? {
            "error" => Severity::Error,
            "warning" => Severity::Warning,
            _ => return None,
        };
        let file = cur.next_len_str()?;
        let span_line = cur.next_line()?;
        let mut span_parts = span_line.split_ascii_whitespace();
        let span = Span {
            start: span_parts.next()?.parse().ok()?,
            end: span_parts.next()?.parse().ok()?,
            line: span_parts.next()?.parse().ok()?,
            col: span_parts.next()?.parse().ok()?,
            end_line: span_parts.next()?.parse().ok()?,
            end_col: span_parts.next()?.parse().ok()?,
        };
        if span_parts.next().is_some() {
            return None;
        }
        let message = cur.next_len_str()?;
        let hint = match cur.next_line()? {
            "0" => None,
            "1" => Some(cur.next_len_str()?),
            _ => return None,
        };
        let fix = match cur.next_line()? {
            "0" => None,
            "1" => {
                let target_fn = cur.next_len_str()?;
                let effect = cur.next_len_str()?;
                Some(Fix::AddEffect { target_fn, effect })
            }
            _ => return None,
        };
        diagnostics.push(Diagnostic {
            code,
            severity,
            file,
            span,
            message,
            hint,
            fix,
        });
    }

    if cur.pos != raw.len() {
        return None;
    }

    Some(CheckReport {
        files_checked,
        diagnostics,
    })
}

fn static_diag_code(code: &str) -> Option<&'static str> {
    match code {
        "E0001" => Some("E0001"),
        "E1001" => Some("E1001"),
        "E1002" => Some("E1002"),
        "E1003" => Some("E1003"),
        "E1004" => Some("E1004"),
        "E2001" => Some("E2001"),
        "E2002" => Some("E2002"),
        "E2003" => Some("E2003"),
        "E2004" => Some("E2004"),
        "W3001" => Some("W3001"),
        "W3002" => Some("W3002"),
        _ => None,
    }
}
