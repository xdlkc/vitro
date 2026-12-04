use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use vitro_check::{CheckReport, LoadedProgram, check_program};
use vitro_vm::json::{JsonValue, parse_json};
use vitro_vm::{DebugEvent, DebugSession, DebugStopReason, Value};

use crate::lsp::{json_obj, read_framed_message, write_framed_message};
use crate::pkg;

pub fn run_cmd_debug(args: &[String]) -> ExitCode {
    let mut dap_mode = false;
    let mut positional: Vec<String> = Vec::new();

    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => {
                println!(
                    "USAGE: vitro debug --dap [path]\n\nStarts a pure-std Debug Adapter Protocol (DAP) server over stdio."
                );
                return ExitCode::SUCCESS;
            }
            "--dap" => dap_mode = true,
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro debug`");
                return ExitCode::from(2);
            }
            val => positional.push(val.to_string()),
        }
    }

    if !dap_mode {
        eprintln!("error: `vitro debug` requires `--dap` (Debug Adapter Protocol over stdio)");
        return ExitCode::from(2);
    }

    if positional.len() > 1 {
        eprintln!("error: `vitro debug --dap` expects at most one `<path>`");
        return ExitCode::from(2);
    }

    let default_program = positional.into_iter().next().map(PathBuf::from);
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut writer = BufWriter::new(stdout.lock());

    let mut server = DapServer::new(default_program, ProgramSessionFactory);
    let code = server.run(&mut reader, &mut writer);
    ExitCode::from(code)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DapStopReason {
    Entry,
    Breakpoint,
    Step,
    Pause,
    Exception(String),
}

impl DapStopReason {
    fn as_dap_str(&self) -> &'static str {
        match self {
            DapStopReason::Entry => "entry",
            DapStopReason::Breakpoint => "breakpoint",
            DapStopReason::Step => "step",
            DapStopReason::Pause => "pause",
            DapStopReason::Exception(_) => "exception",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DapVar {
    pub name: String,
    pub value: String,
    pub ty: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DapFrame {
    pub name: String,
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub locals: Vec<DapVar>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DapSnapshot {
    pub reason: DapStopReason,
    pub frames: Vec<DapFrame>,
    pub stdout_delta: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DapStepOutcome {
    Stopped(DapSnapshot),
    Terminated {
        exit_code: i64,
        stdout_delta: Vec<String>,
        error: Option<String>,
    },
}

pub(crate) trait DebugSessionDriver {
    fn set_breakpoints(&mut self, file: &Path, lines: &[usize]);
    fn start(&mut self, stop_on_entry: bool) -> DapStepOutcome;
    fn continue_exec(&mut self) -> DapStepOutcome;
    fn step_over(&mut self) -> DapStepOutcome;
    fn disconnect(&mut self);
}

pub(crate) trait DebugSessionFactory {
    type Driver: DebugSessionDriver;

    fn create(
        &self,
        program: LoadedProgram,
        args: Vec<String>,
        breakpoints: &HashMap<PathBuf, Vec<usize>>,
    ) -> Result<Self::Driver, String>;
}

struct ProgramSessionFactory;

struct VmSessionDriver {
    session: DebugSession,
}

impl VmSessionDriver {
    fn map_event(event: DebugEvent) -> DapStepOutcome {
        match event {
            DebugEvent::Stopped(snap) => {
                let reason = match snap.reason {
                    DebugStopReason::Entry => DapStopReason::Entry,
                    DebugStopReason::Breakpoint => DapStopReason::Breakpoint,
                    DebugStopReason::Step => DapStopReason::Step,
                    DebugStopReason::Pause => DapStopReason::Pause,
                    DebugStopReason::Exception(msg) => DapStopReason::Exception(msg),
                };
                let frames = snap
                    .frames
                    .into_iter()
                    .map(|f| DapFrame {
                        name: f.name,
                        file: f.file,
                        line: f.line,
                        column: f.column,
                        locals: f
                            .locals
                            .into_iter()
                            .map(|v| DapVar {
                                name: v.name,
                                value: v.value,
                                ty: v.ty,
                            })
                            .collect(),
                    })
                    .collect();
                DapStepOutcome::Stopped(DapSnapshot {
                    reason,
                    frames,
                    stdout_delta: snap.stdout_delta,
                })
            }
            DebugEvent::Terminated {
                return_value,
                stdout_delta,
                error,
            } => {
                let is_err = error.is_some()
                    || matches!(return_value.as_deref(), Some(Value::Result(Err(_))));
                let err_msg = error.or_else(|| match return_value.as_deref() {
                    Some(Value::Result(Err(e))) => Some(format!("Error: {e}")),
                    _ => None,
                });
                DapStepOutcome::Terminated {
                    exit_code: if is_err { 1 } else { 0 },
                    stdout_delta,
                    error: err_msg,
                }
            }
        }
    }
}

impl DebugSessionDriver for VmSessionDriver {
    fn set_breakpoints(&mut self, file: &Path, lines: &[usize]) {
        self.session.set_breakpoints(file, lines);
    }

    fn start(&mut self, stop_on_entry: bool) -> DapStepOutcome {
        Self::map_event(self.session.start(stop_on_entry))
    }

    fn continue_exec(&mut self) -> DapStepOutcome {
        Self::map_event(self.session.continue_exec())
    }

    fn step_over(&mut self) -> DapStepOutcome {
        Self::map_event(self.session.step_over())
    }

    fn disconnect(&mut self) {
        let _ = self.session.disconnect();
    }
}

impl DebugSessionFactory for ProgramSessionFactory {
    type Driver = VmSessionDriver;

    fn create(
        &self,
        program: LoadedProgram,
        args: Vec<String>,
        breakpoints: &HashMap<PathBuf, Vec<usize>>,
    ) -> Result<Self::Driver, String> {
        let mut session = DebugSession::from_program(&program, Some(args))
            .map_err(|e| e.to_string())?;
        for (path, lines) in breakpoints {
            session.set_breakpoints(path, lines);
        }
        Ok(VmSessionDriver { session })
    }
}

struct LaunchConfig {
    program: LoadedProgram,
    args: Vec<String>,
    stop_on_entry: bool,
}

pub(crate) struct DapServer<F: DebugSessionFactory> {
    default_program: Option<PathBuf>,
    factory: F,
    next_seq: i64,
    lines_start_at_1: bool,
    columns_start_at_1: bool,
    breakpoints: HashMap<PathBuf, Vec<usize>>,
    next_bp_id: i64,
    launch_config: Option<LaunchConfig>,
    driver: Option<F::Driver>,
    last_frames: Vec<DapFrame>,
    terminated: bool,
}

impl<F: DebugSessionFactory> DapServer<F> {
    pub(crate) fn new(default_program: Option<PathBuf>, factory: F) -> Self {
        Self {
            default_program,
            factory,
            next_seq: 1,
            lines_start_at_1: true,
            columns_start_at_1: true,
            breakpoints: HashMap::new(),
            next_bp_id: 1,
            launch_config: None,
            driver: None,
            last_frames: Vec::new(),
            terminated: false,
        }
    }

    pub(crate) fn run<R: BufRead, W: Write>(&mut self, reader: &mut R, writer: &mut W) -> u8 {
        loop {
            let msg_text = match read_framed_message(reader) {
                Ok(Some(text)) => text,
                Ok(None) => break,
                Err(_) => return 1,
            };

            let Ok(msg) = parse_json(&msg_text) else {
                continue;
            };
            let Some(obj) = msg.as_object() else {
                continue;
            };

            let msg_type = obj.get("type").and_then(JsonValue::as_str).unwrap_or("");
            if msg_type != "request" {
                continue;
            }

            let req_seq = obj.get("seq").and_then(JsonValue::as_i64).unwrap_or(0);
            let command = obj
                .get("command")
                .and_then(JsonValue::as_str)
                .unwrap_or("");
            let args = obj.get("arguments");

            match command {
                "initialize" => {
                    if let Some(a) = args.and_then(JsonValue::as_object) {
                        if let Some(b) = a.get("linesStartAt1").and_then(JsonValue::as_bool) {
                            self.lines_start_at_1 = b;
                        }
                        if let Some(b) = a.get("columnsStartAt1").and_then(JsonValue::as_bool) {
                            self.columns_start_at_1 = b;
                        }
                    }
                    let capabilities = json_obj(vec![
                        ("supportsConfigurationDoneRequest", JsonValue::Bool(true)),
                        ("supportsFunctionBreakpoints", JsonValue::Bool(false)),
                        ("supportsConditionalBreakpoints", JsonValue::Bool(false)),
                        ("supportsHitConditionalBreakpoints", JsonValue::Bool(false)),
                        ("supportsEvaluateForHovers", JsonValue::Bool(true)),
                        ("supportsStepBack", JsonValue::Bool(false)),
                        ("supportsSetVariable", JsonValue::Bool(false)),
                        ("supportsRestartFrame", JsonValue::Bool(false)),
                        ("supportsGotoTargetsRequest", JsonValue::Bool(false)),
                        ("supportsStepInTargetsRequest", JsonValue::Bool(false)),
                        ("supportsCompletionsRequest", JsonValue::Bool(false)),
                        ("supportsModulesRequest", JsonValue::Bool(false)),
                        ("supportsRestartRequest", JsonValue::Bool(false)),
                        ("supportsTerminateRequest", JsonValue::Bool(true)),
                    ]);
                    let _ = self.send_success(writer, req_seq, command, Some(capabilities));
                    let _ = self.send_event(writer, "initialized", None);
                }
                "launch" => {
                    match self.handle_launch(args) {
                        Ok(()) => {
                            let _ = self.send_success(writer, req_seq, command, None);
                        }
                        Err(err) => {
                            let _ = self.send_error(writer, req_seq, command, &err);
                        }
                    }
                }
                "setBreakpoints" => {
                    let body = self.handle_set_breakpoints(args);
                    let _ = self.send_success(writer, req_seq, command, Some(body));
                }
                "configurationDone" => {
                    let _ = self.send_success(writer, req_seq, command, None);
                    self.start_session_and_emit(writer);
                }
                "threads" => {
                    let body = json_obj(vec![(
                        "threads",
                        JsonValue::Array(vec![json_obj(vec![
                            ("id", JsonValue::Int(1)),
                            ("name", JsonValue::String("main".to_string())),
                        ])]),
                    )]);
                    let _ = self.send_success(writer, req_seq, command, Some(body));
                }
                "stackTrace" => {
                    let body = self.handle_stack_trace(args);
                    let _ = self.send_success(writer, req_seq, command, Some(body));
                }
                "scopes" => {
                    let body = self.handle_scopes(args);
                    let _ = self.send_success(writer, req_seq, command, Some(body));
                }
                "variables" => {
                    let body = self.handle_variables(args);
                    let _ = self.send_success(writer, req_seq, command, Some(body));
                }
                "evaluate" => match self.handle_evaluate(args) {
                    Ok(body) => {
                        let _ = self.send_success(writer, req_seq, command, Some(body));
                    }
                    Err(msg) => {
                        let _ = self.send_error(writer, req_seq, command, &msg);
                    }
                },
                "continue" => {
                    let body = json_obj(vec![("allThreadsContinued", JsonValue::Bool(true))]);
                    let _ = self.send_success(writer, req_seq, command, Some(body));
                    if let Some(driver) = self.driver.as_mut() {
                        let outcome = driver.continue_exec();
                        self.emit_outcome(writer, outcome);
                    } else if !self.terminated {
                        self.emit_terminated(writer, 0);
                    }
                }
                "next" => {
                    let _ = self.send_success(writer, req_seq, command, None);
                    if let Some(driver) = self.driver.as_mut() {
                        let outcome = driver.step_over();
                        self.emit_outcome(writer, outcome);
                    } else if !self.terminated {
                        self.emit_terminated(writer, 0);
                    }
                }
                "terminate" => {
                    if let Some(mut driver) = self.driver.take() {
                        driver.disconnect();
                    }
                    let _ = self.send_success(writer, req_seq, command, None);
                    if !self.terminated {
                        self.emit_terminated(writer, 0);
                    }
                }
                "disconnect" => {
                    if let Some(mut driver) = self.driver.take() {
                        driver.disconnect();
                    }
                    let _ = self.send_success(writer, req_seq, command, None);
                    return 0;
                }
                other => {
                    let _ = self.send_error(
                        writer,
                        req_seq,
                        other,
                        &format!("unsupported DAP command `{other}`"),
                    );
                }
            }
        }
        0
    }

    fn handle_launch(&mut self, args: Option<&JsonValue>) -> Result<(), String> {
        let obj = args.and_then(JsonValue::as_object);
        let prog_str = obj
            .and_then(|o| o.get("program"))
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| self.default_program.clone())
            .ok_or_else(|| {
                "missing `program` in launch arguments and no `<path>` passed to `vitro debug --dap`"
                    .to_string()
            })?;

        if !prog_str.exists() {
            return Err(format!("program path does not exist: `{}`", prog_str.display()));
        }

        let program = pkg::load_program_resolved(&prog_str).map_err(|diags| {
            let report = CheckReport {
                files_checked: 1,
                diagnostics: diags,
            };
            report.to_human()
        })?;

        let check_report = check_program(&program);
        if check_report.error_count() > 0 {
            return Err(check_report.to_human());
        }

        let prog_args: Vec<String> = obj
            .and_then(|o| o.get("args"))
            .and_then(JsonValue::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(JsonValue::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();

        let stop_on_entry = obj
            .and_then(|o| o.get("stopOnEntry"))
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);

        self.launch_config = Some(LaunchConfig {
            program,
            args: prog_args,
            stop_on_entry,
        });
        self.driver = None;
        self.last_frames.clear();
        self.terminated = false;
        Ok(())
    }

    fn handle_set_breakpoints(&mut self, args: Option<&JsonValue>) -> JsonValue {
        let Some(obj) = args.and_then(JsonValue::as_object) else {
            return json_obj(vec![("breakpoints", JsonValue::Array(Vec::new()))]);
        };

        let source_obj = obj.get("source").and_then(JsonValue::as_object);
        let raw_path = source_obj
            .and_then(|s| s.get("path"))
            .and_then(JsonValue::as_str)
            .map(PathBuf::from)
            .or_else(|| self.default_program.clone());

        let mut requested_lines = Vec::new();
        if let Some(JsonValue::Array(bps)) = obj.get("breakpoints") {
            for bp in bps {
                if let Some(line) = bp
                    .as_object()
                    .and_then(|b| b.get("line"))
                    .and_then(JsonValue::as_i64)
                {
                    requested_lines.push(self.client_line_to_one_based(line));
                }
            }
        } else if let Some(JsonValue::Array(lines)) = obj.get("lines") {
            for line in lines {
                if let Some(n) = line.as_i64() {
                    requested_lines.push(self.client_line_to_one_based(n));
                }
            }
        }

        if let Some(ref path) = raw_path {
            let key = canonical_or_raw(path);
            self.breakpoints.insert(key.clone(), requested_lines.clone());
            if let Some(driver) = self.driver.as_mut() {
                driver.set_breakpoints(&key, &requested_lines);
            }
        }

        let bp_entries: Vec<JsonValue> = requested_lines
            .iter()
            .map(|&line_1based| {
                let id = self.next_bp_id;
                self.next_bp_id += 1;
                let mut fields = vec![
                    ("id", JsonValue::Int(id)),
                    ("verified", JsonValue::Bool(true)),
                    ("line", JsonValue::Int(self.one_based_to_client_line(line_1based))),
                ];
                if let Some(src) = source_obj {
                    fields.push(("source", JsonValue::Object(src.clone())));
                }
                json_obj(fields)
            })
            .collect();

        json_obj(vec![("breakpoints", JsonValue::Array(bp_entries))])
    }

    fn start_session_and_emit<W: Write>(&mut self, writer: &mut W) {
        let Some(cfg) = self.launch_config.take() else {
            self.emit_terminated(writer, 1);
            return;
        };

        let stop_on_entry = cfg.stop_on_entry;
        match self.factory.create(cfg.program, cfg.args, &self.breakpoints) {
            Ok(mut driver) => {
                for (path, lines) in &self.breakpoints {
                    driver.set_breakpoints(path, lines);
                }
                let outcome = driver.start(stop_on_entry);
                self.driver = Some(driver);
                self.emit_outcome(writer, outcome);
            }
            Err(err) => {
                let _ = self.emit_output(writer, "stderr", &format!("{err}\n"));
                self.emit_terminated(writer, 1);
            }
        }
    }

    fn emit_outcome<W: Write>(&mut self, writer: &mut W, outcome: DapStepOutcome) {
        match outcome {
            DapStepOutcome::Stopped(snapshot) => {
                for line in &snapshot.stdout_delta {
                    let _ = self.emit_output(writer, "stdout", &format!("{line}\n"));
                }
                let reason = snapshot.reason.as_dap_str();
                let exception_text = match &snapshot.reason {
                    DapStopReason::Exception(msg) => Some(msg.clone()),
                    _ => None,
                };
                self.last_frames = snapshot.frames;

                let mut fields = vec![
                    ("reason", JsonValue::String(reason.to_string())),
                    ("threadId", JsonValue::Int(1)),
                    ("allThreadsStopped", JsonValue::Bool(true)),
                ];
                if let Some(text) = exception_text {
                    fields.push(("text", JsonValue::String(text)));
                }
                let _ = self.send_event(writer, "stopped", Some(json_obj(fields)));
            }
            DapStepOutcome::Terminated {
                exit_code,
                stdout_delta,
                error,
            } => {
                for line in &stdout_delta {
                    let _ = self.emit_output(writer, "stdout", &format!("{line}\n"));
                }
                if let Some(err) = error {
                    let _ = self.emit_output(writer, "stderr", &format!("{err}\n"));
                }
                self.driver = None;
                self.last_frames.clear();
                self.emit_terminated(writer, exit_code);
            }
        }
    }

    fn emit_output<W: Write>(&mut self, writer: &mut W, category: &str, text: &str) -> std::io::Result<()> {
        self.send_event(
            writer,
            "output",
            Some(json_obj(vec![
                ("category", JsonValue::String(category.to_string())),
                ("output", JsonValue::String(text.to_string())),
            ])),
        )
    }

    fn emit_terminated<W: Write>(&mut self, writer: &mut W, exit_code: i64) {
        self.terminated = true;
        let _ = self.send_event(
            writer,
            "exited",
            Some(json_obj(vec![("exitCode", JsonValue::Int(exit_code))])),
        );
        let _ = self.send_event(writer, "terminated", Some(json_obj(vec![])));
    }

    fn handle_stack_trace(&self, args: Option<&JsonValue>) -> JsonValue {
        let obj = args.and_then(JsonValue::as_object);
        let start_frame = obj
            .and_then(|o| o.get("startFrame"))
            .and_then(JsonValue::as_i64)
            .map(|n| n.max(0) as usize)
            .unwrap_or(0);
        let levels = obj
            .and_then(|o| o.get("levels"))
            .and_then(JsonValue::as_i64)
            .filter(|&n| n > 0)
            .map(|n| n as usize);

        let total = self.last_frames.len();
        let slice_end = match levels {
            Some(n) => start_frame.saturating_add(n).min(total),
            None => total,
        };

        let mut stack_frames = Vec::new();
        if start_frame < slice_end {
            for (idx, frame) in self.last_frames[start_frame..slice_end].iter().enumerate() {
                let frame_id = (start_frame + idx) as i64;
                let file_path = Path::new(&frame.file);
                let abs_path = canonical_or_raw(file_path);
                let file_name = file_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&frame.file)
                    .to_string();
                stack_frames.push(json_obj(vec![
                    ("id", JsonValue::Int(frame_id)),
                    ("name", JsonValue::String(frame.name.clone())),
                    (
                        "source",
                        json_obj(vec![
                            ("name", JsonValue::String(file_name)),
                            ("path", JsonValue::String(abs_path.display().to_string())),
                        ]),
                    ),
                    ("line", JsonValue::Int(self.one_based_to_client_line(frame.line))),
                    ("column", JsonValue::Int(self.one_based_to_client_col(frame.column))),
                ]));
            }
        }

        json_obj(vec![
            ("stackFrames", JsonValue::Array(stack_frames)),
            ("totalFrames", JsonValue::Int(total as i64)),
        ])
    }

    fn handle_scopes(&self, args: Option<&JsonValue>) -> JsonValue {
        let frame_id = args
            .and_then(JsonValue::as_object)
            .and_then(|o| o.get("frameId"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(0)
            .max(0);

        let var_ref = frame_id + 1;
        json_obj(vec![(
            "scopes",
            JsonValue::Array(vec![json_obj(vec![
                ("name", JsonValue::String("Locals".to_string())),
                ("variablesReference", JsonValue::Int(var_ref)),
                ("expensive", JsonValue::Bool(false)),
            ])]),
        )])
    }

    fn handle_variables(&self, args: Option<&JsonValue>) -> JsonValue {
        let var_ref = args
            .and_then(JsonValue::as_object)
            .and_then(|o| o.get("variablesReference"))
            .and_then(JsonValue::as_i64)
            .unwrap_or(0);

        let vars = if var_ref >= 1 {
            let frame_idx = (var_ref - 1) as usize;
            self.last_frames
                .get(frame_idx)
                .map(|f| {
                    f.locals
                        .iter()
                        .map(|v| {
                            json_obj(vec![
                                ("name", JsonValue::String(v.name.clone())),
                                ("value", JsonValue::String(v.value.clone())),
                                ("type", JsonValue::String(v.ty.clone())),
                                ("variablesReference", JsonValue::Int(0)),
                            ])
                        })
                        .collect()
                })
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        json_obj(vec![("variables", JsonValue::Array(vars))])
    }

    fn handle_evaluate(&self, args: Option<&JsonValue>) -> Result<JsonValue, String> {
        let obj = args
            .and_then(JsonValue::as_object)
            .ok_or_else(|| "missing arguments for `evaluate`".to_string())?;
        let expr = obj
            .get("expression")
            .and_then(JsonValue::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "missing `expression` for `evaluate`".to_string())?;
        let frame_idx = obj
            .get("frameId")
            .and_then(JsonValue::as_i64)
            .map(|n| n.max(0) as usize)
            .unwrap_or(0);

        let frame = self
            .last_frames
            .get(frame_idx)
            .ok_or_else(|| format!("frame {frame_idx} not available"))?;

        let var = frame
            .locals
            .iter()
            .find(|v| v.name == expr)
            .ok_or_else(|| format!("variable `{expr}` not found in frame `{}`", frame.name))?;

        Ok(json_obj(vec![
            ("result", JsonValue::String(var.value.clone())),
            ("type", JsonValue::String(var.ty.clone())),
            ("variablesReference", JsonValue::Int(0)),
        ]))
    }

    fn client_line_to_one_based(&self, line: i64) -> usize {
        if self.lines_start_at_1 {
            line.max(1) as usize
        } else {
            (line.max(0) + 1) as usize
        }
    }

    fn one_based_to_client_line(&self, line: usize) -> i64 {
        let clamped = line.max(1) as i64;
        if self.lines_start_at_1 {
            clamped
        } else {
            clamped - 1
        }
    }

    fn one_based_to_client_col(&self, col: usize) -> i64 {
        let clamped = col.max(1) as i64;
        if self.columns_start_at_1 {
            clamped
        } else {
            clamped - 1
        }
    }

    fn send_success<W: Write>(
        &mut self,
        writer: &mut W,
        request_seq: i64,
        command: &str,
        body: Option<JsonValue>,
    ) -> std::io::Result<()> {
        let seq = self.take_seq();
        let mut map = BTreeMap::new();
        map.insert("seq".to_string(), JsonValue::Int(seq));
        map.insert("type".to_string(), JsonValue::String("response".to_string()));
        map.insert("request_seq".to_string(), JsonValue::Int(request_seq));
        map.insert("success".to_string(), JsonValue::Bool(true));
        map.insert("command".to_string(), JsonValue::String(command.to_string()));
        if let Some(b) = body {
            map.insert("body".to_string(), b);
        }
        write_framed_message(writer, &JsonValue::Object(map))
    }

    fn send_error<W: Write>(
        &mut self,
        writer: &mut W,
        request_seq: i64,
        command: &str,
        message: &str,
    ) -> std::io::Result<()> {
        let seq = self.take_seq();
        let mut map = BTreeMap::new();
        map.insert("seq".to_string(), JsonValue::Int(seq));
        map.insert("type".to_string(), JsonValue::String("response".to_string()));
        map.insert("request_seq".to_string(), JsonValue::Int(request_seq));
        map.insert("success".to_string(), JsonValue::Bool(false));
        map.insert("command".to_string(), JsonValue::String(command.to_string()));
        map.insert("message".to_string(), JsonValue::String(message.to_string()));
        write_framed_message(writer, &JsonValue::Object(map))
    }

    fn send_event<W: Write>(
        &mut self,
        writer: &mut W,
        event: &str,
        body: Option<JsonValue>,
    ) -> std::io::Result<()> {
        let seq = self.take_seq();
        let mut map = BTreeMap::new();
        map.insert("seq".to_string(), JsonValue::Int(seq));
        map.insert("type".to_string(), JsonValue::String("event".to_string()));
        map.insert("event".to_string(), JsonValue::String(event.to_string()));
        if let Some(b) = body {
            map.insert("body".to_string(), b);
        }
        write_framed_message(writer, &JsonValue::Object(map))
    }

    fn take_seq(&mut self) -> i64 {
        let s = self.next_seq;
        self.next_seq += 1;
        s
    }
}

fn canonical_or_raw(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct FakeFactory;

    struct FakeDriver {
        step: usize,
        breakpoints: Vec<usize>,
    }

    impl DebugSessionDriver for FakeDriver {
        fn set_breakpoints(&mut self, _file: &Path, lines: &[usize]) {
            self.breakpoints = lines.to_vec();
        }

        fn start(&mut self, stop_on_entry: bool) -> DapStepOutcome {
            if stop_on_entry || !self.breakpoints.is_empty() {
                let line = self.breakpoints.first().copied().unwrap_or(3);
                DapStepOutcome::Stopped(DapSnapshot {
                    reason: if stop_on_entry {
                        DapStopReason::Entry
                    } else {
                        DapStopReason::Breakpoint
                    },
                    frames: vec![DapFrame {
                        name: "main".to_string(),
                        file: "/tmp/demo.vt".to_string(),
                        line,
                        column: 1,
                        locals: vec![DapVar {
                            name: "x".to_string(),
                            value: "10".to_string(),
                            ty: "Int".to_string(),
                        }],
                    }],
                    stdout_delta: vec!["boot".to_string()],
                })
            } else {
                DapStepOutcome::Terminated {
                    exit_code: 0,
                    stdout_delta: vec!["boot".to_string()],
                    error: None,
                }
            }
        }

        fn continue_exec(&mut self) -> DapStepOutcome {
            DapStepOutcome::Terminated {
                exit_code: 0,
                stdout_delta: vec!["done".to_string()],
                error: None,
            }
        }

        fn step_over(&mut self) -> DapStepOutcome {
            self.step += 1;
            DapStepOutcome::Stopped(DapSnapshot {
                reason: DapStopReason::Step,
                frames: vec![DapFrame {
                    name: "main".to_string(),
                    file: "/tmp/demo.vt".to_string(),
                    line: 5,
                    column: 3,
                    locals: vec![DapVar {
                        name: "x".to_string(),
                        value: "42".to_string(),
                        ty: "Int".to_string(),
                    }],
                }],
                stdout_delta: Vec::new(),
            })
        }

        fn disconnect(&mut self) {}
    }

    impl DebugSessionFactory for FakeFactory {
        type Driver = FakeDriver;

        fn create(
            &self,
            _program: LoadedProgram,
            _args: Vec<String>,
            breakpoints: &HashMap<PathBuf, Vec<usize>>,
        ) -> Result<Self::Driver, String> {
            let bps = breakpoints.values().next().cloned().unwrap_or_default();
            Ok(FakeDriver {
                step: 0,
                breakpoints: bps,
            })
        }
    }

    fn frame_req(body: &str) -> String {
        format!("Content-Length: {}\r\n\r\n{body}", body.len())
    }

    fn decode_all_messages(raw: &[u8]) -> Vec<JsonValue> {
        let mut reader = BufReader::new(Cursor::new(raw));
        let mut out = Vec::new();
        while let Ok(Some(msg)) = read_framed_message(&mut reader) {
            out.push(parse_json(&msg).expect("valid DAP JSON"));
        }
        out
    }

    #[test]
    fn dap_server_full_handshake_with_fake_driver() {
        let tmp_dir = std::env::temp_dir().join(format!("vitro_dap_unit_{}", std::process::id()));
        let _ = fs::create_dir_all(&tmp_dir);
        let prog_path = tmp_dir.join("demo.vt");
        fs::write(&prog_path, "module demo\n\nfn main() -> Int {\n  let x = 10\n  x\n}\n")
            .unwrap();

        let prog_json = prog_path.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
        let input = [
            frame_req(r#"{"seq":1,"type":"request","command":"initialize","arguments":{"adapterID":"vitro","linesStartAt1":true,"columnsStartAt1":true}}"#),
            frame_req(&format!(r#"{{"seq":2,"type":"request","command":"launch","arguments":{{"program":"{prog_json}","stopOnEntry":false}}}}"#)),
            frame_req(&format!(r#"{{"seq":3,"type":"request","command":"setBreakpoints","arguments":{{"source":{{"path":"{prog_json}"}},"breakpoints":[{{"line":4}}]}}}}"#)),
            frame_req(r#"{"seq":4,"type":"request","command":"configurationDone","arguments":{}}"#),
            frame_req(r#"{"seq":5,"type":"request","command":"threads","arguments":{}}"#),
            frame_req(r#"{"seq":6,"type":"request","command":"stackTrace","arguments":{"threadId":1}}"#),
            frame_req(r#"{"seq":7,"type":"request","command":"scopes","arguments":{"frameId":0}}"#),
            frame_req(r#"{"seq":8,"type":"request","command":"variables","arguments":{"variablesReference":1}}"#),
            frame_req(r#"{"seq":9,"type":"request","command":"next","arguments":{"threadId":1}}"#),
            frame_req(r#"{"seq":10,"type":"request","command":"evaluate","arguments":{"expression":"x","frameId":0}}"#),
            frame_req(r#"{"seq":11,"type":"request","command":"continue","arguments":{"threadId":1}}"#),
            frame_req(r#"{"seq":12,"type":"request","command":"disconnect","arguments":{}}"#),
        ]
        .concat();

        let mut reader = BufReader::new(Cursor::new(input.into_bytes()));
        let mut output = Vec::new();
        let mut server = DapServer::new(None, FakeFactory);
        let code = server.run(&mut reader, &mut output);
        assert_eq!(code, 0);

        let msgs = decode_all_messages(&output);
        let _ = fs::remove_dir_all(&tmp_dir);

        assert!(msgs.iter().any(|m| {
            m.get("type").and_then(JsonValue::as_str) == Some("response")
                && m.get("command").and_then(JsonValue::as_str) == Some("initialize")
                && m.get("success").and_then(JsonValue::as_bool) == Some(true)
        }));
        assert!(msgs.iter().any(|m| {
            m.get("type").and_then(JsonValue::as_str) == Some("event")
                && m.get("event").and_then(JsonValue::as_str) == Some("initialized")
        }));
        assert!(msgs.iter().any(|m| {
            m.get("type").and_then(JsonValue::as_str) == Some("event")
                && m.get("event").and_then(JsonValue::as_str) == Some("stopped")
                && m.get("body").and_then(|b| b.get("reason")).and_then(JsonValue::as_str) == Some("breakpoint")
        }));
        assert!(msgs.iter().any(|m| {
            m.get("command").and_then(JsonValue::as_str) == Some("variables")
                && m.get("body")
                    .and_then(|b| b.get("variables"))
                    .and_then(JsonValue::as_array)
                    .is_some_and(|vs| vs.iter().any(|v| v.get("name").and_then(JsonValue::as_str) == Some("x") && v.get("value").and_then(JsonValue::as_str) == Some("10")))
        }));
        assert!(msgs.iter().any(|m| {
            m.get("command").and_then(JsonValue::as_str) == Some("evaluate")
                && m.get("body").and_then(|b| b.get("result")).and_then(JsonValue::as_str) == Some("42")
        }));
        assert!(msgs.iter().any(|m| {
            m.get("type").and_then(JsonValue::as_str) == Some("event")
                && m.get("event").and_then(JsonValue::as_str) == Some("terminated")
        }));
    }
}

