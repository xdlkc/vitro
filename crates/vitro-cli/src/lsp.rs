use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use vitro_check::{
    Diagnostic, Fix, Severity, check_program, check_source, load_program, query_module,
};
use vitro_edit::{apply_add_effect, format_source};
use vitro_syntax::{Item, Span, parse_module};
use vitro_vm::json::{JsonValue, parse_json};

pub fn run_cmd_lsp(args: &[String]) -> ExitCode {
    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("USAGE: vitro lsp [--stdio]\n\nStarts a pure-std Language Server Protocol (LSP) server over stdio.");
                return ExitCode::SUCCESS;
            }
            "--stdio" => {}
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro lsp`");
                return ExitCode::from(2);
            }
            other => {
                eprintln!("error: unexpected argument `{other}` for `vitro lsp`");
                return ExitCode::from(2);
            }
        }
    }

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());

    let mut server = LspServer::new();
    let code = server.run(&mut reader, &mut writer);
    ExitCode::from(code)
}

struct LspServer {
    documents: HashMap<String, String>,
    shutdown_requested: bool,
}

impl LspServer {
    fn new() -> Self {
        Self {
            documents: HashMap::new(),
            shutdown_requested: false,
        }
    }

    fn run<R: BufRead, W: Write>(&mut self, reader: &mut R, writer: &mut W) -> u8 {
        loop {
            let msg_text = match read_framed_message(reader) {
                Ok(Some(text)) => text,
                Ok(None) => break,
                Err(_) => return 1,
            };

            let Ok(msg) = parse_json(&msg_text) else {
                continue;
            };
            let Some(obj) = as_object(&msg) else {
                continue;
            };

            let id = obj.get("id").cloned();
            let method = obj
                .get("method")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let params = obj.get("params");

            match method {
                "exit" => {
                    return if self.shutdown_requested { 0 } else { 1 };
                }
                "initialize" => {
                    let result = json_obj(vec![
                        (
                            "capabilities",
                            json_obj(vec![
                                ("textDocumentSync", JsonValue::Int(1)),
                                ("hoverProvider", JsonValue::Bool(true)),
                                ("definitionProvider", JsonValue::Bool(true)),
                                ("documentSymbolProvider", JsonValue::Bool(true)),
                                ("documentFormattingProvider", JsonValue::Bool(true)),
                                ("codeActionProvider", JsonValue::Bool(true)),
                                (
                                    "completionProvider",
                                    json_obj(vec![(
                                        "triggerCharacters",
                                        JsonValue::Array(vec![
                                            JsonValue::String(".".to_string()),
                                            JsonValue::String(":".to_string()),
                                        ]),
                                    )]),
                                ),
                            ]),
                        ),
                        (
                            "serverInfo",
                            json_obj(vec![
                                ("name", JsonValue::String("vitro-lsp".to_string())),
                                (
                                    "version",
                                    JsonValue::String(env!("CARGO_PKG_VERSION").to_string()),
                                ),
                            ]),
                        ),
                    ]);
                    if let Some(req_id) = id {
                        let _ = send_response(writer, req_id, result);
                    }
                }
                "initialized" => {}
                "shutdown" => {
                    self.shutdown_requested = true;
                    if let Some(req_id) = id {
                        let _ = send_response(writer, req_id, JsonValue::Null);
                    }
                }
                "textDocument/didOpen" => {
                    if let Some(td) = params.and_then(as_object).and_then(|p| p.get("textDocument"))
                        && let Some(td_obj) = as_object(td)
                        && let (Some(uri), Some(text)) = (
                            td_obj.get("uri").and_then(|v| v.as_str()),
                            td_obj.get("text").and_then(|v| v.as_str()),
                        )
                    {
                        let uri_s = uri.to_string();
                        self.documents.insert(uri_s.clone(), text.to_string());
                        let diags = self.diagnose_uri(&uri_s);
                        let _ = publish_diagnostics(writer, &uri_s, &diags);
                    }
                }
                "textDocument/didChange" => {
                    if let Some(p_obj) = params.and_then(as_object)
                        && let Some(uri) = p_obj
                            .get("textDocument")
                            .and_then(as_object)
                            .and_then(|t| t.get("uri"))
                            .and_then(|v| v.as_str())
                        && let Some(JsonValue::Array(changes)) = p_obj.get("contentChanges")
                        && let Some(last_change) = changes.last().and_then(as_object)
                        && let Some(text) = last_change.get("text").and_then(|v| v.as_str())
                    {
                        let uri_s = uri.to_string();
                        self.documents.insert(uri_s.clone(), text.to_string());
                        let diags = self.diagnose_uri(&uri_s);
                        let _ = publish_diagnostics(writer, &uri_s, &diags);
                    }
                }
                "textDocument/didSave" => {
                    if let Some(p_obj) = params.and_then(as_object)
                        && let Some(uri) = p_obj
                            .get("textDocument")
                            .and_then(as_object)
                            .and_then(|t| t.get("uri"))
                            .and_then(|v| v.as_str())
                    {
                        if let Some(text) = p_obj.get("text").and_then(|v| v.as_str()) {
                            self.documents.insert(uri.to_string(), text.to_string());
                        }
                        let diags = self.diagnose_uri(uri);
                        let _ = publish_diagnostics(writer, uri, &diags);
                    }
                }
                "textDocument/didClose" => {
                    if let Some(uri) = params
                        .and_then(as_object)
                        .and_then(|p| p.get("textDocument"))
                        .and_then(as_object)
                        .and_then(|t| t.get("uri"))
                        .and_then(|v| v.as_str())
                    {
                        self.documents.remove(uri);
                        let _ = publish_diagnostics(writer, uri, &[]);
                    }
                }
                "textDocument/hover" => {
                    let result = params
                        .and_then(|p| self.handle_hover(p))
                        .unwrap_or(JsonValue::Null);
                    if let Some(req_id) = id {
                        let _ = send_response(writer, req_id, result);
                    }
                }
                "textDocument/definition" => {
                    let result = params
                        .and_then(|p| self.handle_definition(p))
                        .unwrap_or(JsonValue::Null);
                    if let Some(req_id) = id {
                        let _ = send_response(writer, req_id, result);
                    }
                }
                "textDocument/completion" => {
                    let result = params
                        .map(|p| self.handle_completion(p))
                        .unwrap_or_else(|| JsonValue::Array(Vec::new()));
                    if let Some(req_id) = id {
                        let _ = send_response(writer, req_id, result);
                    }
                }
                "textDocument/documentSymbol" => {
                    let result = params
                        .map(|p| self.handle_document_symbol(p))
                        .unwrap_or_else(|| JsonValue::Array(Vec::new()));
                    if let Some(req_id) = id {
                        let _ = send_response(writer, req_id, result);
                    }
                }
                "textDocument/formatting" => {
                    let result = params
                        .map(|p| self.handle_formatting(p))
                        .unwrap_or_else(|| JsonValue::Array(Vec::new()));
                    if let Some(req_id) = id {
                        let _ = send_response(writer, req_id, result);
                    }
                }
                "textDocument/codeAction" => {
                    let result = params
                        .map(|p| self.handle_code_action(p))
                        .unwrap_or_else(|| JsonValue::Array(Vec::new()));
                    if let Some(req_id) = id {
                        let _ = send_response(writer, req_id, result);
                    }
                }
                _ => {
                    if let Some(req_id) = id {
                        let _ = send_error(
                            writer,
                            req_id,
                            -32601,
                            &format!("method not supported: {method}"),
                        );
                    }
                }
            }
        }
        0
    }

    fn doc_text(&self, uri: &str) -> Option<String> {
        if let Some(t) = self.documents.get(uri) {
            return Some(t.clone());
        }
        let path = uri_to_path(uri)?;
        fs::read_to_string(path).ok()
    }

    fn diagnose_uri(&self, uri: &str) -> Vec<Diagnostic> {
        let Some(text) = self.doc_text(uri) else {
            return Vec::new();
        };
        let path = uri_to_path(uri);
        let file_label = path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| uri.to_string());

        if let Some(ref file_path) = path
            && let Some(proj_root) = find_project_root(file_path)
            && let Ok(mut loaded) = load_program(&proj_root)
            && let Ok(canon_file) = fs::canonicalize(file_path)
        {
            let mut replaced = false;
            for lm in &mut loaded.modules {
                if let Ok(canon_mod) = fs::canonicalize(&lm.file)
                    && canon_mod == canon_file
                    && let Ok(parsed) = parse_module(&text)
                {
                    lm.module = parsed;
                    replaced = true;
                    break;
                }
            }
            if replaced {
                let report = check_program(&loaded);
                let target_strs = [
                    file_path.display().to_string(),
                    canon_file.display().to_string(),
                ];
                let mut filtered: Vec<Diagnostic> = report
                    .diagnostics
                    .into_iter()
                    .filter(|d| {
                        target_strs.iter().any(|t| t == &d.file)
                            || fs::canonicalize(&d.file)
                                .map(|c| c == canon_file)
                                .unwrap_or(false)
                    })
                    .collect();
                for d in &mut filtered {
                    d.file = file_label.clone();
                }
                return filtered;
            }
            let _ = &loaded;
        }

        check_source(&file_label, &text)
    }

    fn handle_hover(&self, params: &JsonValue) -> Option<JsonValue> {
        let (uri, line, character) = extract_text_doc_pos(params)?;
        let text = self.doc_text(&uri)?;
        let word = word_at_position(&text, line, character)?;

        if let Some(doc) = builtin_hover_doc(&word) {
            return Some(json_obj(vec![(
                "contents",
                json_obj(vec![
                    ("kind", JsonValue::String("markdown".to_string())),
                    ("value", JsonValue::String(doc)),
                ]),
            )]));
        }

        let module = parse_module(&text).ok()?;
        let report = query_module(&uri, &module, Some(&word));
        let entry = report
            .symbols
            .into_iter()
            .find(|s| s.name == word)?;

        let mut md = format!("```vitro\n{}\n```", entry.signature);
        if !entry.effects.is_empty() {
            md.push_str(&format!("\n\n**Effects:** `{}`", entry.effects.join(", ")));
        }
        if entry.contracts > 0 {
            md.push_str(&format!("\n\n**Contracts:** {}", entry.contracts));
        }
        if !entry.members.is_empty() {
            md.push_str("\n\n**Members:**\n");
            for m in &entry.members {
                md.push_str(&format!("- `{m}`\n"));
            }
        }
        Some(json_obj(vec![(
            "contents",
            json_obj(vec![
                ("kind", JsonValue::String("markdown".to_string())),
                ("value", JsonValue::String(md)),
            ]),
        )]))
    }

    fn handle_definition(&self, params: &JsonValue) -> Option<JsonValue> {
        let (uri, line, character) = extract_text_doc_pos(params)?;
        let text = self.doc_text(&uri)?;
        let word = word_at_position(&text, line, character)?;

        if let Ok(module) = parse_module(&text)
            && let Some(span) = find_item_span(&module.items, &word)
        {
            return Some(json_obj(vec![
                ("uri", JsonValue::String(uri)),
                ("range", span_to_lsp_range(span)),
            ]));
        }

        if let Some(file_path) = uri_to_path(&uri)
            && let Some(proj_root) = find_project_root(&file_path)
            && let Ok(loaded) = load_program(&proj_root)
        {
            for lm in &loaded.modules {
                if let Some(span) = find_item_span(&lm.module.items, &word) {
                    return Some(json_obj(vec![
                        (
                            "uri",
                            JsonValue::String(path_to_uri(Path::new(&lm.file))),
                        ),
                        ("range", span_to_lsp_range(span)),
                    ]));
                }
            }
        }
        None
    }

    fn handle_document_symbol(&self, params: &JsonValue) -> JsonValue {
        let Some(uri) = params
            .as_object()
            .and_then(|p| p.get("textDocument"))
            .and_then(as_object)
            .and_then(|t| t.get("uri"))
            .and_then(|v| v.as_str())
        else {
            return JsonValue::Array(Vec::new());
        };
        let Some(text) = self.doc_text(uri) else {
            return JsonValue::Array(Vec::new());
        };
        let Ok(module) = parse_module(&text) else {
            return JsonValue::Array(Vec::new());
        };

        let mut symbols = Vec::new();
        for item in &module.items {
            let (name, kind_num, detail, span) = match item {
                Item::Function(f) => (
                    f.name.clone(),
                    12i64,
                    format!("fn {}", f.name),
                    f.span,
                ),
                Item::Struct(s) => (s.name.clone(), 23, format!("struct {}", s.name), s.span),
                Item::Enum(e) => (e.name.clone(), 10, format!("enum {}", e.name), e.span),
                Item::Trait(t) => (t.name.clone(), 11, format!("trait {}", t.name), t.span),
                Item::Capability(c) => (
                    c.name.clone(),
                    2,
                    format!("capability {}", c.name),
                    c.span,
                ),
                Item::TypeAlias(ta) => (
                    ta.name.clone(),
                    26,
                    format!("type {}", ta.name),
                    ta.span,
                ),
                Item::Test(t) => (t.name.clone(), 12, format!("test \"{}\"", t.name), t.span),
                Item::Impl(im) => {
                    let label = match &im.trait_name {
                        Some(tr) => format!("impl {}", tr.join("::")),
                        None => "impl".to_string(),
                    };
                    (label.clone(), 11, label, im.span)
                }
                Item::Import(_) | Item::Mock(_) => continue,
            };
            let range = span_to_lsp_range(span);
            symbols.push(json_obj(vec![
                ("name", JsonValue::String(name)),
                ("detail", JsonValue::String(detail)),
                ("kind", JsonValue::Int(kind_num)),
                ("range", range.clone()),
                ("selectionRange", range),
            ]));
        }
        JsonValue::Array(symbols)
    }

    fn handle_completion(&self, params: &JsonValue) -> JsonValue {
        let mut items = Vec::new();
        if let Some((uri, line, character)) = extract_text_doc_pos(params)
            && let Some(text) = self.doc_text(&uri)
        {
            if let Some(cap_prefix) = capability_dot_prefix(&text, line, character)
                && let Some(methods) = builtin_capability_methods(&cap_prefix)
            {
                for (m_name, detail) in methods {
                    items.push(completion_item(m_name, 2, detail));
                }
                return JsonValue::Array(items);
            }

            if let Ok(module) = parse_module(&text) {
                let report = query_module(&uri, &module, None);
                for sym in report.symbols {
                    let kind = match sym.kind {
                        "function" => 3,
                        "struct" => 22,
                        "enum" => 13,
                        "trait" => 8,
                        "capability" => 9,
                        "type" => 25,
                        _ => 1,
                    };
                    items.push(completion_item(&sym.name, kind, &sym.signature));
                }
            }
        }

        for (cap, desc) in [
            ("io", "Standard I/O capability"),
            ("fs", "Filesystem capability"),
            ("json", "Structured JSON encode/decode/query"),
            ("http", "Synchronous HTTP/HTTPS client & server"),
            ("async_io", "Asynchronous I/O and Future combinators"),
            ("sqlite", "SQLite embedded relational database"),
            ("pg", "PostgreSQL wire protocol v3 client"),
            ("task", "Structured threads and parallel_map"),
            ("env", "Process arguments & environment"),
            ("sys_clock", "System clock capability"),
            ("clock", "Deterministic clock capability"),
            ("hash", "SHA-256 hashing capability"),
            ("rand", "Randomness capability"),
            ("log", "Structured logging capability"),
        ] {
            items.push(completion_item(cap, 9, desc));
        }

        for kw in [
            "module", "import", "pub", "capability", "type", "struct", "enum", "trait", "dyn",
            "impl", "async", "await", "fn", "effects", "requires", "ensures", "let", "mut",
            "if", "else", "match", "while", "for", "in", "break", "continue", "return", "test",
            "mock",
        ] {
            items.push(completion_item(kw, 14, "Vitro keyword"));
        }

        JsonValue::Array(items)
    }

    fn handle_formatting(&self, params: &JsonValue) -> JsonValue {
        let Some(uri) = params
            .as_object()
            .and_then(|p| p.get("textDocument"))
            .and_then(as_object)
            .and_then(|t| t.get("uri"))
            .and_then(|v| v.as_str())
        else {
            return JsonValue::Array(Vec::new());
        };
        let Some(text) = self.doc_text(uri) else {
            return JsonValue::Array(Vec::new());
        };
        let Ok(formatted) = format_source(&text) else {
            return JsonValue::Array(Vec::new());
        };
        if formatted == text {
            return JsonValue::Array(Vec::new());
        }
        JsonValue::Array(vec![full_doc_text_edit(&text, &formatted)])
    }

    fn handle_code_action(&self, params: &JsonValue) -> JsonValue {
        let Some(p_obj) = params.as_object() else {
            return JsonValue::Array(Vec::new());
        };
        let Some(uri) = p_obj
            .get("textDocument")
            .and_then(as_object)
            .and_then(|t| t.get("uri"))
            .and_then(|v| v.as_str())
        else {
            return JsonValue::Array(Vec::new());
        };
        let Some(text) = self.doc_text(uri) else {
            return JsonValue::Array(Vec::new());
        };
        let req_range = p_obj.get("range").and_then(parse_lsp_range);
        let file_label = uri_to_path(uri)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| uri.to_string());

        let diags = self.diagnose_uri(uri);
        let mut actions = Vec::new();
        for diag in diags {
            let Some(Fix::AddEffect { target_fn, effect }) = diag.fix else {
                continue;
            };
            if let Some((rs, re)) = req_range
                && !spans_overlap(diag.span, rs, re)
            {
                continue;
            }
            let res = apply_add_effect(&file_label, &text, &target_fn, &effect);
            if res.ok
                && let Some(updated_src) = res.formatted_source
            {
                let mut changes = BTreeMap::new();
                changes.insert(
                    uri.to_string(),
                    JsonValue::Array(vec![full_doc_text_edit(&text, &updated_src)]),
                );
                actions.push(json_obj(vec![
                    (
                        "title",
                        JsonValue::String(format!(
                            "Add effect `{effect}` to `{target_fn}`"
                        )),
                    ),
                    ("kind", JsonValue::String("quickfix".to_string())),
                    (
                        "edit",
                        json_obj(vec![("changes", JsonValue::Object(changes))]),
                    ),
                ]));
            }
        }
        JsonValue::Array(actions)
    }
}

fn as_object(val: &JsonValue) -> Option<&BTreeMap<String, JsonValue>> {
    match val {
        JsonValue::Object(map) => Some(map),
        _ => None,
    }
}

pub(crate) fn read_framed_message<R: BufRead>(reader: &mut R) -> io::Result<Option<String>> {
    let mut content_length: Option<usize> = None;
    loop {
        let mut line = String::new();
        let bytes = reader.read_line(&mut line)?;
        if bytes == 0 {
            return Ok(None);
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, val)) = trimmed.split_once(':')
            && name.trim().eq_ignore_ascii_case("content-length")
            && let Ok(len) = val.trim().parse::<usize>()
        {
            content_length = Some(len);
        }
    }
    let Some(len) = content_length else {
        return Ok(None);
    };
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    let text = String::from_utf8(buf)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(Some(text))
}

pub(crate) fn write_framed_message<W: Write>(
    writer: &mut W,
    payload: &JsonValue,
) -> io::Result<()> {
    let body = json_encode(payload);
    write!(writer, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    writer.flush()
}

fn send_response<W: Write>(writer: &mut W, id: JsonValue, result: JsonValue) -> io::Result<()> {
    let mut map = BTreeMap::new();
    map.insert("jsonrpc".to_string(), JsonValue::String("2.0".to_string()));
    map.insert("id".to_string(), id);
    map.insert("result".to_string(), result);
    write_framed_message(writer, &JsonValue::Object(map))
}

fn send_error<W: Write>(
    writer: &mut W,
    id: JsonValue,
    code: i64,
    message: &str,
) -> io::Result<()> {
    let mut map = BTreeMap::new();
    map.insert("jsonrpc".to_string(), JsonValue::String("2.0".to_string()));
    map.insert("id".to_string(), id);
    map.insert(
        "error".to_string(),
        json_obj(vec![
            ("code", JsonValue::Int(code)),
            ("message", JsonValue::String(message.to_string())),
        ]),
    );
    write_framed_message(writer, &JsonValue::Object(map))
}

fn publish_diagnostics<W: Write>(
    writer: &mut W,
    uri: &str,
    diags: &[Diagnostic],
) -> io::Result<()> {
    let items: Vec<JsonValue> = diags
        .iter()
        .map(|d| {
            let sev = match d.severity {
                Severity::Error => 1,
                Severity::Warning => 2,
            };
            let mut message = d.message.clone();
            if let Some(hint) = &d.hint {
                message.push_str("\nhint: ");
                message.push_str(hint);
            }
            json_obj(vec![
                ("range", span_to_lsp_range(d.span)),
                ("severity", JsonValue::Int(sev)),
                ("code", JsonValue::String(d.code.to_string())),
                ("source", JsonValue::String("vitro".to_string())),
                ("message", JsonValue::String(message)),
            ])
        })
        .collect();

    let payload = json_obj(vec![
        ("jsonrpc", JsonValue::String("2.0".to_string())),
        (
            "method",
            JsonValue::String("textDocument/publishDiagnostics".to_string()),
        ),
        (
            "params",
            json_obj(vec![
                ("uri", JsonValue::String(uri.to_string())),
                ("diagnostics", JsonValue::Array(items)),
            ]),
        ),
    ]);
    write_framed_message(writer, &payload)
}

fn span_to_lsp_range(span: Span) -> JsonValue {
    let start_line = span.line.saturating_sub(1) as i64;
    let start_char = span.col.saturating_sub(1) as i64;
    let end_line = span.end_line.saturating_sub(1).max(span.line.saturating_sub(1)) as i64;
    let end_char = span.end_col.saturating_sub(1) as i64;
    let adjusted_end_char = if end_line == start_line && end_char <= start_char {
        start_char + 1
    } else {
        end_char
    };
    json_obj(vec![
        (
            "start",
            json_obj(vec![
                ("line", JsonValue::Int(start_line)),
                ("character", JsonValue::Int(start_char)),
            ]),
        ),
        (
            "end",
            json_obj(vec![
                ("line", JsonValue::Int(end_line)),
                ("character", JsonValue::Int(adjusted_end_char)),
            ]),
        ),
    ])
}

fn full_doc_text_edit(old_text: &str, new_text: &str) -> JsonValue {
    let (end_line, end_char) = text_end_position(old_text);
    json_obj(vec![
        (
            "range",
            json_obj(vec![
                (
                    "start",
                    json_obj(vec![
                        ("line", JsonValue::Int(0)),
                        ("character", JsonValue::Int(0)),
                    ]),
                ),
                (
                    "end",
                    json_obj(vec![
                        ("line", JsonValue::Int(end_line as i64)),
                        ("character", JsonValue::Int(end_char as i64)),
                    ]),
                ),
            ]),
        ),
        ("newText", JsonValue::String(new_text.to_string())),
    ])
}

fn text_end_position(text: &str) -> (usize, usize) {
    let mut lines = text.split('\n');
    let mut line_idx = 0usize;
    let mut last_len = 0usize;
    while let Some(seg) = lines.next() {
        last_len = seg.trim_end_matches('\r').chars().count();
        if lines.clone().next().is_some() {
            line_idx += 1;
        }
    }
    (line_idx, last_len)
}

fn parse_lsp_range(val: &JsonValue) -> Option<((usize, usize), (usize, usize))> {
    let obj = as_object(val)?;
    let start = as_object(obj.get("start")?)?;
    let end = as_object(obj.get("end")?)?;
    let sl = match start.get("line")? {
        JsonValue::Int(n) => (*n).max(0) as usize,
        _ => return None,
    };
    let sc = match start.get("character")? {
        JsonValue::Int(n) => (*n).max(0) as usize,
        _ => return None,
    };
    let el = match end.get("line")? {
        JsonValue::Int(n) => (*n).max(0) as usize,
        _ => return None,
    };
    let ec = match end.get("character")? {
        JsonValue::Int(n) => (*n).max(0) as usize,
        _ => return None,
    };
    Some(((sl, sc), (el, ec)))
}

fn spans_overlap(span: Span, req_start: (usize, usize), req_end: (usize, usize)) -> bool {
    let d_start = (
        span.line.saturating_sub(1),
        span.col.saturating_sub(1),
    );
    let d_end = (
        span.end_line.saturating_sub(1).max(d_start.0),
        span.end_col.saturating_sub(1),
    );
    !(d_end < req_start || req_end < d_start)
}

fn extract_text_doc_pos(params: &JsonValue) -> Option<(String, usize, usize)> {
    let p_obj = as_object(params)?;
    let uri = p_obj
        .get("textDocument")
        .and_then(as_object)
        .and_then(|t| t.get("uri"))
        .and_then(|v| v.as_str())?
        .to_string();
    let pos = p_obj.get("position").and_then(as_object)?;
    let line = match pos.get("line")? {
        JsonValue::Int(n) => (*n).max(0) as usize,
        _ => return None,
    };
    let ch = match pos.get("character")? {
        JsonValue::Int(n) => (*n).max(0) as usize,
        _ => return None,
    };
    Some((uri, line, ch))
}

fn word_at_position(text: &str, line: usize, character: usize) -> Option<String> {
    let target_line = text.lines().nth(line)?;
    let chars: Vec<char> = target_line.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut idx = character.min(chars.len().saturating_sub(1));
    if !is_ident_char(chars[idx]) && idx > 0 && is_ident_char(chars[idx - 1]) {
        idx -= 1;
    }
    if !is_ident_char(chars[idx]) {
        return None;
    }
    let mut start = idx;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = idx + 1;
    while end < chars.len() && is_ident_char(chars[end]) {
        end += 1;
    }
    Some(chars[start..end].iter().collect())
}

fn capability_dot_prefix(text: &str, line: usize, character: usize) -> Option<String> {
    let target_line = text.lines().nth(line)?;
    let prefix: String = target_line.chars().take(character).collect();
    let dot_idx = prefix.rfind('.')?;
    let before = prefix[..dot_idx].trim_end();
    let ident: String = before
        .chars()
        .rev()
        .take_while(|c| is_ident_char(*c))
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if ident.is_empty() {
        None
    } else {
        Some(ident)
    }
}

fn is_ident_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn find_item_span(items: &[Item], name: &str) -> Option<Span> {
    for item in items {
        match item {
            Item::Function(f) if f.name == name => return Some(f.span),
            Item::Struct(s) if s.name == name => return Some(s.span),
            Item::Enum(e) if e.name == name => return Some(e.span),
            Item::Trait(t) if t.name == name => return Some(t.span),
            Item::Capability(c) if c.name == name => return Some(c.span),
            Item::TypeAlias(ta) if ta.name == name => return Some(ta.span),
            _ => {}
        }
    }
    None
}

fn find_project_root(file_path: &Path) -> Option<PathBuf> {
    let mut cur = file_path.parent()?;
    loop {
        if cur.join("vitro.toml").is_file() {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
}

fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let decoded = percent_decode(rest);
    Some(PathBuf::from(decoded))
}

fn path_to_uri(path: &Path) -> String {
    let abs = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    format!("file://{}", abs.to_string_lossy())
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn completion_item(label: &str, kind: i64, detail: &str) -> JsonValue {
    json_obj(vec![
        ("label", JsonValue::String(label.to_string())),
        ("kind", JsonValue::Int(kind)),
        ("detail", JsonValue::String(detail.to_string())),
    ])
}

fn builtin_hover_doc(word: &str) -> Option<String> {
    match word {
        "json" => Some("`capability json` — Structured JSON codec (`encode`, `encode_pretty`, `decode::<T>`, `parse_object`, `parse_list`, `get_str`, `get_int`, `get_bool`, `get_float`, `get_path`)".to_string()),
        "http" => Some("`capability http` — Synchronous HTTP/HTTPS (`get`, `post`, `request`, `serve`, `respond_once`) `[net.connect / net.bind]`".to_string()),
        "async_io" => Some("`capability async_io` — Async I/O & futures (`sleep_ms`, `yield_now`, `read_text`, `write_text`, `http_get`, `http_post`, `http_request`, `http_serve`, `join_all`, `race`, `block_on`)".to_string()),
        "sqlite" => Some("`capability sqlite` — SQLite embedded DB (`query`, `query_params`, `exec`, `exec_params`) `[db.read / db.write]`".to_string()),
        "pg" => Some("`capability pg` — Pure-std PostgreSQL wire protocol v3 client (`query`, `query_params`, `exec`, `exec_params`) `[db.read / db.write]`".to_string()),
        "dyn" => Some("Keyword `dyn Trait` — Heap-allocated trait object (`Arc<dyn Trait + Send + Sync>`) for heterogeneous dispatch".to_string()),
        _ => None,
    }
}

fn builtin_capability_methods(cap: &str) -> Option<&'static [(&'static str, &'static str)]> {
    match cap {
        "io" => Some(&[("println", "fn println(msg: String) effects [io.write]")]),
        "fs" => Some(&[
            ("read_text", "fn read_text(path: String) -> Result<String, String> effects [fs.read]"),
            ("write_text", "fn write_text(path: String, content: String) -> Result<Unit, String> effects [fs.write]"),
            ("exists", "fn exists(path: String) -> Bool effects [fs.read]"),
        ]),
        "json" => Some(&[
            ("encode", "fn encode<T>(val: T) -> String"),
            ("encode_pretty", "fn encode_pretty<T>(val: T) -> String"),
            ("decode", "fn decode<T>(raw: String) -> Result<T, String>"),
            ("parse_object", "fn parse_object(raw: String) -> Result<Map<String, String>, String>"),
            ("parse_list", "fn parse_list(raw: String) -> Result<List<String>, String>"),
            ("get_str", "fn get_str(raw: String, key: String) -> Option<String>"),
            ("get_int", "fn get_int(raw: String, key: String) -> Option<Int>"),
            ("get_bool", "fn get_bool(raw: String, key: String) -> Option<Bool>"),
            ("get_float", "fn get_float(raw: String, key: String) -> Option<Float>"),
            ("get_path", "fn get_path(raw: String, path: String) -> Option<String>"),
        ]),
        "http" => Some(&[
            ("get", "fn get(url: String) -> Result<String, String> effects [net.connect]"),
            ("post", "fn post(url: String, body: String) -> Result<String, String> effects [net.connect]"),
            ("request", "fn request(method: String, url: String, headers: Map<String, String>, body: String) -> Result<Map<String, String>, String> effects [net.connect]"),
            ("serve", "fn serve(port: Int, max_requests: Int, handler: Fn(String, String, String) -> (Int, String)) -> Result<Int, String> effects [net.bind]"),
            ("respond_once", "fn respond_once(port: Int, status: Int, body: String) -> Result<String, String> effects [net.bind]"),
        ]),
        "sqlite" => Some(&[
            ("query", "fn query(db: String, sql: String) -> Result<List<Map<String, String>>, String> effects [db.read]"),
            ("query_params", "fn query_params(db: String, sql: String, params: List<String>) -> Result<List<Map<String, String>>, String> effects [db.read]"),
            ("exec", "fn exec(db: String, sql: String) -> Result<Int, String> effects [db.write]"),
            ("exec_params", "fn exec_params(db: String, sql: String, params: List<String>) -> Result<Int, String> effects [db.write]"),
        ]),
        "pg" => Some(&[
            ("query", "fn query(url: String, sql: String) -> Result<List<Map<String, String>>, String> effects [db.read]"),
            ("query_params", "fn query_params(url: String, sql: String, params: List<String>) -> Result<List<Map<String, String>>, String> effects [db.read]"),
            ("exec", "fn exec(url: String, sql: String) -> Result<Int, String> effects [db.write]"),
            ("exec_params", "fn exec_params(url: String, sql: String, params: List<String>) -> Result<Int, String> effects [db.write]"),
        ]),
        "async_io" => Some(&[
            ("sleep_ms", "fn sleep_ms(ms: Int) -> Future<Unit> effects [async.io]"),
            ("yield_now", "fn yield_now() -> Future<Unit> effects [async.io]"),
            ("read_text", "fn read_text(path: String) -> Future<Result<String, String>> effects [async.io, fs.read]"),
            ("write_text", "fn write_text(path: String, content: String) -> Future<Result<Unit, String>> effects [async.io, fs.write]"),
            ("http_get", "fn http_get(url: String) -> Future<Result<String, String>> effects [async.io, net.connect]"),
            ("http_post", "fn http_post(url: String, body: String) -> Future<Result<String, String>> effects [async.io, net.connect]"),
            ("http_request", "fn http_request(method: String, url: String, headers: Map<String, String>, body: String) -> Future<Result<Map<String, String>, String>> effects [async.io, net.connect]"),
            ("join_all", "fn join_all<T>(futures: List<Future<T>>) -> Future<List<T>> effects [async.io]"),
            ("race", "fn race<T>(futures: List<Future<T>>) -> Future<Result<T, String>> effects [async.io]"),
            ("block_on", "fn block_on<T>(f: Future<T>) -> T effects [async.io]"),
        ]),
        "task" => Some(&[
            ("spawn", "fn spawn<T>(f: Fn() -> T) -> Task<T> effects [task.spawn]"),
            ("parallel_map", "fn parallel_map<T, R>(xs: List<T>, f: Fn(T) -> R) -> List<R> effects [task.spawn]"),
            ("sleep_ms", "fn sleep_ms(ms: Int) effects [clock.sleep]"),
        ]),
        _ => None,
    }
}

pub(crate) fn json_obj(entries: Vec<(&str, JsonValue)>) -> JsonValue {
    let mut map = BTreeMap::new();
    for (k, v) in entries {
        map.insert(k.to_string(), v);
    }
    JsonValue::Object(map)
}

fn json_encode(val: &JsonValue) -> String {
    match val {
        JsonValue::Null => "null".to_string(),
        JsonValue::Bool(b) => if *b { "true" } else { "false" }.to_string(),
        JsonValue::Int(i) => i.to_string(),
        JsonValue::Float(f) => {
            if f.is_finite() {
                f.to_string()
            } else {
                "null".to_string()
            }
        }
        JsonValue::String(s) => escape_json_string(s),
        JsonValue::Array(items) => {
            let parts: Vec<String> = items.iter().map(json_encode).collect();
            format!("[{}]", parts.join(","))
        }
        JsonValue::Object(map) => {
            let parts: Vec<String> = map
                .iter()
                .map(|(k, v)| format!("{}:{}", escape_json_string(k), json_encode(v)))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
    }
}

fn escape_json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
