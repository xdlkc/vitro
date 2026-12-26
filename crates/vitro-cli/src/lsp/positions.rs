use super::json_obj;
use std::ops::Range;
use vitro_syntax::Span;
use vitro_vm::json::JsonValue;

// The lexer uses 1-based UTF-8 byte columns. Editors use 0-based UTF-16 units.
fn point(line: usize, character: usize) -> JsonValue {
    json_obj(vec![
        ("line", JsonValue::Int(line as i64)),
        ("character", JsonValue::Int(character as i64)),
    ])
}

fn to_lsp(text: &str, offset: usize, line: usize, col: usize) -> JsonValue {
    let bytes = col.saturating_sub(1);
    let prefix = text.get(offset.saturating_sub(bytes)..offset).unwrap_or("");
    point(line.saturating_sub(1), prefix.encode_utf16().count())
}

pub(super) fn span_to_lsp_range(text: &str, span: Span) -> JsonValue {
    json_obj(vec![
        ("start", to_lsp(text, span.start, span.line, span.col)),
        ("end", to_lsp(text, span.end, span.end_line, span.end_col)),
    ])
}

pub(super) fn full_doc_text_edit(old: &str, new: &str) -> JsonValue {
    let line = old.bytes().filter(|&b| b == b'\n').count();
    let last = old.rsplit('\n').next().unwrap_or("").trim_end_matches('\r');
    let range = json_obj(vec![
        ("start", point(0, 0)),
        ("end", point(line, last.encode_utf16().count())),
    ]);
    json_obj(vec![
        ("range", range),
        ("newText", JsonValue::String(new.to_string())),
    ])
}

fn line_at(text: &str, index: usize) -> Option<(usize, &str)> {
    let mut start = 0;
    for _ in 0..index {
        start += text[start..].find('\n')? + 1;
    }
    let line = text[start..].split('\n').next()?;
    Some((start, line.strip_suffix('\r').unwrap_or(line)))
}

// Clamp past the line end, but never split a surrogate pair.
fn column_to_byte(line: &str, mut column: usize) -> Option<usize> {
    for (offset, ch) in line.char_indices() {
        if column == 0 {
            return Some(offset);
        }
        column = column.checked_sub(ch.len_utf16())?;
    }
    Some(line.len())
}

fn byte_offset(text: &str, position: &JsonValue) -> Option<usize> {
    let line = usize::try_from(position.get("line")?.as_i64()?).ok()?;
    let column = usize::try_from(position.get("character")?.as_i64()?).ok()?;
    let (start, content) = line_at(text, line)?;
    Some(start + column_to_byte(content, column)?)
}

pub(super) fn byte_range(text: &str, range: &JsonValue) -> Option<Range<usize>> {
    let start = byte_offset(text, range.get("start")?)?;
    let end = byte_offset(text, range.get("end")?)?;
    (start <= end).then_some(start..end)
}

// Each range refers to the previous edit's result. Only publish a complete batch.
pub(super) fn changed_text(current: Option<&str>, changes: &[JsonValue]) -> Option<String> {
    let mut text = None;
    for change in changes {
        let replacement = change.get("text")?.as_str()?;
        if let Some(range) = change.get("range") {
            let buffer = match text.as_mut() {
                Some(buffer) => buffer,
                None => text.insert(current?.to_string()),
            };
            let bytes = byte_range(buffer, range)?;
            buffer.replace_range(bytes, replacement);
        } else {
            text = Some(replacement.to_string());
        }
    }
    text
}

fn ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

pub(super) fn word_at_position(text: &str, line: usize, character: usize) -> Option<&str> {
    let (_, content) = line_at(text, line)?;
    let (before, after) = content.split_at(column_to_byte(content, character)?);
    let start = before.trim_end_matches(ident).len();
    let end = content.len() - after.trim_start_matches(ident).len();
    (start < end).then_some(&content[start..end])
}

pub(super) fn capability_dot_prefix(text: &str, line: usize, character: usize) -> Option<&str> {
    let (_, content) = line_at(text, line)?;
    let prefix = &content[..column_to_byte(content, character)?];
    let before = prefix.trim_end_matches(ident).strip_suffix('.')?.trim_end();
    let name = &before[before.trim_end_matches(ident).len()..];
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vitro_syntax::LineIndex;
    use vitro_vm::json::parse_json;

    #[test]
    fn span_and_edit_positions_agree_with_utf16_columns() {
        let text = "first\r\n汉🍀io.print";
        let span = LineIndex::new(text).span(text.find("io").unwrap(), text.len());
        let range = span_to_lsp_range(text, span);
        assert_eq!(range.get("start"), Some(&point(1, 3)));
        assert_eq!(range.get("end"), Some(&point(1, 11)));
        assert_eq!(byte_range(text, &range), Some(span.start..span.end));
        assert_eq!(word_at_position(text, 1, 4), Some("io"));
        assert_eq!(capability_dot_prefix(text, 1, 8), Some("io"));
        assert_eq!(capability_dot_prefix("io.print(x) y", 0, 13), None);
        assert_eq!(byte_offset(text, &point(1, 2)), None);
        assert_eq!(byte_offset(text, &point(0, 99)), Some(5));
        let edit = full_doc_text_edit(text, "");
        assert_eq!(
            byte_range(text, edit.get("range").unwrap()),
            Some(0..text.len())
        );
        assert_eq!(byte_offset("abc\n", &point(1, 0)), Some(4));
    }

    #[test]
    fn mixed_full_and_incremental_edits_use_intermediate_offsets() {
        let changes = parse_json(r#"[
            {"text":"a🍀b\r\n"},
            {"range":{"start":{"line":0,"character":1},"end":{"line":0,"character":3}},"text":"字\nc"},
            {"range":{"start":{"line":1,"character":1},"end":{"line":2,"character":0}},"text":"d"}
        ]"#).unwrap();
        let changes = changes.as_array().unwrap();
        assert_eq!(changed_text(None, changes).as_deref(), Some("a字\ncd"));
        assert_eq!(changed_text(Some("🍀a"), &changes[1..]), None);
        assert_eq!(changed_text(None, &changes[1..]), None);
    }
}
