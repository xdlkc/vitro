use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use vitro_check::{check_files, query_module};
use vitro_syntax::parse_module;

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
vitro {VERSION} — Vitro compiler frontend & agent diagnostics CLI

USAGE:
  vitro check [--json] <path...>
  vitro query [--json] <file.vt> [symbol]
  vitro --help | --version

SUBCOMMANDS:
  check    Type, effect, and exhaustiveness check .vt files or directories
  query    Inspect module symbols, signatures, effects, and contracts"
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

    let mut files = Vec::new();
    for path in &inputs {
        if let Err(err) = collect_vt_files(path, &mut files) {
            eprintln!("error: {err}");
            return ExitCode::from(2);
        }
    }
    files.sort();
    files.dedup();

    if files.is_empty() {
        eprintln!("error: no `.vt` files found in specified path(s)");
        return ExitCode::from(2);
    }

    let mut loaded: Vec<(String, String)> = Vec::with_capacity(files.len());
    for file in files {
        match fs::read_to_string(&file) {
            Ok(content) => loaded.push((file.to_string_lossy().into_owned(), content)),
            Err(err) => {
                eprintln!("error: failed to read `{}`: {err}", file.display());
                return ExitCode::from(2);
            }
        }
    }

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
    let mut positional = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => {
                println!("USAGE: vitro query [--json] <file.vt> [symbol]");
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

    let source = match fs::read_to_string(file_path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: failed to read `{file_path}`: {err}");
            return ExitCode::from(2);
        }
    };

    let module = match parse_module(&source) {
        Ok(m) => m,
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
            return ExitCode::from(1);
        }
    };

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
