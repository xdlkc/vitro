use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use vitro_check::LoadedProgram;
use vitro_syntax::Module;

use crate::error::{RuntimeError, RuntimeErrorKind};
use crate::value::{Binding, Value};
use crate::vm::{Program, Vm};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DebugStopReason {
    Entry,
    Breakpoint,
    Step,
    Pause,
    Exception(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugVar {
    pub name: String,
    pub value: String,
    pub ty: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugFrame {
    pub id: usize,
    pub name: String,
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub locals: Vec<DebugVar>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebugSnapshot {
    pub reason: DebugStopReason,
    pub frames: Vec<DebugFrame>,
    pub stdout_delta: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugAction {
    Continue,
    StepOver,
    Disconnect,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DebugEvent {
    Stopped(DebugSnapshot),
    Terminated {
        return_value: Option<Box<Value>>,
        stdout_delta: Vec<String>,
        error: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct ActiveDebugFrame {
    pub name: String,
    pub file: String,
    pub line: usize,
    pub column: usize,
    pub locals: Vec<DebugVar>,
}

struct DebugSharedState {
    breakpoints: HashMap<String, HashSet<usize>>,
    stop_on_entry: bool,
    step_mode: Option<(usize, String, usize)>,
    pending_action: Option<DebugAction>,
    current_event: Option<DebugEvent>,
    aborted: bool,
    finished: bool,
    stdout_cursor: usize,
}

pub(crate) struct DebugController {
    state: Mutex<DebugSharedState>,
    cvar: Condvar,
}

impl DebugController {
    fn new() -> Self {
        Self {
            state: Mutex::new(DebugSharedState {
                breakpoints: HashMap::new(),
                stop_on_entry: false,
                step_mode: None,
                pending_action: None,
                current_event: None,
                aborted: false,
                finished: false,
                stdout_cursor: 0,
            }),
            cvar: Condvar::new(),
        }
    }

    fn set_breakpoints(&self, file: &Path, lines: &[usize]) {
        let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let set: HashSet<usize> = lines.iter().copied().filter(|&l| l > 0).collect();
        for key in path_keys(file) {
            if set.is_empty() {
                guard.breakpoints.remove(&key);
            } else {
                guard.breakpoints.insert(key, set.clone());
            }
        }
    }

    pub(crate) fn checkpoint(
        &self,
        stack: &[ActiveDebugFrame],
        stdout_buf: &Arc<Mutex<Vec<String>>>,
    ) -> Result<(), RuntimeError> {
        let Some(top) = stack.last() else {
            return Ok(());
        };
        if top.line == 0 {
            return Ok(());
        }
        let depth = stack.len();
        let file = top.file.clone();
        let line = top.line;

        let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if guard.aborted {
            return Err(RuntimeError::new(
                RuntimeErrorKind::ControlFlowError,
                "debug session disconnected",
            ));
        }

        let reason = if guard.stop_on_entry {
            guard.stop_on_entry = false;
            Some(DebugStopReason::Entry)
        } else if matches_breakpoint(&guard.breakpoints, &file, line) {
            Some(DebugStopReason::Breakpoint)
        } else if let Some((target_depth, ref start_file, start_line)) = guard.step_mode {
            if depth < target_depth
                || (depth == target_depth && (file != *start_file || line != start_line))
            {
                Some(DebugStopReason::Step)
            } else {
                None
            }
        } else {
            None
        };

        let Some(reason) = reason else {
            return Ok(());
        };

        guard.step_mode = None;
        let stdout_delta = take_stdout_delta(stdout_buf, &mut guard.stdout_cursor);
        let frames: Vec<DebugFrame> = stack
            .iter()
            .rev()
            .enumerate()
            .map(|(idx, f)| DebugFrame {
                id: idx + 1,
                name: f.name.clone(),
                file: f.file.clone(),
                line: f.line,
                column: f.column,
                locals: f.locals.clone(),
            })
            .collect();

        guard.current_event = Some(DebugEvent::Stopped(DebugSnapshot {
            reason,
            frames,
            stdout_delta,
        }));
        self.cvar.notify_all();

        while guard.pending_action.is_none() && !guard.aborted {
            guard = self.cvar.wait(guard).unwrap_or_else(|p| p.into_inner());
        }

        if guard.aborted {
            return Err(RuntimeError::new(
                RuntimeErrorKind::ControlFlowError,
                "debug session disconnected",
            ));
        }

        match guard.pending_action.take() {
            Some(DebugAction::Continue) => Ok(()),
            Some(DebugAction::StepOver) => {
                guard.step_mode = Some((depth, file, line));
                Ok(())
            }
            Some(DebugAction::Disconnect) | None => {
                guard.aborted = true;
                Err(RuntimeError::new(
                    RuntimeErrorKind::ControlFlowError,
                    "debug session disconnected",
                ))
            }
        }
    }

    fn finish(
        &self,
        outcome: Result<Value, RuntimeError>,
        stdout_buf: &Arc<Mutex<Vec<String>>>,
    ) {
        let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let stdout_delta = take_stdout_delta(stdout_buf, &mut guard.stdout_cursor);
        let (return_value, error) = match outcome {
            Ok(v) => (Some(Box::new(v)), None),
            Err(_) if guard.aborted => (None, None),
            Err(e) => (None, Some(e.to_string())),
        };
        guard.finished = true;
        guard.current_event = Some(DebugEvent::Terminated {
            return_value,
            stdout_delta,
            error,
        });
        self.cvar.notify_all();
    }
}

pub struct DebugSession {
    program: Arc<Program>,
    prog_args: Option<Vec<String>>,
    controller: Arc<DebugController>,
    worker: Option<JoinHandle<()>>,
    last_snapshot: Option<DebugSnapshot>,
    started: bool,
    terminated: bool,
}

impl DebugSession {
    pub fn from_module(file: &str, module: &Module) -> Result<Self, RuntimeError> {
        let program = Arc::new(Program::from_module(file, module));
        if !program.functions.contains_key("main") {
            return Err(RuntimeError::new(
                RuntimeErrorKind::MissingMain,
                format!("no `fn main()` found in `{file}`"),
            ));
        }
        Ok(Self {
            program,
            prog_args: None,
            controller: Arc::new(DebugController::new()),
            worker: None,
            last_snapshot: None,
            started: false,
            terminated: false,
        })
    }

    pub fn from_program(
        program: &LoadedProgram,
        prog_args: Option<Vec<String>>,
    ) -> Result<Self, RuntimeError> {
        let vm_program = Arc::new(Program::from_loaded_program(program));
        let entry_idx = vm_program.entry_module_idx;
        if !vm_program
            .modules
            .get(entry_idx)
            .is_some_and(|m| m.functions.contains_key("main"))
        {
            return Err(RuntimeError::new(
                RuntimeErrorKind::MissingMain,
                format!("no `fn main()` found in `{}`", vm_program.file),
            ));
        }
        Ok(Self {
            program: vm_program,
            prog_args,
            controller: Arc::new(DebugController::new()),
            worker: None,
            last_snapshot: None,
            started: false,
            terminated: false,
        })
    }

    pub fn set_breakpoints(&mut self, file: impl AsRef<Path>, lines: &[usize]) {
        self.controller.set_breakpoints(file.as_ref(), lines);
    }

    pub fn start(&mut self, stop_on_entry: bool) -> DebugEvent {
        if self.started {
            return self.last_snapshot.clone().map_or(
                DebugEvent::Terminated {
                    return_value: None,
                    stdout_delta: Vec::new(),
                    error: Some("debug session already started".to_string()),
                },
                DebugEvent::Stopped,
            );
        }
        self.started = true;

        {
            let mut guard = self
                .controller
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            guard.stop_on_entry = stop_on_entry;
        }

        let program = Arc::clone(&self.program);
        let prog_args = self.prog_args.clone();
        let controller = Arc::clone(&self.controller);
        let handle = std::thread::Builder::new()
            .name("vitro-debug-vm".to_string())
            .spawn(move || {
                let entry_idx = program.entry_module_idx;
                let mut vm = Vm::new_live_in_module(Arc::clone(&program), entry_idx)
                    .with_prog_args(prog_args);
                vm.debugger = Some(Arc::clone(&controller));
                let stdout_buf = Arc::clone(&vm.stdout);
                let outcome = match vm.invoke_module_fn(entry_idx, "main", Vec::new(), None) {
                    Ok(Value::Future(fut)) => fut.await_val(),
                    other => other,
                };
                controller.finish(outcome, &stdout_buf);
            })
            .expect("spawn debug vm thread");

        self.worker = Some(handle);
        self.wait_for_event()
    }

    pub fn step(&mut self, action: DebugAction) -> DebugEvent {
        if !self.started {
            if action == DebugAction::Disconnect {
                self.terminated = true;
                return DebugEvent::Terminated {
                    return_value: None,
                    stdout_delta: Vec::new(),
                    error: None,
                };
            }
            return self.start(action == DebugAction::StepOver);
        }

        if self.terminated {
            return DebugEvent::Terminated {
                return_value: None,
                stdout_delta: Vec::new(),
                error: None,
            };
        }

        {
            let mut guard = self
                .controller
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if let Some(ev @ DebugEvent::Terminated { .. }) = guard.current_event.take() {
                self.terminated = true;
                self.last_snapshot = None;
                return ev;
            }
            guard.pending_action = Some(action);
            if action == DebugAction::Disconnect {
                guard.aborted = true;
            }
            self.controller.cvar.notify_all();
        }

        let ev = self.wait_for_event();
        if action == DebugAction::Disconnect
            && let Some(handle) = self.worker.take()
        {
            let _ = handle.join();
        }
        ev
    }

    pub fn continue_exec(&mut self) -> DebugEvent {
        self.step(DebugAction::Continue)
    }

    pub fn step_over(&mut self) -> DebugEvent {
        self.step(DebugAction::StepOver)
    }

    pub fn disconnect(&mut self) -> DebugEvent {
        self.step(DebugAction::Disconnect)
    }

    pub fn snapshot(&self) -> Option<&DebugSnapshot> {
        self.last_snapshot.as_ref()
    }

    fn wait_for_event(&mut self) -> DebugEvent {
        let mut guard = self
            .controller
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        while guard.current_event.is_none() {
            guard = self
                .controller
                .cvar
                .wait(guard)
                .unwrap_or_else(|p| p.into_inner());
        }
        let ev = guard.current_event.take().unwrap();
        drop(guard);
        match &ev {
            DebugEvent::Stopped(snap) => {
                self.last_snapshot = Some(snap.clone());
            }
            DebugEvent::Terminated { .. } => {
                self.terminated = true;
                self.last_snapshot = None;
                if let Some(handle) = self.worker.take() {
                    let _ = handle.join();
                }
            }
        }
        ev
    }
}

impl Drop for DebugSession {
    fn drop(&mut self) {
        if self.started && !self.terminated {
            let mut guard = self
                .controller
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            guard.aborted = true;
            guard.pending_action = Some(DebugAction::Disconnect);
            self.controller.cvar.notify_all();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn take_stdout_delta(stdout_buf: &Arc<Mutex<Vec<String>>>, cursor: &mut usize) -> Vec<String> {
    let guard = stdout_buf.lock().unwrap_or_else(|p| p.into_inner());
    let delta = if *cursor < guard.len() {
        guard[*cursor..].to_vec()
    } else {
        Vec::new()
    };
    *cursor = guard.len();
    delta
}

fn normalize_path_str(p: &Path) -> String {
    let resolved: PathBuf = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    resolved.to_string_lossy().replace('\\', "/")
}

fn path_keys(p: &Path) -> Vec<String> {
    let mut keys = vec![p.to_string_lossy().replace('\\', "/"), normalize_path_str(p)];
    if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
        keys.push(name.to_string());
    }
    keys.sort();
    keys.dedup();
    keys
}

fn matches_breakpoint(
    breakpoints: &HashMap<String, HashSet<usize>>,
    file: &str,
    line: usize,
) -> bool {
    if breakpoints.is_empty() {
        return false;
    }
    let path = Path::new(file);
    let norm = normalize_path_str(path);
    if breakpoints
        .get(&norm)
        .is_some_and(|lines| lines.contains(&line))
    {
        return true;
    }
    let raw = file.replace('\\', "/");
    if breakpoints
        .get(&raw)
        .is_some_and(|lines| lines.contains(&line))
    {
        return true;
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str())
        && breakpoints
            .get(name)
            .is_some_and(|lines| lines.contains(&line))
    {
        return true;
    }
    false
}

pub(crate) fn debug_vars_from_scopes(scopes: &[BTreeMap<String, Binding>]) -> Vec<DebugVar> {
    let mut map: BTreeMap<String, DebugVar> = BTreeMap::new();
    for scope in scopes {
        for (name, binding) in scope {
            let ty = binding
                .value
                .impl_type_name()
                .unwrap_or_else(|| binding.value.type_name())
                .to_string();
            map.insert(
                name.clone(),
                DebugVar {
                    name: name.clone(),
                    value: binding.value.to_string(),
                    ty,
                },
            );
        }
    }
    map.into_values().collect()
}

pub(crate) fn debug_vars_from_slots(
    slot_names: &[String],
    locals: &[Value],
    initialized: &[bool],
) -> Vec<DebugVar> {
    let mut map: BTreeMap<String, DebugVar> = BTreeMap::new();
    for (idx, name) in slot_names.iter().enumerate() {
        if !initialized.get(idx).copied().unwrap_or(false) {
            continue;
        }
        let val = &locals[idx];
        let ty = val
            .impl_type_name()
            .unwrap_or_else(|| val.type_name())
            .to_string();
        map.insert(
            name.clone(),
            DebugVar {
                name: name.clone(),
                value: val.to_string(),
                ty,
            },
        );
    }
    map.into_values().collect()
}
