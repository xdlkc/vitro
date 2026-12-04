mod dap;
mod doc;
mod lsp;
mod pkg;

use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use vitro_check::{
    CheckReport, Diagnostic, LoadedProgram, Severity, audit_program_effects, check_program,
    check_program_cached, query_impact, query_module,
};
use vitro_codegen::{build_native_binary, build_program_binary, emit_program_rust, emit_rust};
use vitro_edit::{
    EditResult, add_enum_variant, apply_add_effect, apply_batch_edits, format_source,
    parse_batch_ops_json, replace_fn_body,
};
use vitro_syntax::{Item, parse_module};
use vitro_vm::{
    TraceDocument, Value, build_bundle_executable, exec_bundle_file, replay_program_trace,
    run_program_main_with_args, run_program_profiled, run_program_profiled_with_args,
    run_program_tests,
};

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BuildBackend {
    Bundle,
    Native,
}

impl BuildBackend {
    fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "bundle" => Ok(BuildBackend::Bundle),
            "native" => Ok(BuildBackend::Native),
            other => Err(format!(
                "invalid `--backend` value `{other}` (expected `bundle` or `native`)"
            )),
        }
    }
}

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
        "new" => pkg::run_cmd_new(&args[1..]),
        "init" => pkg::run_cmd_init(&args[1..]),
        "add" => pkg::run_cmd_add(&args[1..]),
        "remove" => pkg::run_cmd_remove(&args[1..]),
        "check" => run_check(&args[1..]),
        "audit" => run_cmd_audit(&args[1..]),
        "profile" => run_cmd_profile(&args[1..]),
        "build" => run_cmd_build(&args[1..]),
        "run" => run_cmd_run(&args[1..]),
        "test" => run_cmd_test(&args[1..]),
        "replay" => run_cmd_replay(&args[1..]),
        "fmt" => run_cmd_fmt(&args[1..]),
        "query" => run_query(&args[1..]),
        "edit" => run_cmd_edit(&args[1..]),
        "doc" => doc::run_cmd_doc(&args[1..]),
        "tree" => pkg::run_cmd_tree(&args[1..]),
        "metadata" => pkg::run_cmd_metadata(&args[1..]),
        "clean" => run_cmd_clean(&args[1..]),
        "install" => run_cmd_install(&args[1..]),
        "uninstall" => run_cmd_uninstall(&args[1..]),
        "lsp" => lsp::run_cmd_lsp(&args[1..]),
        "debug" => dap::run_cmd_debug(&args[1..]),
        "__exec" => run_cmd_exec_bundle(&args[1..]),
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
vitro {VERSION} — Vitro compiler, sandbox VM, bundle & AOT builder, and agent toolchain

USAGE:
  vitro new <dir>
  vitro init [dir]
  vitro add <name> (--path <dir> | --url <url> | --registry <url> [--version <ver>]) [--sha256 <hash>]
  vitro remove <name>
  vitro check [--json] [--cache] [path...]
  vitro audit [--json] [path]
  vitro profile [--json] [--flamegraph] [path] [-- <args...>]
  vitro build [--release] [--backend bundle|native] [--emit-rust] [-o <output>] [path]
  vitro run [--release] [--json] [path] [-- <args...>]
  vitro test [--json] [--trace-dir <dir>] [path...]
  vitro replay [--json] [--source <path>] <trace.json>
  vitro fmt [--check] [path...]
  vitro query [--json] [--impact] [path] [symbol]
  vitro edit [--json] [--include-source] [--dry-run] [--strict-exit] <add-effect|replace-fn|add-variant|batch> ...
  vitro doc [-o <dir>] [path]
  vitro tree [--json] [path]
  vitro metadata [--json] [path]
  vitro clean [path]
  vitro install [--backend bundle|native] [--root <dir>] [path]
  vitro uninstall [--root <dir>] <name>
  vitro lsp [--stdio]
  vitro debug --dap [path]
  vitro --help | --version

SUBCOMMANDS:
  new        Scaffold a runnable multi-file Vitro project (`vitro.toml` + `src/`)
  init       Initialize a Vitro project in an existing directory
  add        Add a path, URL, or registry dependency to `vitro.toml` and update `vitro.lock`
  remove     Remove a dependency from `vitro.toml` and update `vitro.lock`
  check      Type, effect, and exhaustiveness check .vt files, projects, or directories
  audit      Audit functions directly or transitively touching privileged effects
  profile    Execute `fn main()` under the VM profiler (table, JSON, or flamegraph)
  build      Build a Vitro project or .vt file to a bundle or native AOT executable
  run        Typecheck and execute `fn main()` inside the deterministic VM
  test       Run unit tests and seeded contract property tests across .vt files or projects
  replay     Deterministically replay a recorded capability trace JSON
  fmt        Format .vt files into canonical syntax (or check formatting)
  query      Inspect module symbols, signatures, effects, contracts, and impact
  edit       Perform AST-backed semantic edits (`add-effect`, `replace-fn`, `add-variant`, `batch`)
  doc        Generate Markdown API reference docs for public items
  tree       Display dependency and module import tree
  metadata   Print package, dependency, resolved module, and entry metadata
  clean      Remove the `target/` build directory
  install    Build and install executable into `<root>/bin/<name>` (default `$HOME/.vitro`)
  uninstall  Remove an installed binary from `<root>/bin/<name>`
  lsp        Start a Language Server Protocol (LSP) server over stdio
  debug      Start a Debug Adapter Protocol (DAP) server over stdio"
    );
}

fn run_check(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut use_cache = false;
    let mut cache_dir_override: Option<PathBuf> = None;
    let mut inputs = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--cache-dir=") {
            use_cache = true;
            cache_dir_override = Some(PathBuf::from(val));
        } else {
            match arg {
                "--json" => json = true,
                "--cache" => use_cache = true,
                "--cache-dir" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `--cache-dir` requires a directory path");
                        return ExitCode::from(2);
                    }
                    use_cache = true;
                    cache_dir_override = Some(PathBuf::from(&args[i]));
                }
                "-h" | "--help" => {
                    println!("USAGE: vitro check [--json] [--cache] [--cache-dir <dir>] [path...]");
                    return ExitCode::SUCCESS;
                }
                flag if flag.starts_with('-') => {
                    eprintln!("error: unknown flag `{flag}` for `vitro check`");
                    return ExitCode::from(2);
                }
                path => inputs.push(PathBuf::from(path)),
            }
        }
        i += 1;
    }

    if inputs.is_empty() {
        inputs.push(PathBuf::from("."));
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
    let mut cache_hits = 0usize;
    let mut cache_misses = 0usize;

    for target in targets {
        let target_path = target.path().to_path_buf();
        if let TargetKind::StandaloneFile = target.kind()
            && covered_files.contains(&canonical_or_raw(&target_path))
        {
            continue;
        }

        match pkg::load_program_resolved(&target_path) {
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
                let report = if use_cache {
                    let cdir = cache_dir_override
                        .clone()
                        .unwrap_or_else(|| program.root_dir.join(".vitro-cache"));
                    let cached = check_program_cached(&program, &cdir);
                    if cached.cache_hit {
                        cache_hits += 1;
                    } else {
                        cache_misses += 1;
                    }
                    cached.report
                } else {
                    check_program(&program)
                };
                total_files += report.files_checked;
                all_diagnostics.extend(report.diagnostics);
            }
            Err(diags) => {
                covered_files.insert(canonical_or_raw(&target_path));
                total_files += 1;
                if use_cache {
                    cache_misses += 1;
                }
                all_diagnostics.extend(diags);
            }
        }
    }

    let report = CheckReport {
        files_checked: total_files,
        diagnostics: all_diagnostics,
    };

    if use_cache {
        let all_cached = cache_hits > 0 && cache_misses == 0;
        if json {
            let base = report.to_json();
            let injected = base.replacen(
                "\n  \"diagnostics\": [",
                &format!(
                    "\n  \"cached\": {all_cached},\n  \"cache_hits\": {cache_hits},\n  \"cache_misses\": {cache_misses},\n  \"diagnostics\": ["
                ),
                1,
            );
            println!("{injected}");
        } else {
            let status = if all_cached {
                "cache: hit".to_string()
            } else if cache_hits == 0 {
                "cache: miss".to_string()
            } else {
                format!("cache: {cache_hits} hit, {cache_misses} miss")
            };
            if report.diagnostics.is_empty() {
                println!("{} ({status})", report.to_human());
            } else {
                println!("{}\nCache: {status}", report.to_human());
            }
        }
    } else if json {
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

fn run_cmd_audit(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut positional = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => {
                println!("USAGE: vitro audit [--json] [path]");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro audit`");
                return ExitCode::from(2);
            }
            val => positional.push(val),
        }
    }

    if positional.len() > 1 {
        eprintln!("error: `vitro audit` expects at most one `<path>`");
        return ExitCode::from(2);
    }

    let target_path = positional.first().copied().unwrap_or(".");
    let program = match load_program_for_cmd(target_path, json) {
        Ok(p) => p,
        Err(code) => return code,
    };

    let report = audit_program_effects(&program);
    if json {
        println!("{}", report.to_json());
    } else {
        println!("{}", report.to_human());
    }
    ExitCode::SUCCESS
}

fn run_cmd_profile(args: &[String]) -> ExitCode {
    let (cli_args, prog_args) = match args.iter().position(|a| a == "--") {
        Some(idx) => (&args[..idx], Some(args[idx + 1..].to_vec())),
        None => (args, None),
    };

    let mut json = false;
    let mut flamegraph = false;
    let mut positional = Vec::new();

    for arg in cli_args {
        match arg.as_str() {
            "--json" => json = true,
            "--flamegraph" => flamegraph = true,
            "-h" | "--help" => {
                println!("USAGE: vitro profile [--json] [--flamegraph] [path] [-- <args...>]");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro profile`");
                return ExitCode::from(2);
            }
            val => positional.push(val),
        }
    }

    if json && flamegraph {
        eprintln!("error: `--json` and `--flamegraph` cannot be combined for `vitro profile`");
        return ExitCode::from(2);
    }
    if positional.len() > 1 {
        eprintln!("error: `vitro profile` expects at most one `<path>`");
        return ExitCode::from(2);
    }

    let target_path = positional.first().copied().unwrap_or(".");
    let program = match load_program_for_cmd(target_path, json) {
        Ok(p) => p,
        Err(code) => return code,
    };

    if let Err(code) = static_check_program(&program, json) {
        return code;
    }

    let res = match prog_args {
        Some(a) => run_program_profiled_with_args(&program, Some(a)),
        None => run_program_profiled(&program),
    };

    match res {
        Ok(report) => {
            if json {
                println!("{}", report.to_json());
            } else if flamegraph {
                print!("{}", report.to_flamegraph());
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

fn run_query(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut impact = false;
    let mut positional = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "--impact" => impact = true,
            "-h" | "--help" => {
                println!("USAGE: vitro query [--json] [--impact] [path] [symbol]");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro query`");
                return ExitCode::from(2);
            }
            val => positional.push(val),
        }
    }

    if positional.len() > 2 {
        eprintln!("error: `vitro query` expects `[path] [symbol]`");
        return ExitCode::from(2);
    }

    let (target_path, symbol_filter): (&str, Option<&str>) = match positional.len() {
        0 => (".", None),
        1 => {
            let arg = positional[0];
            if Path::new(arg).exists() {
                (arg, None)
            } else if Path::new("vitro.toml").is_file()
                && !arg.ends_with(".vt")
                && !arg.contains('/')
                && !arg.contains('\\')
            {
                (".", Some(arg))
            } else {
                (arg, None)
            }
        }
        2 => (positional[0], Some(positional[1])),
        _ => unreachable!(),
    };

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
    let (cli_args, prog_args) = match args.iter().position(|a| a == "--") {
        Some(idx) => (&args[..idx], args[idx + 1..].to_vec()),
        None => (args, Vec::new()),
    };

    let mut json = false;
    let mut _release = false;
    let mut positional = Vec::new();

    for arg in cli_args {
        match arg.as_str() {
            "--json" => json = true,
            "--release" => _release = true,
            "-h" | "--help" => {
                println!("USAGE: vitro run [--release] [--json] [path] [-- <args...>]");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro run`");
                return ExitCode::from(2);
            }
            val => positional.push(val),
        }
    }

    if positional.len() > 1 {
        eprintln!("error: `vitro run` expects at most one `<path>`");
        return ExitCode::from(2);
    }

    let target_path = positional.first().copied().unwrap_or(".");
    let program = match load_program_for_cmd(target_path, json) {
        Ok(p) => p,
        Err(code) => return code,
    };

    if let Err(code) = static_check_program(&program, json) {
        return code;
    }

    match run_program_main_with_args(&program, Some(prog_args)) {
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
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--trace-dir=") {
            trace_dir = Some(PathBuf::from(val));
        } else {
            match arg {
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
                    println!("USAGE: vitro test [--json] [--trace-dir <dir>] [path...]");
                    return ExitCode::SUCCESS;
                }
                flag if flag.starts_with('-') => {
                    eprintln!("error: unknown flag `{flag}` for `vitro test`");
                    return ExitCode::from(2);
                }
                path => inputs.push(PathBuf::from(path)),
            }
        }
        i += 1;
    }

    if inputs.is_empty() {
        inputs.push(PathBuf::from("."));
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

        match pkg::load_program_resolved(&target_path) {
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
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--source=") {
            source_override = Some(val.to_string());
        } else {
            match arg {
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

    let program = match pkg::load_program_resolved(Path::new(&source_path)) {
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
    let mut release = false;
    let mut backend = BuildBackend::Bundle;
    let mut emit_rust_only = false;
    let mut output_path: Option<PathBuf> = None;
    let mut positional = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--backend=") {
            match BuildBackend::parse(val) {
                Ok(b) => backend = b,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            }
        } else if let Some(val) = arg.strip_prefix("--output=") {
            output_path = Some(PathBuf::from(val));
        } else {
            match arg {
                "--release" => release = true,
                "--emit-rust" => emit_rust_only = true,
                "--backend" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `--backend` requires `bundle` or `native`");
                        return ExitCode::from(2);
                    }
                    match BuildBackend::parse(&args[i]) {
                        Ok(b) => backend = b,
                        Err(msg) => {
                            eprintln!("error: {msg}");
                            return ExitCode::from(2);
                        }
                    }
                }
                "-o" | "--output" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `-o` requires an output path");
                        return ExitCode::from(2);
                    }
                    output_path = Some(PathBuf::from(&args[i]));
                }
                "-h" | "--help" => {
                    println!(
                        "USAGE: vitro build [--release] [--backend bundle|native] [--emit-rust] [-o <output>] [path]"
                    );
                    return ExitCode::SUCCESS;
                }
                flag if flag.starts_with('-') => {
                    eprintln!("error: unknown flag `{flag}` for `vitro build`");
                    return ExitCode::from(2);
                }
                val => positional.push(val.to_string()),
            }
        }
        i += 1;
    }

    if positional.len() > 1 {
        eprintln!("error: `vitro build` expects at most one `<path>`");
        return ExitCode::from(2);
    }

    let target_path = positional.first().map(String::as_str).unwrap_or(".");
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

    let out_path =
        output_path.unwrap_or_else(|| default_build_output(target_path, &program, release));

    build_artifact(&program, &out_path, backend, release)
}

fn build_artifact(
    program: &LoadedProgram,
    out_path: &Path,
    backend: BuildBackend,
    release: bool,
) -> ExitCode {
    match backend {
        BuildBackend::Bundle => match build_bundle_executable(program, out_path, release) {
            Ok(report) => {
                let profile = if release { "release" } else { "debug" };
                println!(
                    "Built {} ({} bytes, {} module(s), bundle/{profile})",
                    report.output_path.display(),
                    report.bundle_bytes,
                    report.modules_bundled
                );
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("build error: {err}");
                ExitCode::from(1)
            }
        },
        BuildBackend::Native => {
            let is_single_standalone = program.modules.len() == 1 && program.manifest.is_none();
            let res = if is_single_standalone {
                build_native_binary(&program.modules[0].module, out_path)
            } else {
                build_program_binary(program, out_path)
            };
            match res {
                Ok(report) => {
                    let cached_note = if report.cached {
                        ", cached"
                    } else if report.prelude_cached {
                        ", prelude cached"
                    } else {
                        ""
                    };
                    println!(
                        "Built {} ({} bytes Rust, native{cached_note})",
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
    }
}

fn default_build_output(target_path: &str, program: &LoadedProgram, release: bool) -> PathBuf {
    if let Some(manifest) = &program.manifest {
        let profile = if release { "release" } else { "debug" };
        return program
            .root_dir
            .join("target")
            .join(profile)
            .join(&manifest.name);
    }
    let stem = binary_stem(target_path);
    PathBuf::from(format!("./{stem}"))
}

fn binary_stem(target_path: &str) -> String {
    let path = Path::new(target_path);
    let stem = if path.is_dir() {
        if path == Path::new(".") {
            env::current_dir()
                .ok()
                .and_then(|cwd| cwd.file_name().map(|n| n.to_string_lossy().into_owned()))
        } else {
            path.file_name().map(|s| s.to_string_lossy().into_owned())
        }
    } else {
        path.file_stem().map(|s| s.to_string_lossy().into_owned())
    };
    stem.filter(|s| !s.is_empty())
        .unwrap_or_else(|| "vitro_out".to_string())
}

fn run_cmd_fmt(args: &[String]) -> ExitCode {
    let mut check_only = false;
    let mut inputs = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--check" => check_only = true,
            "-h" | "--help" => {
                println!("USAGE: vitro fmt [--check] [path...]");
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
        inputs.push(PathBuf::from("."));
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
    let mut include_source = false;
    let mut strict_exit = false;
    let mut ops_inline: Option<String> = None;
    let mut ops_file: Option<String> = None;
    let mut positional = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--ops=") {
            ops_inline = Some(val.to_string());
        } else if let Some(val) = arg.strip_prefix("--ops-file=") {
            ops_file = Some(val.to_string());
        } else {
            match arg {
                "--json" => json = true,
                "--dry-run" => dry_run = true,
                "--include-source" => include_source = true,
                "--strict-exit" => strict_exit = true,
                "--ops" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `--ops` requires a JSON string argument");
                        return ExitCode::from(2);
                    }
                    ops_inline = Some(args[i].clone());
                }
                "--ops-file" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `--ops-file` requires a file path or `-`");
                        return ExitCode::from(2);
                    }
                    ops_file = Some(args[i].clone());
                }
                "-h" | "--help" => {
                    println!(
                        "\
USAGE:
  vitro edit [--json] [--include-source] [--dry-run] [--strict-exit] add-effect <file.vt> <fn_name> <effect>
  vitro edit [--json] [--include-source] [--dry-run] [--strict-exit] replace-fn <file.vt> <fn_name> <new_body>
  vitro edit [--json] [--include-source] [--dry-run] [--strict-exit] add-variant <file.vt> <enum_name> <variant_decl>
  vitro edit [--json] [--include-source] [--dry-run] [--strict-exit] batch <file.vt> [--ops <json> | --ops-file <path|->]"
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
        i += 1;
    }

    if positional.is_empty() {
        eprintln!(
            "error: `vitro edit` requires an operation (`add-effect`, `replace-fn`, `add-variant`, or `batch`)"
        );
        return ExitCode::from(2);
    }

    if ops_inline.is_some() && ops_file.is_some() {
        eprintln!("error: `--ops` and `--ops-file` cannot be passed together");
        return ExitCode::from(2);
    }

    let op = positional[0];
    let rest = &positional[1..];

    let res = if op == "batch" {
        if rest.len() != 1 {
            eprintln!("error: `vitro edit batch` expects 1 argument: `<file.vt>`");
            return ExitCode::from(2);
        }
        let file_path = rest[0];
        let raw_ops = if let Some(inline) = ops_inline {
            inline
        } else if let Some(path) = ops_file {
            if path == "-" {
                let mut buf = String::new();
                if let Err(err) = std::io::stdin().read_to_string(&mut buf) {
                    eprintln!("error: failed to read batch ops from stdin: {err}");
                    return ExitCode::from(2);
                }
                buf
            } else {
                match fs::read_to_string(&path) {
                    Ok(s) => s,
                    Err(err) => {
                        eprintln!("error: failed to read ops file `{path}`: {err}");
                        return ExitCode::from(2);
                    }
                }
            }
        } else {
            let mut buf = String::new();
            if let Err(err) = std::io::stdin().read_to_string(&mut buf) {
                eprintln!("error: failed to read batch ops from stdin: {err}");
                return ExitCode::from(2);
            }
            buf
        };

        let ops = match parse_batch_ops_json(&raw_ops) {
            Ok(parsed) => parsed,
            Err(msg) => {
                if json {
                    let err_res = EditResult {
                        ok: false,
                        applied: false,
                        file: file_path.to_string(),
                        operation: "batch".to_string(),
                        formatted_source: None,
                        diagnostics: Vec::new(),
                        error: Some(format!("invalid batch JSON: {msg}")),
                    };
                    println!("{}", err_res.to_json_with_options(include_source));
                } else {
                    eprintln!("error: invalid batch JSON: {msg}");
                }
                return ExitCode::from(2);
            }
        };

        let source = match fs::read_to_string(file_path) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("error: failed to read `{file_path}`: {err}");
                return ExitCode::from(2);
            }
        };

        apply_batch_edits(file_path, &source, &ops)
    } else {
        if ops_inline.is_some() || ops_file.is_some() {
            eprintln!("error: `--ops` and `--ops-file` are only supported for `vitro edit batch`");
            return ExitCode::from(2);
        }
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

        match op {
            "add-effect" => apply_add_effect(file_path, &source, target, value),
            "replace-fn" => replace_fn_body(file_path, &source, target, value),
            "add-variant" => add_enum_variant(file_path, &source, target, value),
            other => {
                eprintln!("error: unknown edit operation `{other}`");
                return ExitCode::from(2);
            }
        }
    };

    if res.applied
        && !dry_run
        && let Some(formatted) = &res.formatted_source
        && let Err(err) = fs::write(&res.file, formatted)
    {
        eprintln!("error: failed to write `{}`: {err}", res.file);
        return ExitCode::from(1);
    }

    if json {
        println!("{}", res.to_json_with_options(include_source));
    } else {
        println!("{}", res.to_human());
    }

    if !res.applied || (strict_exit && !res.ok) {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn run_cmd_clean(args: &[String]) -> ExitCode {
    let mut positional = Vec::new();
    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("USAGE: vitro clean [path]");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro clean`");
                return ExitCode::from(2);
            }
            val => positional.push(val),
        }
    }

    if positional.len() > 1 {
        eprintln!("error: `vitro clean` expects at most one `<path>`");
        return ExitCode::from(2);
    }

    let target_path = Path::new(positional.first().copied().unwrap_or("."));
    if !target_path.exists() {
        eprintln!("error: path does not exist: `{}`", target_path.display());
        return ExitCode::from(2);
    }

    let root_dir = resolve_project_root_for_clean(target_path);
    let target_dir = root_dir.join("target");

    if target_dir.exists() {
        if let Err(err) = fs::remove_dir_all(&target_dir) {
            eprintln!("error: failed to remove `{}`: {err}", target_dir.display());
            return ExitCode::from(1);
        }
        println!("Removed `{}`", target_dir.display());
    } else {
        println!(
            "Nothing to clean (`{}` does not exist)",
            target_dir.display()
        );
    }
    ExitCode::SUCCESS
}

fn resolve_project_root_for_clean(path: &Path) -> PathBuf {
    if path.is_dir() {
        return path.to_path_buf();
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if path.file_name().and_then(|n| n.to_str()) == Some("vitro.toml") {
        return parent.to_path_buf();
    }
    if parent.join("vitro.toml").is_file() {
        return parent.to_path_buf();
    }
    if let Some(gp) = parent.parent()
        && gp.join("vitro.toml").is_file()
    {
        return gp.to_path_buf();
    }
    parent.to_path_buf()
}

fn run_cmd_install(args: &[String]) -> ExitCode {
    let mut backend = BuildBackend::Bundle;
    let mut release = true;
    let mut root_override: Option<PathBuf> = None;
    let mut positional = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--backend=") {
            match BuildBackend::parse(val) {
                Ok(b) => backend = b,
                Err(msg) => {
                    eprintln!("error: {msg}");
                    return ExitCode::from(2);
                }
            }
        } else if let Some(val) = arg.strip_prefix("--root=") {
            root_override = Some(PathBuf::from(val));
        } else {
            match arg {
                "--release" => release = true,
                "--backend" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `--backend` requires `bundle` or `native`");
                        return ExitCode::from(2);
                    }
                    match BuildBackend::parse(&args[i]) {
                        Ok(b) => backend = b,
                        Err(msg) => {
                            eprintln!("error: {msg}");
                            return ExitCode::from(2);
                        }
                    }
                }
                "--root" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `--root` requires a directory path");
                        return ExitCode::from(2);
                    }
                    root_override = Some(PathBuf::from(&args[i]));
                }
                "-h" | "--help" => {
                    println!(
                        "USAGE: vitro install [--backend bundle|native] [--root <dir>] [path]"
                    );
                    return ExitCode::SUCCESS;
                }
                flag if flag.starts_with('-') => {
                    eprintln!("error: unknown flag `{flag}` for `vitro install`");
                    return ExitCode::from(2);
                }
                val => positional.push(val.to_string()),
            }
        }
        i += 1;
    }

    if positional.len() > 1 {
        eprintln!("error: `vitro install` expects at most one `<path>`");
        return ExitCode::from(2);
    }

    let install_root = match root_override.or_else(default_vitro_root) {
        Some(r) => r,
        None => {
            eprintln!("error: could not determine install root (pass `--root <dir>`)");
            return ExitCode::from(1);
        }
    };

    let target_path = positional.first().map(String::as_str).unwrap_or(".");
    let program = match load_program_for_cmd(target_path, false) {
        Ok(p) => p,
        Err(code) => return code,
    };

    if let Err(code) = static_check_program(&program, false) {
        return code;
    }

    let bin_name = program
        .manifest
        .as_ref()
        .map(|m| m.name.clone())
        .unwrap_or_else(|| binary_stem(target_path));
    let bin_dir = install_root.join("bin");
    let out_path = bin_dir.join(&bin_name);

    let code = build_artifact(&program, &out_path, backend, release);
    if code == ExitCode::SUCCESS {
        println!("Installed `{bin_name}` to `{}`", out_path.display());
    }
    code
}

fn run_cmd_uninstall(args: &[String]) -> ExitCode {
    let mut root_override: Option<PathBuf> = None;
    let mut positional = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--root=") {
            root_override = Some(PathBuf::from(val));
        } else {
            match arg {
                "--root" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `--root` requires a directory path");
                        return ExitCode::from(2);
                    }
                    root_override = Some(PathBuf::from(&args[i]));
                }
                "-h" | "--help" => {
                    println!("USAGE: vitro uninstall [--root <dir>] <name>");
                    return ExitCode::SUCCESS;
                }
                flag if flag.starts_with('-') => {
                    eprintln!("error: unknown flag `{flag}` for `vitro uninstall`");
                    return ExitCode::from(2);
                }
                val => positional.push(val.to_string()),
            }
        }
        i += 1;
    }

    if positional.len() != 1 {
        eprintln!("error: `vitro uninstall` expects `<name>`");
        return ExitCode::from(2);
    }

    let install_root = match root_override.or_else(default_vitro_root) {
        Some(r) => r,
        None => {
            eprintln!("error: could not determine install root (pass `--root <dir>`)");
            return ExitCode::from(1);
        }
    };

    let name = &positional[0];
    let bin_path = install_root.join("bin").join(name);
    if !bin_path.exists() {
        eprintln!(
            "error: package `{name}` is not installed at `{}`",
            bin_path.display()
        );
        return ExitCode::from(1);
    }

    if let Err(err) = fs::remove_file(&bin_path) {
        eprintln!("error: failed to remove `{}`: {err}", bin_path.display());
        return ExitCode::from(1);
    }

    println!("Removed `{}`", bin_path.display());
    ExitCode::SUCCESS
}

fn default_vitro_root() -> Option<PathBuf> {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .map(|home| home.join(".vitro"))
}

fn run_cmd_exec_bundle(args: &[String]) -> ExitCode {
    if args.is_empty() {
        eprintln!("error: `vitro __exec` expects `<bundle_file> [args...]`");
        return ExitCode::from(2);
    }

    let bundle_path = Path::new(&args[0]);
    let prog_args = &args[1..];

    match exec_bundle_file(bundle_path, prog_args) {
        Ok(report) => {
            for line in &report.stdout {
                println!("{line}");
            }
            for log in &report.logs {
                eprintln!("[{}] {}: {}", log.level, log.event, log.detail);
            }
            if let Value::Result(Err(err_val)) = &report.return_value {
                eprintln!("Error: {err_val}");
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::from(1)
        }
    }
}

pub(crate) fn load_program_for_cmd(
    target_path: &str,
    json: bool,
) -> Result<LoadedProgram, ExitCode> {
    let path = Path::new(target_path);
    if !path.exists() {
        eprintln!("error: path does not exist: `{target_path}`");
        return Err(ExitCode::from(2));
    }
    match pkg::load_program_resolved(path) {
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
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if p.is_dir() {
                if name == ".git" || name == "target" {
                    continue;
                }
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
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if p.is_dir() {
                if name == ".git" || name == "target" {
                    continue;
                }
                collect_vt_files(&p, out)?;
            } else if p.extension().and_then(|s| s.to_str()) == Some("vt") {
                out.push(p);
            }
        }
        return Ok(());
    }
    Err(format!("unsupported path type: `{}`", path.display()))
}

pub(crate) fn indent_json(json: &str, spaces: usize) -> String {
    let pad = " ".repeat(spaces);
    json.lines()
        .map(|line| format!("{pad}{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}
