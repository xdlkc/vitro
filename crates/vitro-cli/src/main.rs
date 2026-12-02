use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use vitro_check::{
    CheckReport, Diagnostic, LoadedProgram, Severity, check_program, load_program, query_impact,
    query_module,
};
use vitro_codegen::{build_native_binary, build_program_binary, emit_program_rust, emit_rust};
use vitro_edit::{add_enum_variant, apply_add_effect, format_source, replace_fn_body};
use vitro_syntax::{Item, parse_module};
use vitro_vm::{TraceDocument, replay_program_trace, run_program_main, run_program_tests};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        print_help();
        return ExitCode::from(2);
    }

    match args[0].as_str() {
        "-h" | "--help" | "help" => {
            print_help();
            ExitCode::SUCCESS
        }
        "-V" | "--version" | "version" => {
            println!("vitro {VERSION}");
            ExitCode::SUCCESS
        }
        "check" => run_check(&args[1..]),
        "query" => run_query(&args[1..]),
        "run" => run_cmd_run(&args[1..]),
        "test" => run_cmd_test(&args[1..]),
        "replay" => run_cmd_replay(&args[1..]),
        "build" => run_cmd_build(&args[1..]),
        "fmt" => run_cmd_fmt(&args[1..]),
        "edit" => run_cmd_edit(&args[1..]),
        "new" => run_cmd_new(&args[1..]),
        other => {
            eprintln!("error: unknown subcommand `{other}`");
            eprintln!("Run `vitro --help` for usage.");
            ExitCode::from(2)
        }
    }
}

fn print_help() {
    println!(
        "\
vitro {VERSION} — Vitro compiler, sandbox VM, AOT builder, and agent toolchain

USAGE:
  vitro check [--json] <path...>
  vitro query [--json] [--impact] <path> [symbol]
  vitro run [--json] <path>
  vitro test [--json] [--trace-dir <dir>] <path...>
  vitro replay [--json] [--source <path>] <trace.json>
  vitro build [--emit-rust] [-o <output>] <path>
  vitro fmt [--check] <path...>
  vitro edit [--json] <add-effect|replace-fn|add-variant> ...
  vitro new <dir>
  vitro --help | --version

SUBCOMMANDS:
  check    Type, effect, and exhaustiveness check .vt files, projects, or directories
  query    Inspect module symbols, signatures, effects, contracts, and impact
  run      Typecheck and execute `fn main()` inside the deterministic VM
  test     Run unit tests and seeded contract property tests across .vt files or projects
  replay   Deterministically replay a recorded capability trace JSON
  build    Compile a .vt file or project to a native binary (or emit Rust source)
  fmt      Format .vt files into canonical syntax (or check formatting)
  edit     Perform AST-backed semantic edits (`add-effect`, `replace-fn`, `add-variant`)
  new      Scaffold a runnable multi-file Vitro project (`vitro.toml` + `src/`)"
    );
}

fn run_check(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut inputs = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => {
                println!("USAGE: vitro check [--json] <path...>");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro check`");
                return ExitCode::from(2);
            }
            path => inputs.push(PathBuf::from(path)),
        }
    }

    if inputs.is_empty() {
        eprintln!("error: `vitro check` requires at least one file or directory path");
        return ExitCode::from(2);
    }

    let targets = match collect_program_targets(&inputs) {
        Ok(t) => t,
        Err(msg) => {
            eprintln!("error: {msg}");
            return ExitCode::from(2);
        }
    };

    let mut total_files = 0usize;
    let mut all_diagnostics = Vec::new();
    let mut covered_files: HashSet<PathBuf> = HashSet::new();

    for target in targets {
        let target_path = target.path().to_path_buf();
        if let TargetKind::StandaloneFile = target.kind()
            && covered_files.contains(&canonical_or_raw(&target_path))
        {
            continue;
        }

        match load_program(&target_path) {
            Ok(program) => {
                let mut any_new = false;
                for m in &program.modules {
                    if covered_files.insert(canonical_or_raw(Path::new(&m.file))) {
                        any_new = true;
                    }
                }
                if !any_new && matches!(target.kind(), TargetKind::StandaloneFile) {
                    continue;
                }
                let report = check_program(&program);
                total_files += report.files_checked;
                all_diagnostics.extend(report.diagnostics);
            }
            Err(diags) => {
                covered_files.insert(canonical_or_raw(&target_path));
                total_files += 1;
                all_diagnostics.extend(diags);
            }
        }
    }

    let report = CheckReport {
        files_checked: total_files,
        diagnostics: all_diagnostics,
    };

    if json {
        println!("{}", report.to_json());
    } else {
        println!("{}", report.to_human());
    }

    if report.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn run_query(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut impact = false;
    let mut positional = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "--impact" => impact = true,
            "-h" | "--help" => {
                println!("USAGE: vitro query [--json] [--impact] <path> [symbol]");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro query`");
                return ExitCode::from(2);
            }
            val => positional.push(val),
        }
    }

    if positional.is_empty() || positional.len() > 2 {
        eprintln!("error: `vitro query` expects `<path> [symbol]`");
        return ExitCode::from(2);
    }

    let target_path = positional[0];
    let symbol_filter = positional.get(1).copied();

    if impact && symbol_filter.is_none() {
        eprintln!("error: `vitro query --impact` requires `<symbol>`");
        return ExitCode::from(2);
    }

    let program = match load_program_for_cmd(target_path, json) {
        Ok(p) => p,
        Err(code) => return code,
    };

    if impact {
        let sym = symbol_filter.expect("checked above");
        if program.modules.len() == 1 {
            let lm = &program.modules[0];
            let report = query_impact(&lm.file, &lm.module, sym);
            if json {
                println!("{}", report.to_json());
            } else {
                println!("{}", report.to_human());
            }
            return ExitCode::SUCCESS;
        }

        let reports: Vec<_> = program
            .modules
            .iter()
            .map(|lm| query_impact(&lm.file, &lm.module, sym))
            .collect();
        if json {
            let mut out = String::from("{\n");
            out.push_str("  \"schema_version\": \"0.1\",\n");
            out.push_str(&format!(
                "  \"symbol\": \"{}\",\n",
                vitro_check::diagnostic::json_escape(sym)
            ));
            out.push_str("  \"reports\": [\n");
            for (idx, r) in reports.iter().enumerate() {
                out.push_str(&indent_json(&r.to_json(), 4));
                if idx + 1 < reports.len() {
                    out.push_str(",\n");
                } else {
                    out.push('\n');
                }
            }
            out.push_str("  ]\n}");
            println!("{out}");
        } else {
            let non_empty: Vec<_> = reports
                .iter()
                .filter(|r| !r.callers.is_empty())
                .collect();
            let to_print: Vec<_> = if non_empty.is_empty() {
                reports.iter().collect()
            } else {
                non_empty
            };
            for (idx, r) in to_print.iter().enumerate() {
                if idx > 0 {
                    println!();
                }
                println!("{}", r.to_human());
            }
        }
        return ExitCode::SUCCESS;
    }

    if program.modules.len() == 1 {
        let lm = &program.modules[0];
        let report = query_module(&lm.file, &lm.module, symbol_filter);
        if json {
            println!("{}", report.to_json());
        } else {
            println!("{}", report.to_human());
        }
        return if symbol_filter.is_some() && report.symbols.is_empty() {
            ExitCode::from(1)
        } else {
            ExitCode::SUCCESS
        };
    }

    let all_reports: Vec<_> = program
        .modules
        .iter()
        .map(|lm| query_module(&lm.file, &lm.module, symbol_filter))
        .collect();
    let matched_reports: Vec<_> = if symbol_filter.is_some() {
        all_reports
            .into_iter()
            .filter(|r| !r.symbols.is_empty())
            .collect()
    } else {
        all_reports
    };

    if let Some(sym) = symbol_filter
        && matched_reports.is_empty()
    {
        if json {
            let empty_report =
                query_module(target_path, &program.modules[0].module, symbol_filter);
            println!("{}", empty_report.to_json());
        } else {
            println!("No symbol matching `{sym}` in `{target_path}`");
        }
        return ExitCode::from(1);
    }

    if matched_reports.len() == 1 {
        if json {
            println!("{}", matched_reports[0].to_json());
        } else {
            println!("{}", matched_reports[0].to_human());
        }
    } else if json {
        let mut out = String::from("{\n");
        out.push_str("  \"schema_version\": \"0.1\",\n");
        out.push_str("  \"reports\": [\n");
        for (idx, r) in matched_reports.iter().enumerate() {
            out.push_str(&indent_json(&r.to_json(), 4));
            if idx + 1 < matched_reports.len() {
                out.push_str(",\n");
            } else {
                out.push('\n');
            }
        }
        out.push_str("  ]\n}");
        println!("{out}");
    } else {
        for (idx, r) in matched_reports.iter().enumerate() {
            if idx > 0 {
                println!();
            }
            println!("{}", r.to_human());
        }
    }

    ExitCode::SUCCESS
}

fn run_cmd_run(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut positional = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => {
                println!("USAGE: vitro run [--json] <path>");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro run`");
                return ExitCode::from(2);
            }
            val => positional.push(val),
        }
    }

    if positional.len() != 1 {
        eprintln!("error: `vitro run` expects `<path>`");
        return ExitCode::from(2);
    }

    let target_path = positional[0];
    let program = match load_program_for_cmd(target_path, json) {
        Ok(p) => p,
        Err(code) => return code,
    };

    if let Err(code) = static_check_program(&program, json) {
        return code;
    }

    match run_program_main(&program) {
        Ok(report) => {
            if json {
                println!("{}", report.to_json());
            } else {
                println!("{}", report.to_human());
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            if json {
                println!(
                    "{{\n  \"schema_version\": \"0.1\",\n  \"ok\": false,\n  \"file\": \"{}\",\n  \"error\": \"{}\"\n}}",
                    vitro_check::diagnostic::json_escape(target_path),
                    vitro_check::diagnostic::json_escape(&err.to_string())
                );
            } else {
                eprintln!("runtime error: {err}");
            }
            ExitCode::from(1)
        }
    }
}

fn run_cmd_test(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut trace_dir: Option<PathBuf> = None;
    let mut inputs = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json = true,
            "--trace-dir" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("error: `--trace-dir` requires a directory path");
                    return ExitCode::from(2);
                }
                trace_dir = Some(PathBuf::from(&args[i]));
            }
            "-h" | "--help" => {
                println!("USAGE: vitro test [--json] [--trace-dir <dir>] <path...>");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro test`");
                return ExitCode::from(2);
            }
            path => inputs.push(PathBuf::from(path)),
        }
        i += 1;
    }

    if inputs.is_empty() {
        eprintln!("error: `vitro test` requires at least one file or directory path");
        return ExitCode::from(2);
    }

    let targets = match collect_program_targets(&inputs) {
        Ok(t) => t,
        Err(msg) => {
            eprintln!("error: {msg}");
            return ExitCode::from(2);
        }
    };

    let mut programs: Vec<LoadedProgram> = Vec::new();
    let mut covered_files: HashSet<PathBuf> = HashSet::new();
    let mut check_files_count = 0usize;
    let mut check_diags: Vec<Diagnostic> = Vec::new();

    for target in targets {
        let target_path = target.path().to_path_buf();
        if let TargetKind::StandaloneFile = target.kind()
            && covered_files.contains(&canonical_or_raw(&target_path))
        {
            continue;
        }

        match load_program(&target_path) {
            Ok(program) => {
                let mut any_new = false;
                for m in &program.modules {
                    if covered_files.insert(canonical_or_raw(Path::new(&m.file))) {
                        any_new = true;
                    }
                }
                if !any_new && matches!(target.kind(), TargetKind::StandaloneFile) {
                    continue;
                }
                let report = check_program(&program);
                check_files_count += report.files_checked;
                check_diags.extend(report.diagnostics);
                programs.push(program);
            }
            Err(diags) => {
                covered_files.insert(canonical_or_raw(&target_path));
                check_files_count += 1;
                check_diags.extend(diags);
            }
        }
    }

    let check_report = CheckReport {
        files_checked: check_files_count,
        diagnostics: check_diags,
    };
    if !check_report.is_ok() {
        if json {
            println!("{}", check_report.to_json());
        } else {
            eprintln!("{}", check_report.to_human());
        }
        return ExitCode::from(1);
    }

    let mut reports = Vec::with_capacity(programs.len());
    for program in &programs {
        reports.push(run_program_tests(program, trace_dir.as_deref()));
    }

    let total_passed: usize = reports.iter().map(|r| r.passed_count()).sum();
    let total_failed: usize = reports.iter().map(|r| r.failed_count()).sum();
    let total_cases: usize = reports.iter().map(|r| r.results.len()).sum();
    let all_ok = total_failed == 0;

    if json {
        if reports.len() == 1 {
            println!("{}", reports[0].to_json());
        } else {
            let mut out = String::from("{\n");
            out.push_str("  \"schema_version\": \"0.1\",\n");
            out.push_str(&format!("  \"ok\": {all_ok},\n"));
            out.push_str(&format!("  \"files_tested\": {},\n", reports.len()));
            out.push_str(&format!("  \"passed\": {total_passed},\n"));
            out.push_str(&format!("  \"failed\": {total_failed},\n"));
            out.push_str(&format!("  \"total\": {total_cases},\n"));
            out.push_str("  \"reports\": [\n");
            for (idx, r) in reports.iter().enumerate() {
                let indented = indent_json(&r.to_json(), 4);
                out.push_str(&indented);
                if idx + 1 < reports.len() {
                    out.push_str(",\n");
                } else {
                    out.push('\n');
                }
            }
            out.push_str("  ]\n}");
            println!("{out}");
        }
    } else {
        for (idx, r) in reports.iter().enumerate() {
            if idx > 0 {
                println!();
            }
            println!("{}", r.to_human());
        }
        if reports.len() > 1 {
            println!(
                "\nTotal: {} target(s), {} passed, {} failed, {} total",
                reports.len(),
                total_passed,
                total_failed,
                total_cases
            );
        }
    }

    if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn run_cmd_replay(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut source_override: Option<String> = None;
    let mut positional = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json = true,
            "--source" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("error: `--source` requires a `.vt` or project path");
                    return ExitCode::from(2);
                }
                source_override = Some(args[i].clone());
            }
            "-h" | "--help" => {
                println!("USAGE: vitro replay [--json] [--source <path>] <trace.json>");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro replay`");
                return ExitCode::from(2);
            }
            val => positional.push(val.to_string()),
        }
        i += 1;
    }

    if positional.len() != 1 {
        eprintln!("error: `vitro replay` expects `<trace.json>`");
        return ExitCode::from(2);
    }

    let trace_path = &positional[0];
    let trace_json = match fs::read_to_string(trace_path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: failed to read `{trace_path}`: {err}");
            return ExitCode::from(2);
        }
    };

    let doc = match TraceDocument::from_json(&trace_json) {
        Ok(d) => d,
        Err(err) => {
            eprintln!("error: invalid trace `{trace_path}`: {err}");
            return ExitCode::from(1);
        }
    };

    let source_path = source_override.unwrap_or_else(|| doc.file.clone());
    if !Path::new(&source_path).exists() {
        eprintln!("error: failed to read source `{source_path}`: path does not exist");
        return ExitCode::from(2);
    }

    let program = match load_program(Path::new(&source_path)) {
        Ok(p) => p,
        Err(diags) => {
            if json {
                let msg = diags
                    .iter()
                    .map(|d| d.message.as_str())
                    .collect::<Vec<_>>()
                    .join("; ");
                println!(
                    "{{\n  \"schema_version\": \"0.1\",\n  \"matched\": false,\n  \"error\": \"{}\"\n}}",
                    vitro_check::diagnostic::json_escape(&msg)
                );
            } else {
                let report = CheckReport {
                    files_checked: 1,
                    diagnostics: diags,
                };
                eprintln!("{}", report.to_human());
            }
            return ExitCode::from(1);
        }
    };

    match replay_program_trace(&trace_json, &program) {
        Ok(report) => {
            if json {
                println!("{}", report.to_json());
            } else {
                println!("{}", report.to_human());
            }
            if report.matched {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(err) => {
            if json {
                println!(
                    "{{\n  \"schema_version\": \"0.1\",\n  \"matched\": false,\n  \"error\": \"{}\"\n}}",
                    vitro_check::diagnostic::json_escape(&err.to_string())
                );
            } else {
                eprintln!("replay error: {err}");
            }
            ExitCode::from(1)
        }
    }
}

fn run_cmd_build(args: &[String]) -> ExitCode {
    let mut emit_rust_only = false;
    let mut output_path: Option<PathBuf> = None;
    let mut positional = Vec::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--emit-rust" => emit_rust_only = true,
            "-o" | "--output" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("error: `-o` requires an output path");
                    return ExitCode::from(2);
                }
                output_path = Some(PathBuf::from(&args[i]));
            }
            "-h" | "--help" => {
                println!("USAGE: vitro build [--emit-rust] [-o <output>] <path>");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro build`");
                return ExitCode::from(2);
            }
            val => positional.push(val.to_string()),
        }
        i += 1;
    }

    if positional.len() != 1 {
        eprintln!("error: `vitro build` expects `<path>`");
        return ExitCode::from(2);
    }

    let target_path = &positional[0];
    let program = match load_program_for_cmd(target_path, false) {
        Ok(p) => p,
        Err(code) => return code,
    };

    if let Err(code) = static_check_program(&program, false) {
        return code;
    }

    let is_single_standalone = program.modules.len() == 1 && program.manifest.is_none();

    if emit_rust_only {
        let res = if is_single_standalone {
            emit_rust(&program.modules[0].module)
        } else {
            emit_program_rust(&program)
        };
        match res {
            Ok(rust_src) => {
                print!("{rust_src}");
                return ExitCode::SUCCESS;
            }
            Err(err) => {
                eprintln!("codegen error: {err}");
                return ExitCode::from(1);
            }
        }
    }

    let out_path = output_path.unwrap_or_else(|| default_build_output(target_path, &program));

    let res = if is_single_standalone {
        build_native_binary(&program.modules[0].module, &out_path)
    } else {
        build_program_binary(&program, &out_path)
    };

    match res {
        Ok(report) => {
            println!(
                "Built {} ({} bytes Rust)",
                report.output_path.display(),
                report.emitted_rust_bytes
            );
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("build error: {err}");
            ExitCode::from(1)
        }
    }
}

fn default_build_output(target_path: &str, program: &LoadedProgram) -> PathBuf {
    if let Some(manifest) = &program.manifest {
        return PathBuf::from(format!("./{}", manifest.name));
    }
    let path = Path::new(target_path);
    let stem = if path.is_dir() {
        path.file_name().and_then(|s| s.to_str())
    } else {
        path.file_stem().and_then(|s| s.to_str())
    }
    .unwrap_or("vitro_out");
    PathBuf::from(format!("./{stem}"))
}

fn run_cmd_fmt(args: &[String]) -> ExitCode {
    let mut check_only = false;
    let mut inputs = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--check" => check_only = true,
            "-h" | "--help" => {
                println!("USAGE: vitro fmt [--check] <path...>");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro fmt`");
                return ExitCode::from(2);
            }
            path => inputs.push(PathBuf::from(path)),
        }
    }

    if inputs.is_empty() {
        eprintln!("error: `vitro fmt` requires at least one file or directory path");
        return ExitCode::from(2);
    }

    let loaded = match load_vt_files(&inputs) {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("error: {msg}");
            return ExitCode::from(2);
        }
    };

    let mut changed = Vec::new();
    for (file_path, source) in &loaded {
        let formatted = match format_source(source) {
            Ok(s) => s,
            Err(errs) => {
                for e in errs {
                    eprintln!(
                        "error[E0001]: {} ({file_path}:{}:{})",
                        e.message, e.span.line, e.span.col
                    );
                }
                return ExitCode::from(1);
            }
        };
        if &formatted != source {
            if !check_only && let Err(err) = fs::write(file_path, &formatted) {
                eprintln!("error: failed to write `{file_path}`: {err}");
                return ExitCode::from(1);
            }
            changed.push(file_path.clone());
        }
    }

    if check_only {
        if changed.is_empty() {
            println!("OK: {} file(s) formatted", loaded.len());
            ExitCode::SUCCESS
        } else {
            for file in &changed {
                println!("Needs formatting: {file}");
            }
            ExitCode::from(1)
        }
    } else {
        println!(
            "Formatted {} file(s) ({} updated)",
            loaded.len(),
            changed.len()
        );
        ExitCode::SUCCESS
    }
}

fn run_cmd_edit(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut dry_run = false;
    let mut positional = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "--dry-run" => dry_run = true,
            "-h" | "--help" => {
                println!(
                    "\
USAGE:
  vitro edit [--json] add-effect [--dry-run] <file.vt> <fn_name> <effect>
  vitro edit [--json] replace-fn [--dry-run] <file.vt> <fn_name> <new_body>
  vitro edit [--json] add-variant [--dry-run] <file.vt> <enum_name> <variant_decl>"
                );
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro edit`");
                return ExitCode::from(2);
            }
            val => positional.push(val),
        }
    }

    if positional.is_empty() {
        eprintln!(
            "error: `vitro edit` requires an operation (`add-effect`, `replace-fn`, or `add-variant`)"
        );
        return ExitCode::from(2);
    }

    let op = positional[0];
    let rest = &positional[1..];
    if rest.len() != 3 {
        eprintln!("error: `vitro edit {op}` expects 3 arguments");
        return ExitCode::from(2);
    }

    let file_path = rest[0];
    let target = rest[1];
    let value = rest[2];

    let source = match fs::read_to_string(file_path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: failed to read `{file_path}`: {err}");
            return ExitCode::from(2);
        }
    };

    let res = match op {
        "add-effect" => apply_add_effect(file_path, &source, target, value),
        "replace-fn" => replace_fn_body(file_path, &source, target, value),
        "add-variant" => add_enum_variant(file_path, &source, target, value),
        other => {
            eprintln!("error: unknown edit operation `{other}`");
            return ExitCode::from(2);
        }
    };

    if res.applied
        && !dry_run
        && let Some(formatted) = &res.formatted_source
        && let Err(err) = fs::write(file_path, formatted)
    {
        eprintln!("error: failed to write `{file_path}`: {err}");
        return ExitCode::from(1);
    }

    if json {
        println!("{}", res.to_json());
    } else {
        println!("{}", res.to_human());
    }

    if res.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn run_cmd_new(args: &[String]) -> ExitCode {
    let mut positional = Vec::new();
    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("USAGE: vitro new <dir>");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro new`");
                return ExitCode::from(2);
            }
            val => positional.push(val),
        }
    }

    if positional.len() != 1 {
        eprintln!("error: `vitro new` expects `<dir>`");
        return ExitCode::from(2);
    }

    let target_dir = PathBuf::from(positional[0]);
    let manifest_path = target_dir.join("vitro.toml");
    let src_dir = target_dir.join("src");
    let models_path = src_dir.join("models.vt");
    let main_path = src_dir.join("main.vt");

    if manifest_path.exists() || main_path.exists() {
        eprintln!(
            "error: target `{}` already contains a Vitro project",
            target_dir.display()
        );
        return ExitCode::from(1);
    }

    let pkg_name = sanitize_package_name(&target_dir);
    let manifest_src = format!(
        "[package]\nname = \"{pkg_name}\"\nversion = \"0.1.0\"\nentry = \"src/main.vt\"\n"
    );

    let models_raw = r#"module models

pub type NonEmpty = String(len >= 1)

pub struct Greeting {
  target: NonEmpty,
  count: Int,
}

pub fn format_greeting(g: Greeting) -> String {
  "Hello, " + g.target + " (#" + to_string(g.count) + ")!"
}
"#;
    let main_raw = r#"module main

import models::{Greeting, format_greeting}

fn main() -> Unit effects [io.write] {
  let g = Greeting { target: "world", count: 1 }
  io.println(format_greeting(g))
}

test "formats greeting" {
  let g = Greeting { target: "vitro", count: 2 }
  assert(format_greeting(g) == "Hello, vitro (#2)!", "greeting matches")
}
"#;

    let models_src = format_source(models_raw).expect("scaffolded models.vt must parse");
    let main_src = format_source(main_raw).expect("scaffolded main.vt must parse");

    if let Err(err) = fs::create_dir_all(&src_dir) {
        eprintln!("error: failed to create `{}`: {err}", src_dir.display());
        return ExitCode::from(1);
    }
    if let Err(err) = fs::write(&manifest_path, manifest_src) {
        eprintln!(
            "error: failed to write `{}`: {err}",
            manifest_path.display()
        );
        return ExitCode::from(1);
    }
    if let Err(err) = fs::write(&models_path, models_src) {
        eprintln!("error: failed to write `{}`: {err}", models_path.display());
        return ExitCode::from(1);
    }
    if let Err(err) = fs::write(&main_path, main_src) {
        eprintln!("error: failed to write `{}`: {err}", main_path.display());
        return ExitCode::from(1);
    }

    println!(
        "Created Vitro project `{pkg_name}` in `{}`\n  {}\n  {}\n  {}",
        target_dir.display(),
        manifest_path.display(),
        models_path.display(),
        main_path.display()
    );
    ExitCode::SUCCESS
}

fn sanitize_package_name(dir: &Path) -> String {
    let raw = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("vitro_app");
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch.to_ascii_lowercase());
        } else if ch == '-' || ch == ' ' {
            out.push('_');
        }
    }
    if out.is_empty() {
        return "vitro_app".to_string();
    }
    if out.as_bytes()[0].is_ascii_digit() {
        return format!("app_{out}");
    }
    out
}

fn load_program_for_cmd(target_path: &str, json: bool) -> Result<LoadedProgram, ExitCode> {
    let path = Path::new(target_path);
    if !path.exists() {
        eprintln!("error: path does not exist: `{target_path}`");
        return Err(ExitCode::from(2));
    }
    match load_program(path) {
        Ok(p) => Ok(p),
        Err(diags) => {
            let report = CheckReport {
                files_checked: 1,
                diagnostics: diags,
            };
            if json {
                println!("{}", report.to_json());
            } else {
                eprintln!("{}", report.to_human());
            }
            Err(ExitCode::from(1))
        }
    }
}

fn static_check_program(program: &LoadedProgram, json: bool) -> Result<(), ExitCode> {
    let report = check_program(program);
    if report.error_count() > 0 {
        if json {
            println!("{}", report.to_json());
        } else {
            eprintln!("{}", report.to_human());
        }
        return Err(ExitCode::from(1));
    }
    for d in &report.diagnostics {
        if d.severity == Severity::Warning && !json {
            eprintln!(
                "warning[{}]: {} ({}:{}:{})",
                d.code, d.message, d.file, d.span.line, d.span.col
            );
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TargetKind {
    Program,
    EntryWithImports,
    StandaloneFile,
}

#[derive(Debug, Clone)]
struct InputTarget {
    kind: TargetKind,
    path: PathBuf,
}

impl InputTarget {
    fn kind(&self) -> TargetKind {
        self.kind
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

fn collect_program_targets(inputs: &[PathBuf]) -> Result<Vec<InputTarget>, String> {
    let mut raw = Vec::new();
    for path in inputs {
        collect_targets_from_path(path, &mut raw)?;
    }

    if raw.is_empty() {
        return Err("no `.vt` files or `vitro.toml` projects found in specified path(s)".to_string());
    }

    // Order Programs first, then files that declare `import`, then standalone files
    // so multi-file entry points claim their dependencies before standalone scans.
    let mut ordered = Vec::with_capacity(raw.len());
    let mut seen = HashSet::new();
    for kind in [
        TargetKind::Program,
        TargetKind::EntryWithImports,
        TargetKind::StandaloneFile,
    ] {
        for item in &raw {
            if item.kind == kind && seen.insert(canonical_or_raw(&item.path)) {
                ordered.push(item.clone());
            }
        }
    }
    Ok(ordered)
}

fn collect_targets_from_path(path: &Path, out: &mut Vec<InputTarget>) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("path does not exist: `{}`", path.display()));
    }
    if path.file_name().and_then(|n| n.to_str()) == Some("vitro.toml") {
        out.push(InputTarget {
            kind: TargetKind::Program,
            path: path.to_path_buf(),
        });
        return Ok(());
    }
    if path.is_file() {
        let kind = classify_vt_file(path);
        out.push(InputTarget {
            kind,
            path: path.to_path_buf(),
        });
        return Ok(());
    }
    if path.is_dir() {
        if is_project_dir(path) {
            out.push(InputTarget {
                kind: TargetKind::Program,
                path: path.to_path_buf(),
            });
            return Ok(());
        }
        let entries = fs::read_dir(path)
            .map_err(|e| format!("cannot read directory `{}`: {e}", path.display()))?;
        let mut child_paths = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| format!("directory entry error: {e}"))?;
            child_paths.push(entry.path());
        }
        child_paths.sort();
        for p in child_paths {
            if p.is_dir() {
                collect_targets_from_path(&p, out)?;
            } else if p.extension().and_then(|s| s.to_str()) == Some("vt") {
                let kind = classify_vt_file(&p);
                out.push(InputTarget { kind, path: p });
            }
        }
        return Ok(());
    }
    Err(format!("unsupported path type: `{}`", path.display()))
}

fn is_project_dir(dir: &Path) -> bool {
    dir.join("vitro.toml").is_file()
        || dir.join("src").join("main.vt").is_file()
        || dir.join("main.vt").is_file()
}

fn classify_vt_file(path: &Path) -> TargetKind {
    if has_nearby_manifest(path) {
        return TargetKind::Program;
    }
    if let Ok(src) = fs::read_to_string(path)
        && let Ok(module) = parse_module(&src)
        && module.items.iter().any(|it| matches!(it, Item::Import(_)))
    {
        return TargetKind::EntryWithImports;
    }
    TargetKind::StandaloneFile
}

fn has_nearby_manifest(path: &Path) -> bool {
    let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Path::new("vitro.toml").is_file();
    };
    parent.join("vitro.toml").is_file()
        || parent
            .parent()
            .is_some_and(|gp| gp.join("vitro.toml").is_file())
}

fn canonical_or_raw(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn load_vt_files(inputs: &[PathBuf]) -> Result<Vec<(String, String)>, String> {
    let mut files = Vec::new();
    for path in inputs {
        collect_vt_files(path, &mut files)?;
    }
    files.sort();
    files.dedup();

    if files.is_empty() {
        return Err("no `.vt` files found in specified path(s)".to_string());
    }

    let mut loaded = Vec::with_capacity(files.len());
    for file in files {
        match fs::read_to_string(&file) {
            Ok(content) => loaded.push((file.to_string_lossy().into_owned(), content)),
            Err(err) => return Err(format!("failed to read `{}`: {err}", file.display())),
        }
    }
    Ok(loaded)
}

fn collect_vt_files(path: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if !path.exists() {
        return Err(format!("path does not exist: `{}`", path.display()));
    }
    if path.file_name().and_then(|n| n.to_str()) == Some("vitro.toml") {
        let root = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        return collect_vt_files(root, out);
    }
    if path.is_file() {
        out.push(path.to_path_buf());
        return Ok(());
    }
    if path.is_dir() {
        let entries = fs::read_dir(path)
            .map_err(|e| format!("cannot read directory `{}`: {e}", path.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| format!("directory entry error: {e}"))?;
            let p = entry.path();
            if p.is_dir() {
                collect_vt_files(&p, out)?;
            } else if p.extension().and_then(|s| s.to_str()) == Some("vt") {
                out.push(p);
            }
        }
        return Ok(());
    }
    Err(format!("unsupported path type: `{}`", path.display()))
}

fn indent_json(json: &str, spaces: usize) -> String {
    let pad = " ".repeat(spaces);
    json.lines()
        .map(|line| format!("{pad}{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}
