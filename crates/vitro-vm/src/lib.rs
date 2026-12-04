pub mod bundle;
pub mod bytecode;
pub mod debug;
pub mod error;
pub mod fuzz;
pub mod json;
pub mod profile;
pub mod reactor;
pub mod regex_nfa;
pub mod report;
pub mod stdlib;
pub mod value;
pub mod vm;

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

pub use vitro_check;
pub use vitro_syntax;

use vitro_check::LoadedProgram;
use vitro_syntax::{Module, parse_module};

pub use bundle::{
    BUNDLE_MARKER, BundleBuildReport, build_bundle_executable, exec_bundle_file,
};
pub use debug::{
    DebugAction, DebugEvent, DebugFrame, DebugSession, DebugSnapshot, DebugStopReason, DebugVar,
};
pub use error::{RuntimeError, RuntimeErrorKind};
pub use fuzz::{DEFAULT_FUZZ_ITERATIONS, SplitMix64};
pub use profile::{FnProfileEntry, ProfileReport};
pub use report::{
    CapabilityTraceEvent, ReplayReport, RunReport, TestCaseResult, TestKind, TestReport,
    TraceDocument, sanitize_name,
};
pub use value::{
    AtomicIntHandle, CancelTokenHandle, ChannelHandle, ChannelState, EnumVariantKind,
    FutureHandle, FutureState, LogEntry, RwCellHandle, TaskHandle, Value, ValueKey,
};
pub use vm::{Program, Vm};

pub fn run_main(file: &str, module: &Module) -> Result<RunReport, RuntimeError> {
    let program = Arc::new(Program::from_module(file, module));
    if !program.functions.contains_key("main") {
        return Err(RuntimeError::new(
            RuntimeErrorKind::MissingMain,
            format!("no `fn main()` found in `{file}`"),
        ));
    }

    let mut vm = Vm::new_live(Arc::clone(&program));
    let raw_return = vm.call_function("main", Vec::new())?;
    let return_value = match raw_return {
        Value::Future(fut) => fut.await_val()?,
        other => other,
    };
    let stdout = vm.take_stdout();
    let logs = vm.take_logs();
    let trace = vm.take_trace();
    Ok(RunReport {
        file: file.to_string(),
        module_name: program.module_name.clone(),
        return_value,
        stdout,
        logs,
        trace,
    })
}

pub fn run_program_main(program: &LoadedProgram) -> Result<RunReport, RuntimeError> {
    run_program_main_with_args(program, None)
}

pub fn run_program_main_with_args(
    program: &LoadedProgram,
    prog_args: Option<Vec<String>>,
) -> Result<RunReport, RuntimeError> {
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

    let mut vm =
        Vm::new_live_in_module(Arc::clone(&vm_program), entry_idx).with_prog_args(prog_args);
    let raw_return = vm.invoke_module_fn(entry_idx, "main", Vec::new(), None)?;
    let return_value = match raw_return {
        Value::Future(fut) => fut.await_val()?,
        other => other,
    };
    let stdout = vm.take_stdout();
    let logs = vm.take_logs();
    let trace = vm.take_trace();
    Ok(RunReport {
        file: vm_program.file.clone(),
        module_name: vm_program.module_name.clone(),
        return_value,
        stdout,
        logs,
        trace,
    })
}

pub fn run_module_profiled(file: &str, module: &Module) -> Result<ProfileReport, RuntimeError> {
    let program = Arc::new(Program::from_module(file, module));
    if !program.functions.contains_key("main") {
        return Err(RuntimeError::new(
            RuntimeErrorKind::MissingMain,
            format!("no `fn main()` found in `{file}`"),
        ));
    }

    let mut vm = Vm::new_live(Arc::clone(&program)).with_profiler();
    let start = Instant::now();
    let raw_return = vm.call_function("main", Vec::new())?;
    let return_value = match raw_return {
        Value::Future(fut) => fut.await_val()?,
        other => other,
    };
    let total_ns = start.elapsed().as_nanos() as u64;
    let (entries, folded_stacks) = vm.take_profile();
    let stdout = vm.take_stdout();
    let logs = vm.take_logs();
    Ok(ProfileReport {
        file: file.to_string(),
        module_name: program.module_name.clone(),
        return_value,
        total_ns,
        entries,
        folded_stacks,
        stdout,
        logs,
    })
}

pub fn run_program_profiled(program: &LoadedProgram) -> Result<ProfileReport, RuntimeError> {
    run_program_profiled_with_args(program, None)
}

pub fn run_program_profiled_with_args(
    program: &LoadedProgram,
    prog_args: Option<Vec<String>>,
) -> Result<ProfileReport, RuntimeError> {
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

    let mut vm = Vm::new_live_in_module(Arc::clone(&vm_program), entry_idx)
        .with_prog_args(prog_args)
        .with_profiler();
    let start = Instant::now();
    let raw_return = vm.invoke_module_fn(entry_idx, "main", Vec::new(), None)?;
    let return_value = match raw_return {
        Value::Future(fut) => fut.await_val()?,
        other => other,
    };
    let total_ns = start.elapsed().as_nanos() as u64;
    let (entries, folded_stacks) = vm.take_profile();
    let stdout = vm.take_stdout();
    let logs = vm.take_logs();
    Ok(ProfileReport {
        file: vm_program.file.clone(),
        module_name: vm_program.module_name.clone(),
        return_value,
        total_ns,
        entries,
        folded_stacks,
        stdout,
        logs,
    })
}

pub fn run_function(
    file: &str,
    module: &Module,
    fn_name: &str,
    args: Vec<Value>,
) -> Result<RunReport, RuntimeError> {
    let program = Arc::new(Program::from_module(file, module));
    let mut vm = Vm::new_live(Arc::clone(&program));
    let return_value = vm.call_function(fn_name, args)?;
    let stdout = vm.take_stdout();
    let logs = vm.take_logs();
    let trace = vm.take_trace();
    Ok(RunReport {
        file: file.to_string(),
        module_name: program.module_name.clone(),
        return_value,
        stdout,
        logs,
        trace,
    })
}

pub fn run_tests(
    file: &str,
    _source: &str,
    module: &Module,
    trace_dir: Option<&Path>,
) -> TestReport {
    let program = Arc::new(Program::from_module(file, module));
    run_compiled_program_tests(&program, trace_dir)
}

pub fn run_program_tests(program: &LoadedProgram, trace_dir: Option<&Path>) -> TestReport {
    let vm_program = Arc::new(Program::from_loaded_program(program));
    run_compiled_program_tests(&vm_program, trace_dir)
}

fn run_compiled_program_tests(program: &Arc<Program>, trace_dir: Option<&Path>) -> TestReport {
    let mut results = Vec::new();

    for (mod_idx, m_env) in program.modules.iter().enumerate() {
        for test in &m_env.tests {
            let mut vm = Vm::new_live_in_module(Arc::clone(program), mod_idx);
            let outcome = vm.run_test_in_module(mod_idx, test);
            let (passed, return_value, error) = match outcome {
                Ok(val) => (true, Some(val), None),
                Err(err) => (false, None, Some(err.to_string())),
            };

            let stdout = vm.take_stdout();
            let logs = vm.take_logs();
            let trace = vm.take_trace();

            let doc = TraceDocument {
                file: m_env.file.clone(),
                module_name: m_env.module_name.clone(),
                target_kind: "test".into(),
                target_name: test.name.clone(),
                args: Vec::new(),
                passed,
                return_value,
                error: error.clone(),
                stdout: stdout.clone(),
                logs: logs.clone(),
                events: trace.clone(),
            };
            let trace_json = doc.to_json();
            let trace_file = fuzz::write_trace_if_requested(trace_dir, &test.name, &trace_json);
            let stored_trace_json = if !passed || trace_dir.is_some() {
                Some(trace_json)
            } else {
                None
            };

            results.push(TestCaseResult {
                name: test.name.clone(),
                kind: TestKind::UnitTest,
                passed,
                iterations: 1,
                stdout,
                logs,
                error,
                counterexample: None,
                trace,
                trace_json: stored_trace_json,
                trace_file,
            });
        }
    }

    let prop_results = fuzz::fuzz_contract_functions(program, trace_dir);
    results.extend(prop_results);

    TestReport {
        file: program.file.clone(),
        module_name: program.module_name.clone(),
        results,
    }
}

pub fn replay_trace(trace_json: &str, source: &str) -> Result<ReplayReport, RuntimeError> {
    let doc = TraceDocument::from_json(trace_json)?;
    let module = parse_module(source).map_err(|errs| {
        let msgs: Vec<String> = errs.into_iter().map(|e| e.message).collect();
        RuntimeError::new(
            RuntimeErrorKind::ParseError,
            format!("failed to parse source for replay: {}", msgs.join("; ")),
        )
    })?;

    let program = Arc::new(Program::from_module(&doc.file, &module));
    replay_compiled_program_trace(doc, &program)
}

pub fn replay_program_trace(
    trace_json: &str,
    program: &LoadedProgram,
) -> Result<ReplayReport, RuntimeError> {
    let doc = TraceDocument::from_json(trace_json)?;
    let vm_program = Arc::new(Program::from_loaded_program(program));
    replay_compiled_program_trace(doc, &vm_program)
}

fn replay_compiled_program_trace(
    doc: TraceDocument,
    program: &Arc<Program>,
) -> Result<ReplayReport, RuntimeError> {
    let target_mod_idx = locate_replay_module(program, &doc);
    let mut vm = Vm::new_replay_in_module(Arc::clone(program), target_mod_idx, doc.events.clone());

    let exec_res = match doc.target_kind.as_str() {
        "test" => {
            let (mod_idx, test) = find_test_for_replay(program, target_mod_idx, &doc.target_name)
                .ok_or_else(|| {
                    RuntimeError::new(
                        RuntimeErrorKind::UndefinedSymbol,
                        format!("test `{}` not found in source", doc.target_name),
                    )
                })?;
            vm.run_test_in_module(mod_idx, &test)
        }
        "fn" => {
            let mod_idx = find_fn_module_for_replay(program, target_mod_idx, &doc.target_name)
                .ok_or_else(|| {
                    RuntimeError::new(
                        RuntimeErrorKind::UndefinedSymbol,
                        format!("function `{}` not found in source", doc.target_name),
                    )
                })?;
            vm.invoke_module_fn(mod_idx, &doc.target_name, doc.args.clone(), None)
        }
        other => {
            return Err(RuntimeError::new(
                RuntimeErrorKind::InvalidTrace,
                format!("unsupported trace target_kind `{other}`"),
            ));
        }
    };

    let recorded_outcome = if let Some(val) = &doc.return_value {
        format!("ok:{val}")
    } else {
        format!("err:{}", doc.error.as_deref().unwrap_or(""))
    };

    let (replayed_passed, replayed_outcome, mut mismatch_reason) = match &exec_res {
        Ok(val) => (true, format!("ok:{val}"), None),
        Err(err) if err.kind == RuntimeErrorKind::TraceMismatch => {
            (false, format!("err:{err}"), Some(err.message.clone()))
        }
        Err(err) => (false, format!("err:{err}"), None),
    };

    let stdout = vm.take_stdout();
    let logs = vm.take_logs();
    let trace = vm.take_trace();

    let events_replayed = match vm.verify_replay_consumed() {
        Ok(count) => count,
        Err(err) => {
            if mismatch_reason.is_none() {
                mismatch_reason = Some(err.message);
            }
            trace.len()
        }
    };

    if mismatch_reason.is_none() && replayed_passed != doc.passed {
        mismatch_reason = Some(format!(
            "outcome status mismatch: recorded passed={}, replayed passed={}",
            doc.passed, replayed_passed
        ));
    }
    if mismatch_reason.is_none() && replayed_outcome != recorded_outcome {
        mismatch_reason = Some(format!(
            "outcome value mismatch: recorded `{recorded_outcome}`, replayed `{replayed_outcome}`"
        ));
    }

    let matched = mismatch_reason.is_none();

    Ok(ReplayReport {
        target_kind: doc.target_kind,
        target_name: doc.target_name,
        matched,
        recorded_passed: doc.passed,
        replayed_passed,
        events_replayed,
        recorded_outcome,
        replayed_outcome,
        stdout,
        logs,
        mismatch_reason,
    })
}

fn locate_replay_module(program: &Program, doc: &TraceDocument) -> usize {
    if let Some(idx) = program
        .modules
        .iter()
        .position(|m| m.file == doc.file && m.module_name == doc.module_name)
    {
        return idx;
    }
    if !doc.module_name.is_empty()
        && let Some(idx) = program
            .modules
            .iter()
            .position(|m| m.module_name == doc.module_name)
    {
        return idx;
    }
    if let Some(idx) = program.modules.iter().position(|m| m.file == doc.file) {
        return idx;
    }
    program.entry_module_idx
}

fn find_test_for_replay(
    program: &Program,
    preferred_mod_idx: usize,
    test_name: &str,
) -> Option<(usize, vitro_syntax::TestDecl)> {
    if let Some(m) = program.modules.get(preferred_mod_idx)
        && let Some(t) = m.tests.iter().find(|t| t.name == test_name)
    {
        return Some((preferred_mod_idx, t.clone()));
    }
    for (idx, m) in program.modules.iter().enumerate() {
        if let Some(t) = m.tests.iter().find(|t| t.name == test_name) {
            return Some((idx, t.clone()));
        }
    }
    None
}

fn find_fn_module_for_replay(
    program: &Program,
    preferred_mod_idx: usize,
    fn_name: &str,
) -> Option<usize> {
    if program
        .modules
        .get(preferred_mod_idx)
        .is_some_and(|m| m.functions.contains_key(fn_name))
    {
        return Some(preferred_mod_idx);
    }
    program
        .modules
        .iter()
        .position(|m| m.functions.contains_key(fn_name))
}
