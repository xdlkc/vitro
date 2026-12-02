pub const PRELUDE_HEADER: &str = r#"#![allow(
    unused_variables,
    dead_code,
    unused_mut,
    unused_parens,
    unused_imports,
    unused_assignments,
    unreachable_code,
    non_snake_case,
    non_camel_case_types
)]

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub trait VitroLen {
    fn __vt_len(&self) -> i64;
}

impl VitroLen for String {
    fn __vt_len(&self) -> i64 {
        self.len() as i64
    }
}

impl<T> VitroLen for Vec<T> {
    fn __vt_len(&self) -> i64 {
        self.len() as i64
    }
}

impl<K, V> VitroLen for BTreeMap<K, V> {
    fn __vt_len(&self) -> i64 {
        self.len() as i64
    }
}

pub trait VitroGet<Idx> {
    type Out;
    fn __vt_get(&self, idx: Idx) -> Self::Out;
}

impl<T: Clone> VitroGet<i64> for Vec<T> {
    type Out = Option<T>;
    fn __vt_get(&self, idx: i64) -> Option<T> {
        if idx < 0 {
            None
        } else {
            self.get(idx as usize).cloned()
        }
    }
}

impl<K: Ord, V: Clone> VitroGet<K> for BTreeMap<K, V> {
    type Out = Option<V>;
    fn __vt_get(&self, key: K) -> Option<V> {
        self.get(&key).cloned()
    }
}

pub trait VitroIndex<Idx> {
    type Out;
    fn __vt_index(&self, idx: Idx) -> Self::Out;
}

impl<T: Clone> VitroIndex<i64> for Vec<T> {
    type Out = T;
    fn __vt_index(&self, idx: i64) -> T {
        if idx < 0 {
            panic!("list index out of bounds: {}", idx);
        }
        self[idx as usize].clone()
    }
}

impl<K: Ord, V: Clone> VitroIndex<K> for BTreeMap<K, V> {
    type Out = Option<V>;
    fn __vt_index(&self, key: K) -> Option<V> {
        self.get(&key).cloned()
    }
}

pub trait VitroAdd<Rhs = Self> {
    type Out;
    fn __vt_add(self, rhs: Rhs) -> Self::Out;
}

impl VitroAdd<i64> for i64 {
    type Out = i64;
    fn __vt_add(self, rhs: i64) -> i64 {
        self + rhs
    }
}

impl VitroAdd<f64> for f64 {
    type Out = f64;
    fn __vt_add(self, rhs: f64) -> f64 {
        self + rhs
    }
}

impl VitroAdd<String> for String {
    type Out = String;
    fn __vt_add(self, rhs: String) -> String {
        let mut out = self;
        out.push_str(&rhs);
        out
    }
}

pub fn __vitro_assert(cond: bool, msg: String) {
    if !cond {
        panic!("{}", msg);
    }
}

pub fn __vitro_to_string<T: std::fmt::Display>(v: T) -> String {
    v.to_string()
}

pub fn __vitro_min(a: i64, b: i64) -> i64 {
    a.min(b)
}

pub fn __vitro_max(a: i64, b: i64) -> i64 {
    a.max(b)
}

pub fn __vt_list_push<T: Clone>(list: &[T], item: T) -> Vec<T> {
    let mut out = list.to_vec();
    out.push(item);
    out
}

pub fn __vt_map_set<K: Ord + Clone, V: Clone>(
    map: &BTreeMap<K, V>,
    key: K,
    val: V,
) -> BTreeMap<K, V> {
    let mut out = map.clone();
    out.insert(key, val);
    out
}

pub fn __vt_map_remove<K: Ord + Clone, V: Clone>(
    map: &BTreeMap<K, V>,
    key: K,
) -> BTreeMap<K, V> {
    let mut out = map.clone();
    out.remove(&key);
    out
}
"#;

pub fn builtin_capability_methods(cap: &str) -> Option<&'static [&'static str]> {
    match cap {
        "io" => Some(&["println"]),
        "sys_clock" => Some(&["now_ms"]),
        "fs" => Some(&["read_text", "write_text", "exists"]),
        "log" => Some(&["info", "warn"]),
        "json" => Some(&["stringify_str", "stringify_int", "pair", "object"]),
        "http" => Some(&["get", "respond_once"]),
        _ => None,
    }
}

pub const BUILTIN_CAP_IO_BODY: &str = r#"    pub fn println(msg: String) {
        println!("{}", msg);
    }"#;

pub const BUILTIN_CAP_SYS_CLOCK_BODY: &str = r#"    pub fn now_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }"#;

pub const BUILTIN_CAP_FS_BODY: &str = r#"    pub fn read_text(path: String) -> Result<String, String> {
        std::fs::read_to_string(&path).map_err(|e| e.to_string())
    }
    pub fn write_text(path: String, content: String) -> Result<(), String> {
        std::fs::write(&path, content.as_bytes()).map_err(|e| e.to_string())
    }
    pub fn exists(path: String) -> bool {
        std::path::Path::new(&path).exists()
    }"#;

pub const BUILTIN_CAP_LOG_BODY: &str = r#"    pub fn info(event: String, detail: String) {
        eprintln!("[INFO] {}: {}", event, detail);
    }
    pub fn warn(event: String, detail: String) {
        eprintln!("[WARN] {}: {}", event, detail);
    }"#;

pub const BUILTIN_CAP_JSON_BODY: &str = r#"    pub fn stringify_str(s: String) -> String {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('"');
        for ch in s.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\x08' => out.push_str("\\b"),
                '\x0c' => out.push_str("\\f"),
                c if (c as u32) < 0x20 => {
                    out.push_str(&format!("\\u{:04x}", c as u32));
                }
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }
    pub fn stringify_int(n: i64) -> String {
        n.to_string()
    }
    pub fn pair(k: String, v: String) -> String {
        format!("{}:{}", stringify_str(k), v)
    }
    pub fn object(pairs: Vec<String>) -> String {
        format!("{{{}}}", pairs.join(","))
    }"#;

pub const BUILTIN_CAP_HTTP_BODY: &str = r#"    pub fn get(url: String) -> Result<String, String> {
        let rest = url
            .strip_prefix("http://")
            .ok_or_else(|| "only http:// URLs are supported".to_string())?;
        let (authority, path) = match rest.find('/') {
            Some(idx) => (&rest[..idx], &rest[idx..]),
            None => (rest, "/"),
        };
        if authority.is_empty() {
            return Err("missing host in URL".to_string());
        }
        let addr = if authority.contains(':') {
            authority.to_string()
        } else {
            format!("{}:80", authority)
        };
        let mut stream = TcpStream::connect(&addr).map_err(|e| e.to_string())?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            path, authority
        );
        stream
            .write_all(req.as_bytes())
            .map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())?;
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&raw);
        if let Some(pos) = text.find("\r\n\r\n") {
            Ok(text[pos + 4..].to_string())
        } else if let Some(pos) = text.find("\n\n") {
            Ok(text[pos + 2..].to_string())
        } else {
            Ok(text.into_owned())
        }
    }
    pub fn respond_once(port: i64, status: i64, body: String) -> Result<String, String> {
        if !(1..=65535).contains(&port) {
            return Err(format!("invalid port: {}", port));
        }
        let listener =
            TcpListener::bind(format!("127.0.0.1:{}", port)).map_err(|e| e.to_string())?;
        let (mut stream, _) = listener.accept().map_err(|e| e.to_string())?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let mut buf = [0u8; 4096];
        let mut req = Vec::new();
        loop {
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    req.extend_from_slice(&buf[..n]);
                    if req.windows(4).any(|w| w == b"\r\n\r\n")
                        || req.windows(2).any(|w| w == b"\n\n")
                        || req.len() >= 65536
                    {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let reason = match status {
            200 => "OK",
            201 => "Created",
            204 => "No Content",
            400 => "Bad Request",
            404 => "Not Found",
            500 => "Internal Server Error",
            _ => "OK",
        };
        let resp = format!(
            "HTTP/1.1 {} {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            status,
            reason,
            body.len(),
            body
        );
        stream
            .write_all(resp.as_bytes())
            .map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())?;
        let req_text = String::from_utf8_lossy(&req);
        let first_line = req_text.lines().next().unwrap_or("").trim().to_string();
        Ok(first_line)
    }"#;
