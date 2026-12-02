use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use vitro_check::{CheckReport, Severity, check_files, query_impact, query_module};
use vitro_codegen::{build_native_binary, emit_rust};
use vitro_edit::{apply_add_effect, format_source, replace_fn_body, add_enum_variant};
use vitro_syntax::{Module, parse_module};
use vitro_vm::{TraceDocument, replay_trace, run_main, run_tests};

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
  vitro query [--json] [--impact] <file.vt> [symbol]
  vitro run [--json] <file.vt>
  vitro test [--json] [--trace-dir <dir>] <path...>
  vitro replay [--json] [--source <file.vt>] <trace.json>
  vitro build [--emit-rust] [-o <output>] <file.vt>
  vitro fmt [--check] <path...>
  vitro edit [--json] <add-effect|replace-fn|add-variant> ...
  vitro --help | --version

SUBCOMMANDS:
  check    Type, effect, and exhaustiveness check .vt files or directories
  query    Inspect module symbols, signatures, effects, contracts, and impact
  run      Typecheck and execute `fn main()` inside the deterministic VM
  test     Run unit tests and seeded contract property tests across .vt files
  replay   Deterministically replay a recorded capability trace JSON
  build    Compile a .vt file to a native binary (or emit Rust source)
  fmt      Format .vt files into canonical syntax (or check formatting)
  edit     Perform AST-backed semantic edits (`add-effect`, `replace-fn`, `add-variant`)"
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

    let loaded = match load_vt_files(&inputs) {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("error: {msg}");
            return ExitCode::from(2);
        }
    };

    let refs: Vec<(&str, &str)> = loaded
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    let report = check_files(refs);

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
                println!("USAGE: vitro query [--json] [--impact] <file.vt> [symbol]");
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
        eprintln!("error: `vitro query` expects `<file.vt> [symbol]`");
        return ExitCode::from(2);
    }

    let file_path = positional[0];
    let symbol_filter = positional.get(1).copied();

    if impact && symbol_filter.is_none() {
        eprintln!("error: `vitro query --impact` requires `<symbol>`");
        return ExitCode::from(2);
    }

    let (source, module) = match read_and_parse_single(file_path, json) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let _ = source;

    if impact {
        let sym = symbol_filter.expect("checked above");
        let report = query_impact(file_path, &module, sym);
        if json {
            println!("{}", report.to_json());
        } else {
            println!("{}", report.to_human());
        }
        return ExitCode::SUCCESS;
    }

    let report = query_module(file_path, &module, symbol_filter);
    if json {
        println!("{}", report.to_json());
    } else {
        println!("{}", report.to_human());
    }

    if symbol_filter.is_some() && report.symbols.is_empty() {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn run_cmd_run(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut positional = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => {
                println!("USAGE: vitro run [--json] <file.vt>");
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
        eprintln!("error: `vitro run` expects `<file.vt>`");
        return ExitCode::from(2);
    }

    let file_path = positional[0];
    let (source, module) = match read_and_parse_single(file_path, json) {
        Ok(v) => v,
        Err(code) => return code,
    };

    if let Err(code) = static_check_single(file_path, &source, json) {
        return code;
    }

    match run_main(file_path, &module) {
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
                    vitro_check::diagnostic::json_escape(file_path),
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

    let loaded = match load_vt_files(&inputs) {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("error: {msg}");
            return ExitCode::from(2);
        }
    };

    let refs: Vec<(&str, &str)> = loaded
        .iter()
        .map(|(p, c)| (p.as_str(), c.as_str()))
        .collect();
    let check_report = check_files(refs);
    if !check_report.is_ok() {
        if json {
            println!("{}", check_report.to_json());
        } else {
            eprintln!("{}", check_report.to_human());
        }
        return ExitCode::from(1);
    }

    let mut reports = Vec::with_capacity(loaded.len());
    for (file_path, source) in &loaded {
        let module = match parse_module(source) {
            Ok(m) => m,
            Err(errs) => {
                eprintln!("error: failed to parse `{file_path}`: {:?}", errs);
                return ExitCode::from(1);
            }
        };
        let report = run_tests(file_path, source, &module, trace_dir.as_deref());
        reports.push(report);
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
                "\nTotal: {} file(s), {} passed, {} failed, {} total",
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
                    eprintln!("error: `--source` requires a `.vt` file path");
                    return ExitCode::from(2);
                }
                source_override = Some(args[i].clone());
            }
            "-h" | "--help" => {
                println!("USAGE: vitro replay [--json] [--source <file.vt>] <trace.json>");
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
    let source = match fs::read_to_string(&source_path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: failed to read source `{source_path}`: {err}");
            return ExitCode::from(2);
        }
    };

    match replay_trace(&trace_json, &source) {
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
                println!("USAGE: vitro build [--emit-rust] [-o <output>] <file.vt>");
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
        eprintln!("error: `vitro build` expects `<file.vt>`");
        return ExitCode::from(2);
    }

    let file_path = &positional[0];
    let (source, module) = match read_and_parse_single(file_path, false) {
        Ok(v) => v,
        Err(code) => return code,
    };

    if let Err(code) = static_check_single(file_path, &source, false) {
        return code;
    }

    if emit_rust_only {
        match emit_rust(&module) {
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

    let out_path = output_path.unwrap_or_else(|| {
        let stem = Path::new(file_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("vitro_out");
        PathBuf::from(format!("./{stem}"))
    });

    match build_native_binary(&module, &out_path) {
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
        eprintln!("error: `vitro edit` requires an operation (`add-effect`, `replace-fn`, or `add-variant`)");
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

fn read_and_parse_single(file_path: &str, json: bool) -> Result<(String, Module), ExitCode> {
    let source = match fs::read_to_string(file_path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: failed to read `{file_path}`: {err}");
            return Err(ExitCode::from(2));
        }
    };

    match parse_module(&source) {
        Ok(m) => Ok((source, m)),
        Err(errs) => {
            if json {
                let report = check_files([(file_path, source.as_str())]);
                println!("{}", report.to_json());
            } else {
                for e in errs {
                    eprintln!(
                        "error[E0001]: {} ({file_path}:{}:{})",
                        e.message, e.span.line, e.span.col
                    );
                }
            }
            Err(ExitCode::from(1))
        }
    }
}

fn static_check_single(file_path: &str, source: &str, json: bool) -> Result<(), ExitCode> {
    let report: CheckReport = check_files([(file_path, source)]);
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
