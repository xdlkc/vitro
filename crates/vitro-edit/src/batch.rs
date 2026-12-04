use vitro_check::{Diagnostic, Severity};

use crate::{
    EditResult, add_effect_formatted, add_enum_variant_formatted, failed_edit,
    replace_fn_body_formatted,
};

/// A single AST semantic edit operation inside a `vitro edit batch` sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchOp {
    AddEffect { target: String, value: String },
    ReplaceFn { target: String, value: String },
    AddVariant { target: String, value: String },
}

/// Applies `ops` atomically in memory to `source`, formatting between steps and
/// running `vitro_check::check_source` once after all operations succeed.
///
/// If any step fails, returns `applied: false`, `ok: false`, and `formatted_source: None`
/// without producing a partial edit result.
pub fn apply_batch_edits(file: &str, source: &str, ops: &[BatchOp]) -> EditResult {
    let op_label = format!("batch({})", ops.len());
    if ops.is_empty() {
        return failed_edit(
            file,
            &op_label,
            "batch edit requires at least one operation".to_string(),
            Vec::new(),
        );
    }

    let mut current = source.to_string();
    for (idx, op) in ops.iter().enumerate() {
        let step_res = match op {
            BatchOp::AddEffect { target, value } => {
                add_effect_formatted(file, &current, target, value)
            }
            BatchOp::ReplaceFn { target, value } => {
                replace_fn_body_formatted(file, &current, target, value)
            }
            BatchOp::AddVariant { target, value } => {
                add_enum_variant_formatted(file, &current, target, value)
            }
        };
        match step_res {
            Ok(next_src) => current = next_src,
            Err((msg, diags)) => {
                return failed_edit(
                    file,
                    &op_label,
                    format!("step {}/{}: {msg}", idx + 1, ops.len()),
                    diags,
                );
            }
        }
    }

    let diagnostics: Vec<Diagnostic> = vitro_check::check_source(file, &current);
    let ok = diagnostics.iter().all(|d| d.severity != Severity::Error);
    EditResult {
        ok,
        applied: true,
        file: file.to_string(),
        operation: op_label,
        formatted_source: Some(current),
        diagnostics,
        error: None,
    }
}

/// Parses a JSON array of batch edit objects (`[{"op": "...", "target": "...", "value": "..."}]`)
/// using pure Rust `std`.
pub fn parse_batch_ops_json(raw: &str) -> Result<Vec<BatchOp>, String> {
    let mut parser = JsonOpsParser {
        bytes: raw.as_bytes(),
        pos: 0,
    };
    parser.skip_ws();
    parser.expect(b'[')?;
    parser.skip_ws();
    if parser.peek() == Some(b']') {
        parser.pos += 1;
        parser.skip_ws();
        if parser.pos < parser.bytes.len() {
            return Err(format!("unexpected trailing input at byte {}", parser.pos));
        }
        return Err("batch edit JSON array cannot be empty".to_string());
    }

    let mut ops = Vec::new();
    loop {
        let op = parser.parse_op_object(ops.len())?;
        ops.push(op);
        parser.skip_ws();
        match parser.peek() {
            Some(b',') => {
                parser.pos += 1;
                parser.skip_ws();
            }
            Some(b']') => {
                parser.pos += 1;
                break;
            }
            _ => return Err(format!("expected ',' or ']' at byte {}", parser.pos)),
        }
    }

    parser.skip_ws();
    if parser.pos < parser.bytes.len() {
        return Err(format!("unexpected trailing input at byte {}", parser.pos));
    }

    Ok(ops)
}

struct JsonOpsParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonOpsParser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.pos += 1;
        }
    }

    fn expect(&mut self, expected: u8) -> Result<(), String> {
        match self.peek() {
            Some(b) if b == expected => {
                self.pos += 1;
                Ok(())
            }
            Some(other) => Err(format!(
                "expected '{}' at byte {}, found '{}'",
                expected as char, self.pos, other as char
            )),
            None => Err(format!("expected '{}' before EOF", expected as char)),
        }
    }

    fn parse_op_object(&mut self, index: usize) -> Result<BatchOp, String> {
        self.skip_ws();
        self.expect(b'{')?;
        self.skip_ws();
        if self.peek() == Some(b'}') {
            return Err(format!("batch item {index} cannot be an empty object"));
        }

        let mut op_kind: Option<String> = None;
        let mut target: Option<String> = None;
        let mut value: Option<String> = None;

        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect(b':')?;
            self.skip_ws();
            let val = self.parse_string()?;
            match key.as_str() {
                "op" => op_kind = Some(val),
                "target" => target = Some(val),
                "value" => value = Some(val),
                other => {
                    return Err(format!(
                        "batch item {index}: unknown field `{other}` (expected `op`, `target`, `value`)"
                    ));
                }
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(format!("expected ',' or '}}' at byte {}", self.pos)),
            }
        }

        let op_str = op_kind.ok_or_else(|| format!("batch item {index} missing required `op`"))?;
        let target_str =
            target.ok_or_else(|| format!("batch item {index} missing required `target`"))?;
        let value_str =
            value.ok_or_else(|| format!("batch item {index} missing required `value`"))?;

        match op_str.as_str() {
            "add-effect" | "add_effect" => Ok(BatchOp::AddEffect {
                target: target_str,
                value: value_str,
            }),
            "replace-fn" | "replace_fn" => Ok(BatchOp::ReplaceFn {
                target: target_str,
                value: value_str,
            }),
            "add-variant" | "add_variant" => Ok(BatchOp::AddVariant {
                target: target_str,
                value: value_str,
            }),
            other => Err(format!(
                "batch item {index}: unknown op `{other}` (expected `add-effect`, `replace-fn`, or `add-variant`)"
            )),
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let b = self
                .peek()
                .ok_or_else(|| "unterminated JSON string".to_string())?;
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = self
                    .peek()
                    .ok_or_else(|| "unterminated escape in JSON string".to_string())?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                return Err("invalid high surrogate in \\u escape".to_string());
                            }
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err("invalid low surrogate in \\u escape".to_string());
                            }
                            let combined =
                                0x10000 + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            let ch = char::from_u32(combined)
                                .ok_or_else(|| "invalid unicode scalar value".to_string())?;
                            out.push(ch);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return Err("unexpected low surrogate in \\u escape".to_string());
                        } else {
                            let ch = char::from_u32(code as u32)
                                .ok_or_else(|| "invalid unicode scalar value".to_string())?;
                            out.push(ch);
                        }
                    }
                    other => {
                        return Err(format!("invalid JSON escape '\\{}'", other as char));
                    }
                }
            } else if b < 0x20 {
                return Err(format!("unescaped control byte 0x{b:02x} in JSON string"));
            } else if b < 0x80 {
                self.pos += 1;
                out.push(b as char);
            } else {
                let slice = std::str::from_utf8(&self.bytes[self.pos..])
                    .map_err(|_| "invalid UTF-8 in JSON string".to_string())?;
                let ch = slice
                    .chars()
                    .next()
                    .ok_or_else(|| "unterminated UTF-8 char".to_string())?;
                self.pos += ch.len_utf8();
                out.push(ch);
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        if self.pos + 4 > self.bytes.len() {
            return Err("incomplete \\uXXXX escape".to_string());
        }
        let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
            .map_err(|_| "invalid \\uXXXX escape".to_string())?;
        self.pos += 4;
        u16::from_str_radix(hex, 16).map_err(|_| format!("invalid hex in \\u{hex}"))
    }
}
