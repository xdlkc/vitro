use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::error::{RuntimeError, RuntimeErrorKind};
use crate::value::{EnumVariantKind, Value, ValueKey};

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
                let s = std::str::from_utf8(&self.bytes[self.pos..]).map_err(|_| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "invalid UTF-8 in JSON")
                })?;
                let ch = s.chars().next().ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::InvalidTrace, "unterminated string")
                })?;
                out.push(ch);
                self.pos += ch.len_utf8();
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
            Ok(Value::List(out))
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
            Ok(Value::Map(map))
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

#[cfg(test)]
mod tests {
    use super::*;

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
            Value::Unit,
            Value::List(vec![Value::Int(1), Value::Int(2)]),
            Value::Map(map),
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
