pub mod error;
pub mod fuzz;
pub mod json;
pub mod report;
pub mod value;
pub mod vm;

use std::path::Path;

pub use vitro_check;
pub use vitro_syntax;

use vitro_syntax::{Module, parse_module};

pub use error::{RuntimeError, RuntimeErrorKind};
pub use fuzz::{DEFAULT_FUZZ_ITERATIONS, SplitMix64};
pub use report::{
    CapabilityTraceEvent, ReplayReport, RunReport, TestCaseResult, TestKind, TestReport,
    TraceDocument, sanitize_name,
};
pub use value::{EnumVariantKind, LogEntry, Value, ValueKey};
pub use vm::{Program, Vm};

pub fn run_main(file: &str, module: &Module) -> Result<RunReport, RuntimeError> {
    let program = Program::from_module(file, module);
    if !program.functions.contains_key("main") {
        return Err(RuntimeError::new(
            RuntimeErrorKind::MissingMain,
            format!("no `fn main()` found in `{file}`"),
        ));
    }

    let mut vm = Vm::new_live(&program);
    let return_value = vm.call_function("main", Vec::new())?;
    let stdout = vm.stdout;
    let logs = vm.logs;
    let trace = vm.trace;
    Ok(RunReport {
        file: file.to_string(),
        module_name: program.module_name,
        return_value,
        stdout,
        logs,
        trace,
    })
}

pub fn run_function(
    file: &str,
    module: &Module,
    fn_name: &str,
    args: Vec<Value>,
) -> Result<RunReport, RuntimeError> {
    let program = Program::from_module(file, module);
    let mut vm = Vm::new_live(&program);
    let return_value = vm.call_function(fn_name, args)?;
    let stdout = vm.stdout;
    let logs = vm.logs;
    let trace = vm.trace;
    Ok(RunReport {
        file: file.to_string(),
        module_name: program.module_name,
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
    let program = Program::from_module(file, module);
    let mut results = Vec::new();

    for test in &program.tests {
        let mut vm = Vm::new_live(&program);
        let outcome = vm.run_test(test);
        let (passed, return_value, error) = match outcome {
            Ok(val) => (true, Some(val), None),
            Err(err) => (false, None, Some(err.to_string())),
        };

        let doc = TraceDocument {
            file: file.to_string(),
            module_name: program.module_name.clone(),
            target_kind: "test".into(),
            target_name: test.name.clone(),
            args: Vec::new(),
            passed,
            return_value,
            error: error.clone(),
            stdout: vm.stdout.clone(),
            logs: vm.logs.clone(),
            events: vm.trace.clone(),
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
            stdout: vm.stdout,
            logs: vm.logs,
            error,
            counterexample: None,
            trace: vm.trace,
            trace_json: stored_trace_json,
            trace_file,
        });
    }

    let prop_results = fuzz::fuzz_contract_functions(&program, trace_dir);
    results.extend(prop_results);

    TestReport {
        file: file.to_string(),
        module_name: program.module_name,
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

    let program = Program::from_module(&doc.file, &module);
    let mut vm = Vm::new_replay(&program, doc.events.clone());

    let exec_res = match doc.target_kind.as_str() {
        "test" => {
            let test = program
                .tests
                .iter()
                .find(|t| t.name == doc.target_name)
                .ok_or_else(|| {
                    RuntimeError::new(
                        RuntimeErrorKind::UndefinedSymbol,
                        format!("test `{}` not found in source", doc.target_name),
                    )
                })?;
            vm.run_test(test)
        }
        "fn" => {
            if !program.functions.contains_key(&doc.target_name) {
                return Err(RuntimeError::new(
                    RuntimeErrorKind::UndefinedSymbol,
                    format!("function `{}` not found in source", doc.target_name),
                ));
            }
            vm.call_function(&doc.target_name, doc.args.clone())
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

    let events_replayed = match vm.verify_replay_consumed() {
        Ok(count) => count,
        Err(err) => {
            if mismatch_reason.is_none() {
                mismatch_reason = Some(err.message);
            }
            vm.trace.len()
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
        stdout: vm.stdout,
        logs: vm.logs,
        mismatch_reason,
    })
}
