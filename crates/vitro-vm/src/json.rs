use std::collections::BTreeMap;
use std::fmt::Write as _;

use vitro_syntax::TypeExpr;

use crate::error::{RuntimeError, RuntimeErrorKind};
use crate::value::{EnumVariantKind, Value, ValueKey};
use crate::vm::Program;

#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            JsonValue::Int(i) => Some(*i),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            JsonValue::Float(f) => Some(*f),
            JsonValue::Int(i) => Some(*i as f64),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            JsonValue::Object(o) => Some(o),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        self.as_object().and_then(|o| o.get(key))
    }

    pub fn to_pretty_string(&self) -> String {
        let mut out = String::new();
        self.write_pretty(&mut out, 0);
        out
    }

    pub fn to_compact_string(&self) -> String {
        let mut out = String::new();
        self.write_compact(&mut out);
        out
    }

    fn write_compact(&self, out: &mut String) {
        match self {
            JsonValue::Null => out.push_str("null"),
            JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            JsonValue::Int(i) => {
                let _ = write!(out, "{i}");
            }
            JsonValue::Float(f) => {
                if f.is_finite() {
                    let s = f.to_string();
                    out.push_str(&s);
                    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
                        out.push_str(".0");
                    }
                } else {
                    out.push_str("null");
                }
            }
            JsonValue::String(s) => {
                out.push('"');
                out.push_str(&json_escape(s));
                out.push('"');
            }
            JsonValue::Array(arr) => {
                out.push('[');
                for (i, item) in arr.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_compact(out);
                }
                out.push(']');
            }
            JsonValue::Object(map) => {
                out.push('{');
                for (i, (k, v)) in map.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push('"');
                    out.push_str(&json_escape(k));
                    out.push_str("\":");
                    v.write_compact(out);
                }
                out.push('}');
            }
        }
    }

    fn write_pretty(&self, out: &mut String, indent: usize) {
        match self {
            JsonValue::Array(arr) if arr.is_empty() => out.push_str("[]"),
            JsonValue::Array(arr) => {
                out.push_str("[\n");
                for (i, item) in arr.iter().enumerate() {
                    push_indent(out, indent + 2);
                    item.write_pretty(out, indent + 2);
                    if i + 1 < arr.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                push_indent(out, indent);
                out.push(']');
            }
            JsonValue::Object(map) if map.is_empty() => out.push_str("{}"),
            JsonValue::Object(map) => {
                out.push_str("{\n");
                for (i, (k, v)) in map.iter().enumerate() {
                    push_indent(out, indent + 2);
                    out.push('"');
                    out.push_str(&json_escape(k));
                    out.push_str("\": ");
                    v.write_pretty(out, indent + 2);
                    if i + 1 < map.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                push_indent(out, indent);
                out.push('}');
            }
            _ => self.write_compact(out),
        }
    }
}

fn push_indent(out: &mut String, n: usize) {
    for _ in 0..n {
        out.push(' ');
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

pub fn parse_json(input: &str) -> Result<JsonValue, RuntimeError> {
    let mut parser = JsonParser {
        bytes: input.as_bytes(),
        pos: 0,
    };
    parser.skip_ws();
    let val = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos < parser.bytes.len() {
        return Err(RuntimeError::new(
            RuntimeErrorKind::InvalidTrace,
            format!("unexpected trailing content at byte {}", parser.pos),
        ));
    }
    Ok(val)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn parse_value(&mut self) -> Result<JsonValue, RuntimeError> {
        self.skip_ws();
        match self.peek() {
            Some(b'n') => self.parse_null(),
            Some(b't') | Some(b'f') => self.parse_bool(),
            Some(b'"') => self.parse_string().map(JsonValue::String),
            Some(b'[') => self.parse_array(),
            Some(b'{') => self.parse_object(),
            Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
            Some(other) => Err(RuntimeError::new(
                RuntimeErrorKind::InvalidTrace,
                format!("unexpected JSON byte '{}' at {}", other as char, self.pos),
            )),
            None => Err(RuntimeError::new(
                RuntimeErrorKind::InvalidTrace,
                "unexpected end of JSON input",
            )),
        }
    }

    fn parse_null(&mut self) -> Result<JsonValue, RuntimeError> {
        if self.bytes[self.pos..].starts_with(b"null") {
            self.pos += 4;
            Ok(JsonValue::Null)
        } else {
            Err(RuntimeError::new(
                RuntimeErrorKind::InvalidTrace,
                format!("invalid literal at byte {}", self.pos),
            ))
        }
    }

    fn parse_bool(&mut self) -> Result<JsonValue, RuntimeError> {
        if self.bytes[self.pos..].starts_with(b"true") {
            self.pos += 4;
            Ok(JsonValue::Bool(true))
        } else if self.bytes[self.pos..].starts_with(b"false") {
            self.pos += 5;
            Ok(JsonValue::Bool(false))
        } else {
            Err(RuntimeError::new(
                RuntimeErrorKind::InvalidTrace,
                format!("invalid boolean at byte {}", self.pos),
            ))
        }
    }

    fn parse_string(&mut self) -> Result<String, RuntimeError> {
        if self.peek() != Some(b'"') {
            return Err(RuntimeError::new(
                RuntimeErrorKind::InvalidTrace,
                format!("expected '\"' at byte {}", self.pos),
            ));
        }
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self.bytes.get(self.pos).ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "unterminated escape")
                })?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'b' => out.push('\x08'),
                    b'f' => out.push('\x0c'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u") {
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if (0xDC00..=0xDFFF).contains(&low) {
                                    let combined =
                                        0x10000 + (((code - 0xD800) << 10) | (low - 0xDC00));
                                    if let Some(ch) = char::from_u32(combined) {
                                        out.push(ch);
                                        continue;
                                    }
                                }
                            }
                            return Err(RuntimeError::new(
                                RuntimeErrorKind::InvalidTrace,
                                "invalid UTF-16 surrogate in JSON string",
                            ));
                        }
                        let ch = char::from_u32(code).ok_or_else(|| {
                            RuntimeError::new(
                                RuntimeErrorKind::InvalidTrace,
                                "invalid unicode scalar in JSON string",
                            )
                        })?;
                        out.push(ch);
                    }
                    other => {
                        return Err(RuntimeError::new(
                            RuntimeErrorKind::InvalidTrace,
                            format!("invalid escape '\\{}'", other as char),
                        ));
                    }
                }
            } else {
                // Quotes and escapes are ASCII, so an entire literal run is valid
                // to decode at once. Rechecking the suffix per character is quadratic.
                let start = self.pos;
                while let Some(b) = self.peek()
                    && !matches!(b, b'"' | b'\\' | 0..=0x1f)
                {
                    self.pos += 1;
                }
                if self.pos == start {
                    return Err(RuntimeError::new(
                        RuntimeErrorKind::InvalidTrace,
                        format!("unescaped control byte at {}", self.pos),
                    ));
                }
                let literal = std::str::from_utf8(&self.bytes[start..self.pos])
                    .map_err(|_| {
                        RuntimeError::new(RuntimeErrorKind::InvalidTrace, "invalid UTF-8 in JSON")
                    })?;
                out.push_str(literal);
            }
        }
        Err(RuntimeError::new(
            RuntimeErrorKind::InvalidTrace,
            "unterminated JSON string",
        ))
    }

    fn parse_hex4(&mut self) -> Result<u32, RuntimeError> {
        let slice = self.bytes.get(self.pos..self.pos + 4).ok_or_else(|| {
            RuntimeError::new(RuntimeErrorKind::InvalidTrace, "truncated \\u escape")
        })?;
        self.pos += 4;
        let hex_str = std::str::from_utf8(slice).map_err(|_| {
            RuntimeError::new(RuntimeErrorKind::InvalidTrace, "invalid \\u escape")
        })?;
        u32::from_str_radix(hex_str, 16).map_err(|_| {
            RuntimeError::new(RuntimeErrorKind::InvalidTrace, "invalid hex in \\u escape")
        })
    }

    fn parse_number(&mut self) -> Result<JsonValue, RuntimeError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let mut is_float = false;
        while let Some(b) = self.peek() {
            match b {
                b'0'..=b'9' => self.pos += 1,
                b'.' | b'e' | b'E' => {
                    is_float = true;
                    self.pos += 1;
                    if matches!(b, b'e' | b'E') && matches!(self.peek(), Some(b'+') | Some(b'-')) {
                        self.pos += 1;
                    }
                }
                _ => break,
            }
        }
        let num_str = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| {
            RuntimeError::new(RuntimeErrorKind::InvalidTrace, "invalid JSON number")
        })?;
        if is_float {
            let f: f64 = num_str.parse().map_err(|_| {
                RuntimeError::new(
                    RuntimeErrorKind::InvalidTrace,
                    format!("invalid JSON float `{num_str}`"),
                )
            })?;
            Ok(JsonValue::Float(f))
        } else {
            let i: i64 = num_str.parse().map_err(|_| {
                RuntimeError::new(
                    RuntimeErrorKind::InvalidTrace,
                    format!("invalid JSON int `{num_str}`"),
                )
            })?;
            Ok(JsonValue::Int(i))
        }
    }

    fn parse_array(&mut self) -> Result<JsonValue, RuntimeError> {
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonValue::Array(items));
                }
                _ => {
                    return Err(RuntimeError::new(
                        RuntimeErrorKind::InvalidTrace,
                        format!("expected ',' or ']' in JSON array at {}", self.pos),
                    ));
                }
            }
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, RuntimeError> {
        self.pos += 1; // '{'
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(RuntimeError::new(
                    RuntimeErrorKind::InvalidTrace,
                    format!("expected ':' in JSON object at {}", self.pos),
                ));
            }
            self.pos += 1;
            let val = self.parse_value()?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonValue::Object(map));
                }
                _ => {
                    return Err(RuntimeError::new(
                        RuntimeErrorKind::InvalidTrace,
                        format!("expected ',' or '}}' in JSON object at {}", self.pos),
                    ));
                }
            }
        }
    }
}

pub fn value_to_json(val: &Value) -> JsonValue {
    let mut obj = BTreeMap::new();
    match val {
        Value::Int(i) => {
            obj.insert("kind".into(), JsonValue::String("Int".into()));
            obj.insert("value".into(), JsonValue::Int(*i));
        }
        Value::Float(f) => {
            obj.insert("kind".into(), JsonValue::String("Float".into()));
            obj.insert("value".into(), JsonValue::Float(*f));
        }
        Value::Bool(b) => {
            obj.insert("kind".into(), JsonValue::String("Bool".into()));
            obj.insert("value".into(), JsonValue::Bool(*b));
        }
        Value::String(s) => {
            obj.insert("kind".into(), JsonValue::String("String".into()));
            obj.insert("value".into(), JsonValue::String(s.clone()));
        }
        Value::Unit => {
            obj.insert("kind".into(), JsonValue::String("Unit".into()));
        }
        Value::List(items) => {
            obj.insert("kind".into(), JsonValue::String("List".into()));
            obj.insert(
                "items".into(),
                JsonValue::Array(items.iter().map(value_to_json).collect()),
            );
        }
        Value::Map(map) => {
            obj.insert("kind".into(), JsonValue::String("Map".into()));
            let entries = map
                .iter()
                .map(|(k, v)| {
                    let mut entry = BTreeMap::new();
                    entry.insert("key".into(), value_to_json(&k.to_value()));
                    entry.insert("value".into(), value_to_json(v));
                    JsonValue::Object(entry)
                })
                .collect();
            obj.insert("entries".into(), JsonValue::Array(entries));
        }
        Value::Struct { name, fields } => {
            obj.insert("kind".into(), JsonValue::String("Struct".into()));
            obj.insert("name".into(), JsonValue::String(name.clone()));
            let mut fobj = BTreeMap::new();
            for (k, v) in fields {
                fobj.insert(k.clone(), value_to_json(v));
            }
            obj.insert("fields".into(), JsonValue::Object(fobj));
        }
        Value::EnumVariant {
            enum_name,
            variant,
            kind,
        } => {
            obj.insert("kind".into(), JsonValue::String("Enum".into()));
            obj.insert("enum_name".into(), JsonValue::String(enum_name.clone()));
            obj.insert("variant".into(), JsonValue::String(variant.clone()));
            match kind {
                EnumVariantKind::Unit => {
                    obj.insert("variant_kind".into(), JsonValue::String("Unit".into()));
                }
                EnumVariantKind::Tuple(args) => {
                    obj.insert("variant_kind".into(), JsonValue::String("Tuple".into()));
                    obj.insert(
                        "args".into(),
                        JsonValue::Array(args.iter().map(value_to_json).collect()),
                    );
                }
                EnumVariantKind::Struct(fields) => {
                    obj.insert("variant_kind".into(), JsonValue::String("Struct".into()));
                    let mut fobj = BTreeMap::new();
                    for (k, v) in fields {
                        fobj.insert(k.clone(), value_to_json(v));
                    }
                    obj.insert("fields".into(), JsonValue::Object(fobj));
                }
            }
        }
        Value::Option(opt) => {
            obj.insert("kind".into(), JsonValue::String("Option".into()));
            match opt {
                Some(inner) => {
                    obj.insert("present".into(), JsonValue::Bool(true));
                    obj.insert("value".into(), value_to_json(inner));
                }
                None => {
                    obj.insert("present".into(), JsonValue::Bool(false));
                }
            }
        }
        Value::Result(res) => {
            obj.insert("kind".into(), JsonValue::String("Result".into()));
            match res {
                Ok(v) => {
                    obj.insert("ok".into(), JsonValue::Bool(true));
                    obj.insert("value".into(), value_to_json(v));
                }
                Err(e) => {
                    obj.insert("ok".into(), JsonValue::Bool(false));
                    obj.insert("value".into(), value_to_json(e));
                }
            }
        }
        Value::Range {
            start,
            end,
            inclusive,
        } => {
            obj.insert("kind".into(), JsonValue::String("Range".into()));
            obj.insert(
                "start".into(),
                start.map(JsonValue::Int).unwrap_or(JsonValue::Null),
            );
            obj.insert(
                "end".into(),
                end.map(JsonValue::Int).unwrap_or(JsonValue::Null),
            );
            obj.insert("inclusive".into(), JsonValue::Bool(*inclusive));
        }
        Value::Closure(c) => {
            obj.insert("kind".into(), JsonValue::String("Closure".into()));
            obj.insert(
                "params".into(),
                JsonValue::Array(c.params.iter().cloned().map(JsonValue::String).collect()),
            );
        }
        Value::Function { module_idx, name } => {
            obj.insert("kind".into(), JsonValue::String("Function".into()));
            obj.insert("module_idx".into(), JsonValue::Int(*module_idx as i64));
            obj.insert("name".into(), JsonValue::String(name.clone()));
        }
        Value::Task(t) => {
            obj.insert("kind".into(), JsonValue::String("Task".into()));
            obj.insert("id".into(), JsonValue::Int(t.id as i64));
        }
        Value::Channel(c) => {
            obj.insert("kind".into(), JsonValue::String("Channel".into()));
            obj.insert("id".into(), JsonValue::Int(c.id as i64));
        }
        Value::Future(fut) => {
            obj.insert("kind".into(), JsonValue::String("Future".into()));
            obj.insert("id".into(), JsonValue::Int(fut.id as i64));
        }
        Value::Bytes(bytes) => {
            obj.insert("kind".into(), JsonValue::String("Bytes".into()));
            obj.insert(
                "hex".into(),
                JsonValue::String(crate::stdlib::hex_lower(bytes)),
            );
        }
        Value::ByteBuf(buf) => {
            let guard = buf.lock().unwrap_or_else(|p| p.into_inner());
            obj.insert("kind".into(), JsonValue::String("ByteBuf".into()));
            obj.insert(
                "hex".into(),
                JsonValue::String(crate::stdlib::hex_lower(&guard)),
            );
        }
        Value::CancelToken(tok) => {
            obj.insert("kind".into(), JsonValue::String("CancelToken".into()));
            obj.insert("id".into(), JsonValue::Int(tok.id as i64));
        }
        Value::AtomicInt(a) => {
            obj.insert("kind".into(), JsonValue::String("AtomicInt".into()));
            obj.insert("id".into(), JsonValue::Int(a.id as i64));
        }
        Value::RwCell(cell) => {
            obj.insert("kind".into(), JsonValue::String("RwCell".into()));
            obj.insert("id".into(), JsonValue::Int(cell.id as i64));
        }
    }
    JsonValue::Object(obj)
}

pub fn json_to_value(json: &JsonValue) -> Result<Value, RuntimeError> {
    let kind = json
        .get("kind")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| {
            RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing value `kind` field")
        })?;
    match kind {
        "Int" => {
            let v = json
                .get("value")
                .and_then(JsonValue::as_i64)
                .ok_or_else(|| RuntimeError::new(RuntimeErrorKind::InvalidTrace, "invalid Int"))?;
            Ok(Value::Int(v))
        }
        "Float" => {
            let v = json
                .get("value")
                .and_then(JsonValue::as_f64)
                .ok_or_else(|| RuntimeError::new(RuntimeErrorKind::InvalidTrace, "invalid Float"))?;
            Ok(Value::Float(v))
        }
        "Bool" => {
            let v = json
                .get("value")
                .and_then(JsonValue::as_bool)
                .ok_or_else(|| RuntimeError::new(RuntimeErrorKind::InvalidTrace, "invalid Bool"))?;
            Ok(Value::Bool(v))
        }
        "String" => {
            let v = json
                .get("value")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "invalid String")
                })?;
            Ok(Value::String(v.to_string()))
        }
        "Unit" => Ok(Value::Unit),
        "List" => {
            let items = json
                .get("items")
                .and_then(JsonValue::as_array)
                .ok_or_else(|| RuntimeError::new(RuntimeErrorKind::InvalidTrace, "invalid List"))?;
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(json_to_value(item)?);
            }
            Ok(Value::list(out))
        }
        "Map" => {
            let entries = json
                .get("entries")
                .and_then(JsonValue::as_array)
                .ok_or_else(|| RuntimeError::new(RuntimeErrorKind::InvalidTrace, "invalid Map"))?;
            let mut map = BTreeMap::new();
            for entry in entries {
                let k = json_to_value(entry.get("key").ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing Map key")
                })?)?;
                let key = ValueKey::from_value(&k).ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "unhashable Map key")
                })?;
                let v = json_to_value(entry.get("value").ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing Map value")
                })?)?;
                map.insert(key, v);
            }
            Ok(Value::map(map))
        }
        "Struct" => {
            let name = json
                .get("name")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing Struct name")
                })?
                .to_string();
            let fields_obj = json
                .get("fields")
                .and_then(JsonValue::as_object)
                .ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing Struct fields")
                })?;
            let mut fields = BTreeMap::new();
            for (k, v) in fields_obj {
                fields.insert(k.clone(), json_to_value(v)?);
            }
            Ok(Value::Struct { name, fields })
        }
        "Enum" => {
            let enum_name = json
                .get("enum_name")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing enum_name")
                })?
                .to_string();
            let variant = json
                .get("variant")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing variant")
                })?
                .to_string();
            let vkind = json
                .get("variant_kind")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing variant_kind")
                })?;
            let kind = match vkind {
                "Unit" => EnumVariantKind::Unit,
                "Tuple" => {
                    let args_json = json
                        .get("args")
                        .and_then(JsonValue::as_array)
                        .ok_or_else(|| {
                            RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing Tuple args")
                        })?;
                    let mut args = Vec::with_capacity(args_json.len());
                    for a in args_json {
                        args.push(json_to_value(a)?);
                    }
                    EnumVariantKind::Tuple(args)
                }
                "Struct" => {
                    let fobj = json
                        .get("fields")
                        .and_then(JsonValue::as_object)
                        .ok_or_else(|| {
                            RuntimeError::new(
                                RuntimeErrorKind::InvalidTrace,
                                "missing Struct variant fields",
                            )
                        })?;
                    let mut fields = BTreeMap::new();
                    for (k, v) in fobj {
                        fields.insert(k.clone(), json_to_value(v)?);
                    }
                    EnumVariantKind::Struct(fields)
                }
                other => {
                    return Err(RuntimeError::new(
                        RuntimeErrorKind::InvalidTrace,
                        format!("unknown variant_kind `{other}`"),
                    ));
                }
            };
            Ok(Value::EnumVariant {
                enum_name,
                variant,
                kind,
            })
        }
        "Option" => {
            let present = json
                .get("present")
                .and_then(JsonValue::as_bool)
                .ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing Option present")
                })?;
            if present {
                let inner = json_to_value(json.get("value").ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing Option value")
                })?)?;
                Ok(Value::Option(Some(Box::new(inner))))
            } else {
                Ok(Value::Option(None))
            }
        }
        "Result" => {
            let ok = json
                .get("ok")
                .and_then(JsonValue::as_bool)
                .ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing Result ok")
                })?;
            let inner = json_to_value(json.get("value").ok_or_else(|| {
                RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing Result value")
            })?)?;
            if ok {
                Ok(Value::Result(Ok(Box::new(inner))))
            } else {
                Ok(Value::Result(Err(Box::new(inner))))
            }
        }
        "Range" => {
            let start = json.get("start").and_then(JsonValue::as_i64);
            let end = json.get("end").and_then(JsonValue::as_i64);
            let inclusive = json
                .get("inclusive")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false);
            Ok(Value::Range {
                start,
                end,
                inclusive,
            })
        }
        "Function" => {
            let module_idx = json
                .get("module_idx")
                .and_then(JsonValue::as_i64)
                .unwrap_or(0)
                .max(0) as usize;
            let name = json
                .get("name")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing Function name")
                })?
                .to_string();
            Ok(Value::Function { module_idx, name })
        }
        "Bytes" => {
            let hex = json
                .get("hex")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing Bytes hex")
                })?;
            let decoded = crate::stdlib::hex_decode(hex).map_err(|msg| {
                RuntimeError::new(RuntimeErrorKind::InvalidTrace, format!("invalid Bytes hex: {msg}"))
            })?;
            Ok(Value::bytes(decoded))
        }
        "ByteBuf" => {
            let hex = json
                .get("hex")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "missing ByteBuf hex")
                })?;
            let decoded = crate::stdlib::hex_decode(hex).map_err(|msg| {
                RuntimeError::new(
                    RuntimeErrorKind::InvalidTrace,
                    format!("invalid ByteBuf hex: {msg}"),
                )
            })?;
            Ok(Value::byte_buf(decoded))
        }
        other => Err(RuntimeError::new(
            RuntimeErrorKind::InvalidTrace,
            format!("unsupported trace value kind `{other}`"),
        )),
    }
}

pub fn json_parse_object_map(raw: &str) -> Result<BTreeMap<String, String>, String> {
    let val = parse_json(raw).map_err(|e| e.message)?;
    let JsonValue::Object(obj) = val else {
        return Err("expected JSON object".to_string());
    };
    let mut out = BTreeMap::new();
    for (k, v) in obj {
        let formatted = match v {
            JsonValue::String(s) => s,
            JsonValue::Int(i) => i.to_string(),
            JsonValue::Bool(b) => b.to_string(),
            JsonValue::Null => "null".to_string(),
            other => other.to_compact_string(),
        };
        out.insert(k, formatted);
    }
    Ok(out)
}

pub fn json_get_str(raw: &str, key: &str) -> Option<String> {
    let Ok(JsonValue::Object(obj)) = parse_json(raw) else {
        return None;
    };
    match obj.get(key) {
        Some(JsonValue::String(s)) => Some(s.clone()),
        _ => None,
    }
}

pub fn json_get_int(raw: &str, key: &str) -> Option<i64> {
    let Ok(JsonValue::Object(obj)) = parse_json(raw) else {
        return None;
    };
    match obj.get(key) {
        Some(JsonValue::Int(n)) => Some(*n),
        _ => None,
    }
}

pub fn json_get_bool(raw: &str, key: &str) -> Option<bool> {
    let Ok(JsonValue::Object(obj)) = parse_json(raw) else {
        return None;
    };
    match obj.get(key) {
        Some(JsonValue::Bool(b)) => Some(*b),
        _ => None,
    }
}

pub fn json_get_float(raw: &str, key: &str) -> Option<f64> {
    let Ok(JsonValue::Object(obj)) = parse_json(raw) else {
        return None;
    };
    match obj.get(key) {
        Some(JsonValue::Float(f)) => Some(*f),
        Some(JsonValue::Int(i)) => Some(*i as f64),
        _ => None,
    }
}

pub fn json_get_path(raw: &str, path: &str) -> Option<String> {
    let mut cur = parse_json(raw).ok()?;
    for seg in path.split('.').filter(|s| !s.is_empty()) {
        cur = match cur {
            JsonValue::Object(mut obj) => obj.remove(seg)?,
            JsonValue::Array(mut arr) => {
                let idx: usize = seg.parse().ok()?;
                if idx < arr.len() {
                    arr.swap_remove(idx)
                } else {
                    return None;
                }
            }
            _ => return None,
        };
    }
    Some(match cur {
        JsonValue::String(s) => s,
        JsonValue::Int(i) => i.to_string(),
        JsonValue::Float(f) => f.to_string(),
        JsonValue::Bool(b) => b.to_string(),
        JsonValue::Null => "null".to_string(),
        other => other.to_compact_string(),
    })
}

pub fn json_parse_list(raw: &str) -> Result<Vec<String>, String> {
    let val = parse_json(raw).map_err(|e| e.message)?;
    let JsonValue::Array(arr) = val else {
        return Err("expected JSON array".to_string());
    };
    Ok(arr
        .into_iter()
        .map(|v| match v {
            JsonValue::String(s) => s,
            JsonValue::Int(i) => i.to_string(),
            JsonValue::Float(f) => f.to_string(),
            JsonValue::Bool(b) => b.to_string(),
            JsonValue::Null => "null".to_string(),
            other => other.to_compact_string(),
        })
        .collect())
}

pub fn value_to_wire_json(val: &Value) -> Result<JsonValue, String> {
    match val {
        Value::Unit => Ok(JsonValue::Null),
        Value::Bool(b) => Ok(JsonValue::Bool(*b)),
        Value::Int(i) => Ok(JsonValue::Int(*i)),
        Value::Float(f) => Ok(JsonValue::Float(*f)),
        Value::String(s) => Ok(JsonValue::String(s.clone())),
        Value::Option(Some(inner)) => value_to_wire_json(inner),
        Value::Option(None) => Ok(JsonValue::Null),
        Value::List(items) => {
            let mut arr = Vec::with_capacity(items.len());
            for item in items.iter() {
                arr.push(value_to_wire_json(item)?);
            }
            Ok(JsonValue::Array(arr))
        }
        Value::Map(entries) => {
            let mut obj = BTreeMap::new();
            for (k, v) in entries.iter() {
                let key_str = match k {
                    ValueKey::String(s) => s.clone(),
                    other => other.to_string(),
                };
                obj.insert(key_str, value_to_wire_json(v)?);
            }
            Ok(JsonValue::Object(obj))
        }
        Value::Struct { fields, .. } => {
            let mut obj = BTreeMap::new();
            for (k, v) in fields {
                obj.insert(k.clone(), value_to_wire_json(v)?);
            }
            Ok(JsonValue::Object(obj))
        }
        Value::EnumVariant { variant, kind, .. } => match kind {
            EnumVariantKind::Unit => Ok(JsonValue::String(variant.clone())),
            EnumVariantKind::Tuple(args) => {
                let mut arr = Vec::with_capacity(args.len());
                for a in args {
                    arr.push(value_to_wire_json(a)?);
                }
                let mut obj = BTreeMap::new();
                obj.insert(variant.clone(), JsonValue::Array(arr));
                Ok(JsonValue::Object(obj))
            }
            EnumVariantKind::Struct(fields) => {
                let mut inner = BTreeMap::new();
                for (k, v) in fields {
                    inner.insert(k.clone(), value_to_wire_json(v)?);
                }
                let mut obj = BTreeMap::new();
                obj.insert(variant.clone(), JsonValue::Object(inner));
                Ok(JsonValue::Object(obj))
            }
        },
        other => Err(format!(
            "cannot serialize `{}` value to JSON",
            other.type_name()
        )),
    }
}

pub fn wire_json_to_value(
    json: &JsonValue,
    ty: &TypeExpr,
    mod_idx: usize,
    program: &Program,
) -> Result<Value, String> {
    let TypeExpr::Named { name, args, .. } = ty else {
        return Err("cannot decode JSON into function type".to_string());
    };
    let short = name.rsplit("::").next().unwrap_or(name.as_str());
    match short {
        "Int" => match json {
            JsonValue::Int(i) => Ok(Value::Int(*i)),
            _ => Err(format!("expected JSON integer for `Int`, got {}", json.to_compact_string())),
        },
        "Float" => match json {
            JsonValue::Float(f) => Ok(Value::Float(*f)),
            JsonValue::Int(i) => Ok(Value::Float(*i as f64)),
            _ => Err(format!("expected JSON number for `Float`, got {}", json.to_compact_string())),
        },
        "Bool" => match json {
            JsonValue::Bool(b) => Ok(Value::Bool(*b)),
            _ => Err(format!("expected JSON boolean for `Bool`, got {}", json.to_compact_string())),
        },
        "String" => match json {
            JsonValue::String(s) => Ok(Value::String(s.clone())),
            _ => Err(format!("expected JSON string for `String`, got {}", json.to_compact_string())),
        },
        "Unit" => match json {
            JsonValue::Null => Ok(Value::Unit),
            _ => Err(format!("expected JSON null for `Unit`, got {}", json.to_compact_string())),
        },
        "Option" => {
            let inner_ty = args
                .first()
                .ok_or_else(|| "Option decode expects 1 type argument".to_string())?;
            if matches!(json, JsonValue::Null) {
                Ok(Value::Option(None))
            } else {
                let inner = wire_json_to_value(json, inner_ty, mod_idx, program)?;
                Ok(Value::Option(Some(Box::new(inner))))
            }
        }
        "List" => {
            let elem_ty = args
                .first()
                .ok_or_else(|| "List decode expects 1 type argument".to_string())?;
            let JsonValue::Array(items) = json else {
                return Err(format!("expected JSON array for `List`, got {}", json.to_compact_string()));
            };
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(wire_json_to_value(item, elem_ty, mod_idx, program)?);
            }
            Ok(Value::list(out))
        }
        "Map" => {
            let key_ty = args
                .first()
                .ok_or_else(|| "Map decode expects 2 type arguments".to_string())?;
            let val_ty = args
                .get(1)
                .ok_or_else(|| "Map decode expects 2 type arguments".to_string())?;
            let JsonValue::Object(obj) = json else {
                return Err(format!("expected JSON object for `Map`, got {}", json.to_compact_string()));
            };
            let mut out = BTreeMap::new();
            for (k, v) in obj {
                let kv = match key_ty {
                    TypeExpr::Named { name: kn, .. } if kn == "Int" => ValueKey::Int(
                        k.parse::<i64>()
                            .map_err(|_| format!("invalid Int map key `{k}`"))?,
                    ),
                    _ => ValueKey::String(k.clone()),
                };
                out.insert(kv, wire_json_to_value(v, val_ty, mod_idx, program)?);
            }
            Ok(Value::map(out))
        }
        _ => {
            let path: Vec<String> = name.split("::").map(ToString::to_string).collect();
            if let Some((target_mod, st)) = program.resolve_struct(mod_idx, &path) {
                let JsonValue::Object(obj) = json else {
                    return Err(format!(
                        "expected JSON object for struct `{}`, got {}",
                        st.name,
                        json.to_compact_string()
                    ));
                };
                let type_subst: BTreeMap<String, TypeExpr> = st
                    .type_params
                    .iter()
                    .zip(args.iter())
                    .map(|(tp, arg)| (tp.clone(), arg.clone()))
                    .collect();
                let mut fields = BTreeMap::new();
                for f in &st.fields {
                    let concrete_ty = substitute_type_expr(&f.ty, &type_subst);
                    let fv = match obj.get(&f.name) {
                        Some(raw_fv) => wire_json_to_value(raw_fv, &concrete_ty, target_mod, program)?,
                        None => match &concrete_ty {
                            TypeExpr::Named { name: fnm, .. } if fnm == "Option" => {
                                Value::Option(None)
                            }
                            _ => {
                                return Err(format!(
                                    "missing JSON field `{}` for struct `{}`",
                                    f.name, st.name
                                ));
                            }
                        },
                    };
                    fields.insert(f.name.clone(), fv);
                }
                return Ok(Value::Struct {
                    name: st.name.clone(),
                    fields,
                });
            }
            if let Some((target_mod, en)) = program.resolve_enum(mod_idx, &path) {
                let type_subst: BTreeMap<String, TypeExpr> = en
                    .type_params
                    .iter()
                    .zip(args.iter())
                    .map(|(tp, arg)| (tp.clone(), arg.clone()))
                    .collect();
                match json {
                    JsonValue::String(vname) => {
                        let Some(var) = en.variants.iter().find(|v| v.name == *vname) else {
                            return Err(format!("unknown variant `{vname}` for enum `{}`", en.name));
                        };
                        if !matches!(var.kind, vitro_syntax::VariantKind::Unit) {
                            return Err(format!(
                                "variant `{}` of enum `{}` expects payload",
                                var.name, en.name
                            ));
                        }
                        return Ok(Value::EnumVariant {
                            enum_name: en.name.clone(),
                            variant: var.name.clone(),
                            kind: EnumVariantKind::Unit,
                        });
                    }
                    JsonValue::Object(obj) if obj.len() == 1 => {
                        let (vname, payload) = obj.iter().next().unwrap();
                        let Some(var) = en.variants.iter().find(|v| v.name == *vname) else {
                            return Err(format!("unknown variant `{vname}` for enum `{}`", en.name));
                        };
                        let kind = match &var.kind {
                            vitro_syntax::VariantKind::Unit => EnumVariantKind::Unit,
                            vitro_syntax::VariantKind::Tuple(tys) => {
                                let JsonValue::Array(arr) = payload else {
                                    return Err(format!(
                                        "expected array payload for enum variant `{}::{}`",
                                        en.name, var.name
                                    ));
                                };
                                if arr.len() != tys.len() {
                                    return Err(format!(
                                        "variant `{}::{}` expects {} argument(s), got {}",
                                        en.name,
                                        var.name,
                                        tys.len(),
                                        arr.len()
                                    ));
                                }
                                let mut vals = Vec::with_capacity(tys.len());
                                for (item_json, raw_ty) in arr.iter().zip(tys.iter()) {
                                    let concrete_ty = substitute_type_expr(raw_ty, &type_subst);
                                    vals.push(wire_json_to_value(
                                        item_json,
                                        &concrete_ty,
                                        target_mod,
                                        program,
                                    )?);
                                }
                                EnumVariantKind::Tuple(vals)
                            }
                            vitro_syntax::VariantKind::Struct(sfields) => {
                                let JsonValue::Object(fobj) = payload else {
                                    return Err(format!(
                                        "expected object payload for enum variant `{}::{}`",
                                        en.name, var.name
                                    ));
                                };
                                let mut fvals = BTreeMap::new();
                                for sf in sfields {
                                    let concrete_ty = substitute_type_expr(&sf.ty, &type_subst);
                                    let Some(raw_fv) = fobj.get(&sf.name) else {
                                        return Err(format!(
                                            "missing field `{}` for variant `{}::{}`",
                                            sf.name, en.name, var.name
                                        ));
                                    };
                                    fvals.insert(
                                        sf.name.clone(),
                                        wire_json_to_value(raw_fv, &concrete_ty, target_mod, program)?,
                                    );
                                }
                                EnumVariantKind::Struct(fvals)
                            }
                        };
                        return Ok(Value::EnumVariant {
                            enum_name: en.name.clone(),
                            variant: var.name.clone(),
                            kind,
                        });
                    }
                    _ => {
                        return Err(format!(
                            "invalid JSON representation for enum `{}`: {}",
                            en.name,
                            json.to_compact_string()
                        ));
                    }
                }
            }
            if let Some((target_mod, alias)) = program.resolve_type_alias(mod_idx, name) {
                let type_subst: BTreeMap<String, TypeExpr> = alias
                    .type_params
                    .iter()
                    .zip(args.iter())
                    .map(|(tp, arg)| (tp.clone(), arg.clone()))
                    .collect();
                let target_ty = substitute_type_expr(&alias.base, &type_subst);
                return wire_json_to_value(json, &target_ty, target_mod, program);
            }
            Err(format!("unsupported decode target type `{name}`"))
        }
    }
}

fn substitute_type_expr(ty: &TypeExpr, subst: &BTreeMap<String, TypeExpr>) -> TypeExpr {
    match ty {
        TypeExpr::Named { name, args, span } => {
            if args.is_empty()
                && let Some(rep) = subst.get(name)
            {
                return rep.clone();
            }
            TypeExpr::Named {
                name: name.clone(),
                args: args
                    .iter()
                    .map(|a| substitute_type_expr(a, subst))
                    .collect(),
                span: *span,
            }
        }
        TypeExpr::Fn {
            params,
            return_type,
            span,
        } => TypeExpr::Fn {
            params: params
                .iter()
                .map(|p| substitute_type_expr(p, subst))
                .collect(),
            return_type: Box::new(substitute_type_expr(return_type, subst)),
            span: *span,
        },
        TypeExpr::DynTrait { .. } => ty.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_string_runs_preserve_unicode_and_reject_unescaped_control_bytes() {
        let text = "文🍀".repeat(4096);
        let raw = format!(r#"["{text}\n\uD83C\uDF40","二"]"#);
        let values = parse_json(&raw).unwrap();
        assert_eq!(
            values,
            JsonValue::Array(vec![
                JsonValue::String(format!("{text}\n🍀")),
                JsonValue::String("二".into()),
            ])
        );
        for bad in ["\"a\nb\"", "\"\0\"", "\"未结束", r#""\ud800x""#] {
            assert!(parse_json(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn json_value_roundtrips_with_escapes() {
        let mut inner = BTreeMap::new();
        inner.insert("msg".into(), JsonValue::String("line1\n\"quoted\"\\ok".into()));
        inner.insert("count".into(), JsonValue::Int(-42));
        inner.insert("flag".into(), JsonValue::Bool(true));
        inner.insert("none".into(), JsonValue::Null);
        let root = JsonValue::Object(inner);
        let s = root.to_pretty_string();
        let parsed = parse_json(&s).expect("parse pretty JSON");
        assert_eq!(parsed, root);
    }

    #[test]
    fn vitro_value_roundtrips_through_json() {
        let mut map = BTreeMap::new();
        map.insert(ValueKey::String("k".into()), Value::Int(9));
        let mut fields = BTreeMap::new();
        fields.insert("x".into(), Value::Bool(false));
        let values = vec![
            Value::Int(-7),
            Value::Float(3.5),
            Value::Bool(true),
            Value::String("hello\t\"world\"".into()),
            Value::bytes(vec![0x00, 0x7f, 0x80, 0xff]),
            Value::Unit,
            Value::list(vec![Value::Int(1), Value::Int(2)]),
            Value::map(map),
            Value::Struct {
                name: "S".into(),
                fields,
            },
            Value::EnumVariant {
                enum_name: "E".into(),
                variant: "V".into(),
                kind: EnumVariantKind::Tuple(vec![Value::String("a".into())]),
            },
            Value::Option(Some(Box::new(Value::Int(10)))),
            Value::Option(None),
            Value::Result(Ok(Box::new(Value::Unit))),
            Value::Result(Err(Box::new(Value::String("boom".into())))),
        ];

        for v in values {
            let j = value_to_json(&v);
            let round = json_to_value(&j).expect("roundtrip value");
            assert_eq!(round, v);
        }
    }

    #[test]
    fn json_object_and_field_extractors_handle_scalars_escapes_and_nested() {
        let raw = r#"{"title":"hi \"vitro\"\n","count":42,"ok":true,"empty":null,"nested":{"a":1},"arr":[1,2]}"#;
        let obj = json_parse_object_map(raw).expect("parse object");
        assert_eq!(obj.get("title").map(String::as_str), Some("hi \"vitro\"\n"));
        assert_eq!(obj.get("count").map(String::as_str), Some("42"));
        assert_eq!(obj.get("ok").map(String::as_str), Some("true"));
        assert_eq!(obj.get("empty").map(String::as_str), Some("null"));
        assert_eq!(obj.get("nested").map(String::as_str), Some("{\"a\":1}"));
        assert_eq!(obj.get("arr").map(String::as_str), Some("[1,2]"));

        assert_eq!(json_get_str(raw, "title").as_deref(), Some("hi \"vitro\"\n"));
        assert_eq!(json_get_str(raw, "count"), None);
        assert_eq!(json_get_int(raw, "count"), Some(42));
        assert_eq!(json_get_int(raw, "title"), None);
        assert!(json_parse_object_map("[1, 2]").is_err());
        assert!(json_parse_object_map("{bad").is_err());
    }
}
