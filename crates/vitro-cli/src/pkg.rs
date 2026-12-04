use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::{Read as _, Write as _};
use std::net::{TcpStream, ToSocketAddrs as _};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use vitro_check::diagnostic::json_escape;
use vitro_check::{
    CheckReport, Diagnostic, LoadedProgram, Manifest, Severity, compute_package_checksum,
    load_program,
};
use vitro_edit::format_source;
use vitro_syntax::{Item, Span};
use vitro_vm::json::{JsonValue, parse_json};

use crate::{indent_json, load_program_for_cmd};

static STAGE_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
struct DepTreeNode {
    name: String,
    version: String,
    path: String,
    root_dir: PathBuf,
    modules: Vec<String>,
    dependencies: Vec<DepTreeNode>,
    repeated: bool,
}

#[derive(Debug, Clone)]
struct ModuleTreeNode {
    module: String,
    file: String,
    imports: Vec<ModuleTreeNode>,
    repeated: bool,
}

pub fn run_cmd_new(args: &[String]) -> ExitCode {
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
    let gitignore_path = target_dir.join(".gitignore");

    if manifest_path.exists() || main_path.exists() {
        eprintln!(
            "error: target `{}` already contains a Vitro project",
            target_dir.display()
        );
        return ExitCode::from(1);
    }

    let pkg_name = sanitize_package_name(&target_dir);
    let manifest = ExtManifest {
        name: pkg_name.clone(),
        version: "0.0.1".to_string(),
        entry: "src/main.vt".to_string(),
        dependencies: BTreeMap::new(),
    };
    let manifest_src = manifest.to_toml();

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
    if let Err(err) = fs::write(&gitignore_path, "target/\n") {
        eprintln!(
            "error: failed to write `{}`: {err}",
            gitignore_path.display()
        );
        return ExitCode::from(1);
    }

    println!(
        "Created Vitro project `{pkg_name}` in `{}`\n  {}\n  {}\n  {}\n  {}",
        target_dir.display(),
        manifest_path.display(),
        models_path.display(),
        main_path.display(),
        gitignore_path.display()
    );
    ExitCode::SUCCESS
}

pub fn run_cmd_init(args: &[String]) -> ExitCode {
    let mut positional = Vec::new();
    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("USAGE: vitro init [dir]");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro init`");
                return ExitCode::from(2);
            }
            val => positional.push(val),
        }
    }

    if positional.len() > 1 {
        eprintln!("error: `vitro init` accepts at most one `<dir>` argument");
        return ExitCode::from(2);
    }

    let target_dir = PathBuf::from(positional.first().copied().unwrap_or("."));
    if !target_dir.exists() {
        eprintln!(
            "error: directory `{}` does not exist (use `vitro new` to create a new directory)",
            target_dir.display()
        );
        return ExitCode::from(1);
    }
    if !target_dir.is_dir() {
        eprintln!("error: `{}` is not a directory", target_dir.display());
        return ExitCode::from(1);
    }

    let manifest_path = target_dir.join("vitro.toml");
    if manifest_path.exists() {
        eprintln!(
            "error: `{}` already exists in `{}`",
            manifest_path.display(),
            target_dir.display()
        );
        return ExitCode::from(1);
    }

    let src_dir = target_dir.join("src");
    let main_path = src_dir.join("main.vt");
    let gitignore_path = target_dir.join(".gitignore");

    let pkg_name = sanitize_package_name(&target_dir);
    let manifest = ExtManifest {
        name: pkg_name.clone(),
        version: "0.0.1".to_string(),
        entry: "src/main.vt".to_string(),
        dependencies: BTreeMap::new(),
    };
    let manifest_src = manifest.to_toml();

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

    let mut created_main = false;
    if !main_path.exists() {
        let main_raw = r#"module main

fn main() -> Unit effects [io.write] {
  io.println("Hello, world!")
}
"#;
        let main_src = format_source(main_raw).expect("scaffolded init main.vt must parse");
        if let Err(err) = fs::write(&main_path, main_src) {
            eprintln!("error: failed to write `{}`: {err}", main_path.display());
            return ExitCode::from(1);
        }
        created_main = true;
    }

    if !gitignore_path.exists()
        && let Err(err) = fs::write(&gitignore_path, "target/\n")
    {
        eprintln!(
            "error: failed to write `{}`: {err}",
            gitignore_path.display()
        );
        return ExitCode::from(1);
    }

    if created_main {
        println!(
            "Initialized Vitro project `{pkg_name}` in `{}`\n  {}\n  {}",
            target_dir.display(),
            manifest_path.display(),
            main_path.display()
        );
    } else {
        println!(
            "Initialized Vitro project `{pkg_name}` in `{}`\n  {} (preserved existing {})",
            target_dir.display(),
            manifest_path.display(),
            main_path.display()
        );
    }
    ExitCode::SUCCESS
}

pub fn run_cmd_add(args: &[String]) -> ExitCode {
    let mut dep_path: Option<String> = None;
    let mut dep_url: Option<String> = None;
    let mut dep_registry: Option<String> = None;
    let mut dep_version: Option<String> = None;
    let mut dep_sha256: Option<String> = None;
    let mut positional = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--path=") {
            dep_path = Some(val.to_string());
        } else if let Some(val) = arg.strip_prefix("--url=") {
            dep_url = Some(val.to_string());
        } else if let Some(val) = arg.strip_prefix("--registry=") {
            dep_registry = Some(val.to_string());
        } else if let Some(val) = arg.strip_prefix("--version=") {
            dep_version = Some(val.to_string());
        } else if let Some(val) = arg.strip_prefix("--sha256=") {
            dep_sha256 = Some(val.to_string());
        } else {
            match arg {
                "--path" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `--path` requires a directory path");
                        return ExitCode::from(2);
                    }
                    dep_path = Some(args[i].clone());
                }
                "--url" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `--url` requires a package URL");
                        return ExitCode::from(2);
                    }
                    dep_url = Some(args[i].clone());
                }
                "--registry" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `--registry` requires a registry URL");
                        return ExitCode::from(2);
                    }
                    dep_registry = Some(args[i].clone());
                }
                "--version" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `--version` requires a version string");
                        return ExitCode::from(2);
                    }
                    dep_version = Some(args[i].clone());
                }
                "--sha256" => {
                    i += 1;
                    if i >= args.len() {
                        eprintln!("error: `--sha256` requires a SHA-256 digest");
                        return ExitCode::from(2);
                    }
                    dep_sha256 = Some(args[i].clone());
                }
                "-h" | "--help" => {
                    println!(
                        "USAGE:\n  vitro add <name> --path <dir>\n  vitro add <name> --url <url> [--sha256 <hash>]\n  vitro add <name> --registry <url> [--version <ver>] [--sha256 <hash>]"
                    );
                    return ExitCode::SUCCESS;
                }
                flag if flag.starts_with('-') => {
                    eprintln!("error: unknown flag `{flag}` for `vitro add`");
                    return ExitCode::from(2);
                }
                val => positional.push(val.to_string()),
            }
        }
        i += 1;
    }

    if positional.len() != 1 {
        eprintln!(
            "error: `vitro add` expects `<name>` with `--path <dir>`, `--url <url>`, or `--registry <url>`"
        );
        return ExitCode::from(2);
    }

    let dep_name = &positional[0];
    if dep_name.trim().is_empty() {
        eprintln!("error: dependency name cannot be empty");
        return ExitCode::from(2);
    }

    let source_kinds = usize::from(dep_path.is_some())
        + usize::from(dep_url.is_some())
        + usize::from(dep_registry.is_some());
    if source_kinds == 0 {
        eprintln!("error: `vitro add` requires `--path <dir>`, `--url <url>`, or `--registry <url>`");
        return ExitCode::from(2);
    }
    if source_kinds > 1 {
        eprintln!(
            "error: `--path`, `--url`, and `--registry` are mutually exclusive for `vitro add`"
        );
        return ExitCode::from(2);
    }

    let normalized_sha = match dep_sha256 {
        Some(raw) => match normalize_sha256(&raw) {
            Ok(s) => Some(s),
            Err(msg) => {
                eprintln!("error: {msg}");
                return ExitCode::from(2);
            }
        },
        None => None,
    };

    let root_dir = Path::new(".");
    let manifest_path = root_dir.join("vitro.toml");
    let mut manifest = match read_ext_manifest_from(&manifest_path) {
        Ok(m) => m,
        Err(code) => return code,
    };

    if let Some(dep_path_str) = dep_path.filter(|p| !p.trim().is_empty()) {
        if dep_version.is_some() || normalized_sha.is_some() {
            eprintln!("error: `--version` and `--sha256` cannot be combined with `--path`");
            return ExitCode::from(2);
        }
        let dep_dir = root_dir.join(&dep_path_str);
        if !dep_dir.is_dir() {
            eprintln!(
                "error: dependency directory `{}` does not exist",
                dep_dir.display()
            );
            return ExitCode::from(1);
        }
        let dep_manifest_path = dep_dir.join("vitro.toml");
        if !dep_manifest_path.is_file() {
            eprintln!(
                "error: target directory `{}` does not contain `vitro.toml`",
                dep_dir.display()
            );
            return ExitCode::from(1);
        }
        let dep_manifest = match read_ext_manifest_from(&dep_manifest_path) {
            Ok(m) => m,
            Err(code) => return code,
        };

        manifest.dependencies.insert(
            dep_name.clone(),
            ExtDepSpec {
                path: Some(dep_path_str.clone()),
                url: None,
                registry: None,
                version: None,
                sha256: None,
            },
        );

        if let Err(err) = fs::write(&manifest_path, manifest.to_toml()) {
            eprintln!(
                "error: failed to write `{}`: {err}",
                manifest_path.display()
            );
            return ExitCode::from(1);
        }

        let lockfile = match regenerate_lockfile(root_dir, &manifest) {
            Ok(lf) => lf,
            Err(msg) => {
                eprintln!("error: {msg}");
                return ExitCode::from(1);
            }
        };

        println!(
            "Added dependency `{dep_name}` ({} v{}, path = \"{dep_path_str}\") and updated vitro.lock ({} package(s))",
            dep_manifest.name,
            dep_manifest.version,
            lockfile.packages.len()
        );
        return ExitCode::SUCCESS;
    }

    if let Some(url) = dep_url.filter(|u| !u.trim().is_empty()) {
        if dep_version.is_some() {
            eprintln!("error: `--version` is only supported with `--registry`");
            return ExitCode::from(2);
        }
        let resolved = match resolve_url_package(dep_name, &url, normalized_sha.as_deref()) {
            Ok(r) => r,
            Err(msg) => {
                eprintln!("error: {msg}");
                return ExitCode::from(1);
            }
        };
        manifest.dependencies.insert(
            dep_name.clone(),
            ExtDepSpec {
                path: None,
                url: Some(url.clone()),
                registry: None,
                version: None,
                sha256: Some(resolved.source_sha256.clone()),
            },
        );
        if let Err(err) = fs::write(&manifest_path, manifest.to_toml()) {
            eprintln!(
                "error: failed to write `{}`: {err}",
                manifest_path.display()
            );
            return ExitCode::from(1);
        }
        let lockfile = match regenerate_lockfile(root_dir, &manifest) {
            Ok(lf) => lf,
            Err(msg) => {
                eprintln!("error: {msg}");
                return ExitCode::from(1);
            }
        };
        let cache_note = if resolved.cache_hit {
            "cache hit"
        } else {
            "cached"
        };
        println!(
            "Added dependency `{dep_name}` ({} v{}, url = \"{url}\", sha256 = \"{}\", {cache_note}) and updated vitro.lock ({} package(s))",
            resolved.name,
            resolved.version,
            resolved.source_sha256,
            lockfile.packages.len()
        );
        return ExitCode::SUCCESS;
    }

    if let Some(registry) = dep_registry.filter(|r| !r.trim().is_empty()) {
        let resolved = match resolve_registry_package(
            dep_name,
            &registry,
            dep_version.as_deref(),
            normalized_sha.as_deref(),
        ) {
            Ok(r) => r,
            Err(msg) => {
                eprintln!("error: {msg}");
                return ExitCode::from(1);
            }
        };
        manifest.dependencies.insert(
            dep_name.clone(),
            ExtDepSpec {
                path: None,
                url: None,
                registry: Some(registry.clone()),
                version: Some(resolved.version.clone()),
                sha256: Some(resolved.source_sha256.clone()),
            },
        );
        if let Err(err) = fs::write(&manifest_path, manifest.to_toml()) {
            eprintln!(
                "error: failed to write `{}`: {err}",
                manifest_path.display()
            );
            return ExitCode::from(1);
        }
        let lockfile = match regenerate_lockfile(root_dir, &manifest) {
            Ok(lf) => lf,
            Err(msg) => {
                eprintln!("error: {msg}");
                return ExitCode::from(1);
            }
        };
        let cache_note = if resolved.cache_hit {
            "cache hit"
        } else {
            "cached"
        };
        println!(
            "Added dependency `{dep_name}` ({} v{}, registry = \"{registry}\", sha256 = \"{}\", {cache_note}) and updated vitro.lock ({} package(s))",
            resolved.name,
            resolved.version,
            resolved.source_sha256,
            lockfile.packages.len()
        );
        return ExitCode::SUCCESS;
    }

    eprintln!("error: `vitro add` requires a non-empty `--path`, `--url`, or `--registry`");
    ExitCode::from(2)
}

pub fn run_cmd_remove(args: &[String]) -> ExitCode {
    let mut positional = Vec::new();
    for arg in args {
        match arg.as_str() {
            "-h" | "--help" => {
                println!("USAGE: vitro remove <name>");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro remove`");
                return ExitCode::from(2);
            }
            val => positional.push(val.to_string()),
        }
    }

    if positional.len() != 1 {
        eprintln!("error: `vitro remove` expects `<name>`");
        return ExitCode::from(2);
    }

    let dep_name = &positional[0];
    let root_dir = Path::new(".");
    let manifest_path = root_dir.join("vitro.toml");
    let mut manifest = match read_ext_manifest_from(&manifest_path) {
        Ok(m) => m,
        Err(code) => return code,
    };

    if manifest.dependencies.remove(dep_name).is_none() {
        eprintln!(
            "error: dependency `{dep_name}` was not found in `{}`",
            manifest_path.display()
        );
        return ExitCode::from(1);
    }

    if let Err(err) = fs::write(&manifest_path, manifest.to_toml()) {
        eprintln!(
            "error: failed to write `{}`: {err}",
            manifest_path.display()
        );
        return ExitCode::from(1);
    }

    let lockfile = match regenerate_lockfile(root_dir, &manifest) {
        Ok(lf) => lf,
        Err(msg) => {
            eprintln!("error: {msg}");
            return ExitCode::from(1);
        }
    };

    println!(
        "Removed dependency `{dep_name}` and updated vitro.lock ({} package(s))",
        lockfile.packages.len()
    );
    ExitCode::SUCCESS
}

pub fn run_cmd_tree(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut positional = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => {
                println!("USAGE: vitro tree [--json] [path]");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro tree`");
                return ExitCode::from(2);
            }
            val => positional.push(val),
        }
    }

    if positional.len() > 1 {
        eprintln!("error: `vitro tree` expects at most one `<path>`");
        return ExitCode::from(2);
    }

    let target_path = positional.first().copied().unwrap_or(".");
    let program = match load_program_for_cmd(target_path, json) {
        Ok(p) => p,
        Err(code) => return code,
    };

    let dep_nodes = build_dep_tree(&program);
    let module_tree = build_module_tree(&program);

    if json {
        println!("{}", tree_to_json(&program, &dep_nodes, &module_tree));
    } else {
        println!("{}", tree_to_human(&program, &dep_nodes, &module_tree));
    }
    ExitCode::SUCCESS
}

pub fn run_cmd_metadata(args: &[String]) -> ExitCode {
    let mut json = false;
    let mut positional = Vec::new();
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => {
                println!("USAGE: vitro metadata [--json] [path]");
                return ExitCode::SUCCESS;
            }
            flag if flag.starts_with('-') => {
                eprintln!("error: unknown flag `{flag}` for `vitro metadata`");
                return ExitCode::from(2);
            }
            val => positional.push(val),
        }
    }

    if positional.len() > 1 {
        eprintln!("error: `vitro metadata` expects at most one `<path>`");
        return ExitCode::from(2);
    }

    let target_path = positional.first().copied().unwrap_or(".");
    let program = match load_program_for_cmd(target_path, json) {
        Ok(p) => p,
        Err(code) => return code,
    };

    let deps = collect_metadata_deps(&program);
    if json {
        println!("{}", metadata_to_json(&program, &deps));
    } else {
        println!("{}", metadata_to_human(&program, &deps));
    }
    ExitCode::SUCCESS
}

pub fn sanitize_package_name(dir: &Path) -> String {
    let abs = fs::canonicalize(dir).unwrap_or_else(|_| {
        if dir == Path::new(".") {
            env::current_dir().unwrap_or_else(|_| dir.to_path_buf())
        } else if dir.is_relative() {
            env::current_dir()
                .map(|cwd| cwd.join(dir))
                .unwrap_or_else(|_| dir.to_path_buf())
        } else {
            dir.to_path_buf()
        }
    });
    let raw = abs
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

fn read_ext_manifest_from(path: &Path) -> Result<ExtManifest, ExitCode> {
    if !path.is_file() {
        eprintln!("error: could not find `{}`", path.display());
        return Err(ExitCode::from(1));
    }
    let content = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("error: failed to read `{}`: {err}", path.display());
            return Err(ExitCode::from(1));
        }
    };
    let file_str = path.to_string_lossy().into_owned();
    ExtManifest::parse(&content, &file_str).map_err(|diags| {
        let report = CheckReport {
            files_checked: 1,
            diagnostics: diags,
        };
        eprintln!("{}", report.to_human());
        ExitCode::from(1)
    })
}

fn regenerate_lockfile(root_dir: &Path, root_manifest: &ExtManifest) -> Result<ExtLockfile, String> {
    let lock_path = root_dir.join("vitro.lock");
    let abs_root = canonical_or_raw(root_dir);
    let mut by_key: BTreeMap<(String, String), ExtLockedPackage> = BTreeMap::new();
    let mut visited_roots: HashSet<PathBuf> = HashSet::new();
    visited_roots.insert(abs_root.clone());

    collect_locked_packages(
        root_dir,
        &abs_root,
        root_manifest,
        &mut visited_roots,
        &mut by_key,
    )?;

    let lockfile = ExtLockfile {
        packages: by_key.into_values().collect(),
    };
    fs::write(&lock_path, lockfile.to_toml())
        .map_err(|e| format!("failed to write `{}`: {e}", lock_path.display()))?;
    Ok(lockfile)
}

fn collect_locked_packages(
    pkg_dir: &Path,
    workspace_root: &Path,
    manifest: &ExtManifest,
    visited_roots: &mut HashSet<PathBuf>,
    out: &mut BTreeMap<(String, String), ExtLockedPackage>,
) -> Result<(), String> {
    for (dep_key, spec) in &manifest.dependencies {
        let (dep_dir, display_path, source, source_sha256) = if let Some(path_str) = &spec.path
            && spec.url.is_none()
            && spec.registry.is_none()
        {
            let dep_dir = pkg_dir.join(path_str);
            if !dep_dir.is_dir() {
                return Err(format!(
                    "dependency `{dep_key}` directory `{}` does not exist",
                    dep_dir.display()
                ));
            }
            let canon_dep = canonical_or_raw(&dep_dir);
            let display_path = if canonical_or_raw(pkg_dir) == *workspace_root {
                path_str.clone()
            } else {
                relative_path_display(workspace_root, &canon_dep)
            };
            (dep_dir, display_path, None, None)
        } else {
            let resolved = resolve_ext_dep(dep_key, pkg_dir, spec, None)?;
            let source_label = if let Some(u) = &spec.url {
                format!("url:{u}")
            } else if let Some(r) = &spec.registry {
                format!("registry:{r}")
            } else {
                String::new()
            };
            let display_path = resolved.pkg_dir.to_string_lossy().into_owned();
            (
                resolved.pkg_dir,
                display_path,
                Some(source_label),
                Some(resolved.source_sha256),
            )
        };

        let dep_toml = dep_dir.join("vitro.toml");
        if !dep_toml.is_file() {
            return Err(format!(
                "dependency `{dep_key}` missing `{}`",
                dep_toml.display()
            ));
        }
        let dep_src = fs::read_to_string(&dep_toml)
            .map_err(|e| format!("failed to read `{}`: {e}", dep_toml.display()))?;
        let dep_manifest =
            ExtManifest::parse(&dep_src, &dep_toml.to_string_lossy()).map_err(|diags| {
                diags
                    .into_iter()
                    .map(|d| d.message)
                    .collect::<Vec<_>>()
                    .join("; ")
            })?;
        let checksum = compute_package_checksum(&dep_dir).map_err(|e| {
            format!(
                "failed to compute checksum for `{}`: {e}",
                dep_dir.display()
            )
        })?;
        let canon_dep = canonical_or_raw(&dep_dir);

        out.insert(
            (dep_manifest.name.clone(), display_path.clone()),
            ExtLockedPackage {
                name: dep_manifest.name.clone(),
                version: dep_manifest.version.clone(),
                path: display_path,
                checksum,
                source,
                sha256: source_sha256,
            },
        );

        if visited_roots.insert(canon_dep.clone()) {
            collect_locked_packages(&dep_dir, workspace_root, &dep_manifest, visited_roots, out)?;
        }
    }
    Ok(())
}

fn relative_path_display(from_dir: &Path, to_dir: &Path) -> String {
    let from_comps: Vec<Component<'_>> = from_dir.components().collect();
    let to_comps: Vec<Component<'_>> = to_dir.components().collect();
    let mut common = 0usize;
    while common < from_comps.len()
        && common < to_comps.len()
        && from_comps[common] == to_comps[common]
    {
        common += 1;
    }
    let mut rel = PathBuf::new();
    for _ in common..from_comps.len() {
        rel.push("..");
    }
    for comp in &to_comps[common..] {
        rel.push(comp.as_os_str());
    }
    if rel.as_os_str().is_empty() {
        ".".to_string()
    } else {
        rel.to_string_lossy().into_owned()
    }
}

fn canonical_or_raw(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn program_pkg_name_version(program: &LoadedProgram) -> (String, String) {
    if let Some(m) = &program.manifest {
        (m.name.clone(), m.version.clone())
    } else {
        let name = if program.entry_module.is_empty() {
            sanitize_package_name(&program.root_dir)
        } else {
            program.entry_module.join("::")
        };
        (name, "0.0.1".to_string())
    }
}

fn build_dep_tree(program: &LoadedProgram) -> Vec<DepTreeNode> {
    let mut visited = HashSet::new();
    visited.insert(canonical_or_raw(&program.root_dir));

    if let Some(manifest) = &program.manifest {
        return build_dep_children(&program.root_dir, manifest, program, &mut visited);
    }

    program
        .dependencies
        .iter()
        .map(|dep| DepTreeNode {
            name: dep.name.clone(),
            version: dep.version.clone(),
            path: dep.root_dir.to_string_lossy().into_owned(),
            root_dir: dep.root_dir.clone(),
            modules: dep.modules.iter().map(|m| m.join("::")).collect(),
            dependencies: Vec::new(),
            repeated: false,
        })
        .collect()
}

fn build_dep_children(
    pkg_dir: &Path,
    manifest: &Manifest,
    program: &LoadedProgram,
    visited: &mut HashSet<PathBuf>,
) -> Vec<DepTreeNode> {
    let mut nodes = Vec::new();
    for (dep_key, spec) in &manifest.dependencies {
        let dep_dir = pkg_dir.join(&spec.path);
        let canon = canonical_or_raw(&dep_dir);
        let resolved = program
            .dependencies
            .iter()
            .find(|d| canonical_or_raw(&d.root_dir) == canon);

        let dep_manifest = fs::read_to_string(dep_dir.join("vitro.toml"))
            .ok()
            .and_then(|s| Manifest::parse(&s, "vitro.toml").ok());

        let name = dep_manifest
            .as_ref()
            .map(|m| m.name.clone())
            .or_else(|| resolved.map(|r| r.name.clone()))
            .unwrap_or_else(|| dep_key.clone());
        let version = dep_manifest
            .as_ref()
            .map(|m| m.version.clone())
            .or_else(|| resolved.map(|r| r.version.clone()))
            .unwrap_or_else(|| "0.0.1".to_string());
        let modules = resolved
            .map(|r| r.modules.iter().map(|m| m.join("::")).collect())
            .unwrap_or_default();

        let repeated = !visited.insert(canon.clone());
        let children = if !repeated {
            if let Some(dm) = &dep_manifest {
                build_dep_children(&dep_dir, dm, program, visited)
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        nodes.push(DepTreeNode {
            name,
            version,
            path: spec.path.clone(),
            root_dir: canon,
            modules,
            dependencies: children,
            repeated,
        });
    }
    nodes
}

fn build_module_tree(program: &LoadedProgram) -> Option<ModuleTreeNode> {
    if program.modules.is_empty() {
        return None;
    }
    let mut visited = HashSet::new();
    Some(build_module_tree_node(program, 0, &mut visited))
}

fn build_module_tree_node(
    program: &LoadedProgram,
    mod_idx: usize,
    visited: &mut HashSet<usize>,
) -> ModuleTreeNode {
    let lm = &program.modules[mod_idx];
    let module_name = if lm.path.is_empty() {
        "<root>".to_string()
    } else {
        lm.path.join("::")
    };

    if !visited.insert(mod_idx) {
        return ModuleTreeNode {
            module: module_name,
            file: lm.file.clone(),
            imports: Vec::new(),
            repeated: true,
        };
    }

    let mut import_indices = Vec::new();
    let mut seen_edges = HashSet::new();
    for item in &lm.module.items {
        if let Item::Import(imp) = item
            && let Some(target_idx) = program.resolve_import_index(mod_idx, &imp.path)
            && seen_edges.insert(target_idx)
        {
            import_indices.push(target_idx);
        }
    }

    let imports = import_indices
        .into_iter()
        .map(|idx| build_module_tree_node(program, idx, visited))
        .collect();

    ModuleTreeNode {
        module: module_name,
        file: lm.file.clone(),
        imports,
        repeated: false,
    }
}

fn tree_to_human(
    program: &LoadedProgram,
    deps: &[DepTreeNode],
    module_tree: &Option<ModuleTreeNode>,
) -> String {
    let (pkg_name, pkg_ver) = program_pkg_name_version(program);
    let mut out = String::new();
    let _ = writeln!(out, "{pkg_name} v{pkg_ver} ({})", program.root_dir.display());

    let total_top = deps.len() + usize::from(module_tree.is_some());
    for (idx, dep) in deps.iter().enumerate() {
        let is_last = idx + 1 == total_top;
        render_dep_node(dep, "", is_last, &mut out);
    }

    if let Some(mt) = module_tree {
        let label = format!("module {} ({})", mt.module, mt.file);
        if mt.imports.is_empty() {
            let _ = writeln!(out, "└── {label}");
        } else {
            let _ = writeln!(out, "└── {label}");
            for (idx, child) in mt.imports.iter().enumerate() {
                let is_last = idx + 1 == mt.imports.len();
                render_module_node(child, "    ", is_last, &mut out);
            }
        }
    }

    out.trim_end().to_string()
}

fn render_dep_node(node: &DepTreeNode, prefix: &str, is_last: bool, out: &mut String) {
    let branch = if is_last { "└── " } else { "├── " };
    let star = if node.repeated { " (*)" } else { "" };
    let _ = writeln!(
        out,
        "{prefix}{branch}{} v{} ({}){star}",
        node.name, node.version, node.path
    );
    let child_prefix = if is_last {
        format!("{prefix}    ")
    } else {
        format!("{prefix}│   ")
    };
    for (idx, child) in node.dependencies.iter().enumerate() {
        let child_last = idx + 1 == node.dependencies.len();
        render_dep_node(child, &child_prefix, child_last, out);
    }
}

fn render_module_node(node: &ModuleTreeNode, prefix: &str, is_last: bool, out: &mut String) {
    let branch = if is_last { "└── " } else { "├── " };
    let star = if node.repeated { " (*)" } else { "" };
    let _ = writeln!(out, "{prefix}{branch}{} ({}){star}", node.module, node.file);
    let child_prefix = if is_last {
        format!("{prefix}    ")
    } else {
        format!("{prefix}│   ")
    };
    for (idx, child) in node.imports.iter().enumerate() {
        let child_last = idx + 1 == node.imports.len();
        render_module_node(child, &child_prefix, child_last, out);
    }
}

fn tree_to_json(
    program: &LoadedProgram,
    deps: &[DepTreeNode],
    module_tree: &Option<ModuleTreeNode>,
) -> String {
    let (pkg_name, pkg_ver) = program_pkg_name_version(program);
    let mut out = String::from("{\n");
    out.push_str("  \"schema_version\": \"0.1\",\n");
    out.push_str("  \"package\": {\n");
    let _ = writeln!(out, "    \"name\": \"{}\",", json_escape(&pkg_name));
    let _ = writeln!(out, "    \"version\": \"{}\",", json_escape(&pkg_ver));
    let _ = writeln!(
        out,
        "    \"root_dir\": \"{}\"",
        json_escape(&program.root_dir.to_string_lossy())
    );
    out.push_str("  },\n");

    out.push_str("  \"dependencies\": [");
    if !deps.is_empty() {
        out.push('\n');
        for (idx, dep) in deps.iter().enumerate() {
            out.push_str(&indent_json(&dep_node_to_json(dep), 4));
            if idx + 1 < deps.len() {
                out.push_str(",\n");
            } else {
                out.push('\n');
            }
        }
        out.push_str("  ],\n");
    } else {
        out.push_str("],\n");
    }

    match module_tree {
        Some(mt) => {
            out.push_str("  \"module_tree\": ");
            let rendered = module_node_to_json(mt);
            let mut lines = rendered.lines();
            if let Some(first) = lines.next() {
                out.push_str(first);
                for line in lines {
                    out.push('\n');
                    out.push_str("  ");
                    out.push_str(line);
                }
            }
            out.push('\n');
        }
        None => out.push_str("  \"module_tree\": null\n"),
    }
    out.push('}');
    out
}

fn dep_node_to_json(node: &DepTreeNode) -> String {
    let mut out = String::from("{\n");
    let _ = writeln!(out, "  \"name\": \"{}\",", json_escape(&node.name));
    let _ = writeln!(out, "  \"version\": \"{}\",", json_escape(&node.version));
    let _ = writeln!(out, "  \"path\": \"{}\",", json_escape(&node.path));
    let _ = writeln!(
        out,
        "  \"root_dir\": \"{}\",",
        json_escape(&node.root_dir.to_string_lossy())
    );
    let mods: Vec<String> = node
        .modules
        .iter()
        .map(|m| format!("\"{}\"", json_escape(m)))
        .collect();
    let _ = writeln!(out, "  \"modules\": [{}],", mods.join(", "));
    let _ = writeln!(out, "  \"repeated\": {},", node.repeated);
    out.push_str("  \"dependencies\": [");
    if !node.dependencies.is_empty() {
        out.push('\n');
        for (idx, child) in node.dependencies.iter().enumerate() {
            out.push_str(&indent_json(&dep_node_to_json(child), 4));
            if idx + 1 < node.dependencies.len() {
                out.push_str(",\n");
            } else {
                out.push('\n');
            }
        }
        out.push_str("  ]\n");
    } else {
        out.push_str("]\n");
    }
    out.push('}');
    out
}

fn module_node_to_json(node: &ModuleTreeNode) -> String {
    let mut out = String::from("{\n");
    let _ = writeln!(out, "  \"module\": \"{}\",", json_escape(&node.module));
    let _ = writeln!(out, "  \"file\": \"{}\",", json_escape(&node.file));
    let _ = writeln!(out, "  \"repeated\": {},", node.repeated);
    out.push_str("  \"imports\": [");
    if !node.imports.is_empty() {
        out.push('\n');
        for (idx, child) in node.imports.iter().enumerate() {
            out.push_str(&indent_json(&module_node_to_json(child), 4));
            if idx + 1 < node.imports.len() {
                out.push_str(",\n");
            } else {
                out.push('\n');
            }
        }
        out.push_str("  ]\n");
    } else {
        out.push_str("]\n");
    }
    out.push('}');
    out
}

struct MetadataDep {
    name: String,
    version: String,
    path: Option<String>,
    root_dir: String,
    modules: Vec<String>,
}

fn collect_metadata_deps(program: &LoadedProgram) -> Vec<MetadataDep> {
    let mut deps = Vec::new();
    let mut seen_roots = HashSet::new();

    for dep in &program.dependencies {
        let canon = canonical_or_raw(&dep.root_dir);
        seen_roots.insert(canon.clone());
        let declared_path = program.manifest.as_ref().and_then(|m| {
            m.dependencies.iter().find_map(|(_, spec)| {
                if canonical_or_raw(&program.root_dir.join(&spec.path)) == canon {
                    Some(spec.path.clone())
                } else {
                    None
                }
            })
        });
        deps.push(MetadataDep {
            name: dep.name.clone(),
            version: dep.version.clone(),
            path: declared_path,
            root_dir: dep.root_dir.to_string_lossy().into_owned(),
            modules: dep.modules.iter().map(|m| m.join("::")).collect(),
        });
    }

    if let Some(manifest) = &program.manifest {
        for (dep_key, spec) in &manifest.dependencies {
            let dep_dir = program.root_dir.join(&spec.path);
            let canon = canonical_or_raw(&dep_dir);
            if !seen_roots.insert(canon.clone()) {
                continue;
            }
            let dep_manifest = fs::read_to_string(dep_dir.join("vitro.toml"))
                .ok()
                .and_then(|s| Manifest::parse(&s, "vitro.toml").ok());
            deps.push(MetadataDep {
                name: dep_manifest
                    .as_ref()
                    .map(|m| m.name.clone())
                    .unwrap_or_else(|| dep_key.clone()),
                version: dep_manifest
                    .as_ref()
                    .map(|m| m.version.clone())
                    .unwrap_or_else(|| "0.0.1".to_string()),
                path: Some(spec.path.clone()),
                root_dir: canon.to_string_lossy().into_owned(),
                modules: Vec::new(),
            });
        }
    }

    deps
}

fn metadata_to_human(program: &LoadedProgram, deps: &[MetadataDep]) -> String {
    let (pkg_name, pkg_ver) = program_pkg_name_version(program);
    let entry_file = program
        .manifest
        .as_ref()
        .map(|m| m.entry.as_str())
        .or_else(|| program.modules.first().map(|m| m.file.as_str()))
        .unwrap_or("src/main.vt");
    let entry_mod = if program.entry_module.is_empty() {
        "<none>".to_string()
    } else {
        program.entry_module.join("::")
    };

    let mut out = String::new();
    let _ = writeln!(out, "Package: {pkg_name} v{pkg_ver}");
    let _ = writeln!(out, "Root: {}", program.root_dir.display());
    let _ = writeln!(out, "Entry: {entry_file} (module {entry_mod})");
    if let Some(m) = &program.manifest {
        let _ = writeln!(
            out,
            "Manifest: {}",
            program.root_dir.join("vitro.toml").display()
        );
        let _ = writeln!(out, "Declared dependencies: {}", m.dependencies.len());
    }
    if !deps.is_empty() {
        out.push_str("Dependencies:\n");
        for d in deps {
            let path_info = d.path.as_deref().unwrap_or(d.root_dir.as_str());
            let _ = writeln!(out, "  - {} v{} ({path_info})", d.name, d.version);
        }
    }
    out.push_str("Modules:\n");
    for (idx, lm) in program.modules.iter().enumerate() {
        let mod_name = if lm.path.is_empty() {
            "<root>".to_string()
        } else {
            lm.path.join("::")
        };
        let _ = writeln!(out, "  [{idx}] {mod_name} ({})", lm.file);
    }
    out.trim_end().to_string()
}

fn metadata_to_json(program: &LoadedProgram, deps: &[MetadataDep]) -> String {
    let (pkg_name, pkg_ver) = program_pkg_name_version(program);
    let entry_file = program
        .manifest
        .as_ref()
        .map(|m| m.entry.clone())
        .or_else(|| program.modules.first().map(|m| m.file.clone()))
        .unwrap_or_else(|| "src/main.vt".to_string());
    let manifest_path = program
        .manifest
        .as_ref()
        .map(|_| program.root_dir.join("vitro.toml"));
    let entry_mod = program.entry_module.join("::");

    let mut out = String::from("{\n");
    out.push_str("  \"schema_version\": \"0.1\",\n");
    out.push_str("  \"package\": {\n");
    let _ = writeln!(out, "    \"name\": \"{}\",", json_escape(&pkg_name));
    let _ = writeln!(out, "    \"version\": \"{}\",", json_escape(&pkg_ver));
    let _ = writeln!(out, "    \"entry\": \"{}\",", json_escape(&entry_file));
    match manifest_path {
        Some(mp) => {
            let _ = writeln!(
                out,
                "    \"manifest_path\": \"{}\",",
                json_escape(&mp.to_string_lossy())
            );
        }
        None => out.push_str("    \"manifest_path\": null,\n"),
    }
    let _ = writeln!(
        out,
        "    \"root_dir\": \"{}\"",
        json_escape(&program.root_dir.to_string_lossy())
    );
    out.push_str("  },\n");
    let _ = writeln!(out, "  \"entry_module\": \"{}\",", json_escape(&entry_mod));

    out.push_str("  \"dependencies\": [");
    if !deps.is_empty() {
        out.push('\n');
        for (idx, d) in deps.iter().enumerate() {
            out.push_str("    {\n");
            let _ = writeln!(out, "      \"name\": \"{}\",", json_escape(&d.name));
            let _ = writeln!(out, "      \"version\": \"{}\",", json_escape(&d.version));
            match &d.path {
                Some(p) => {
                    let _ = writeln!(out, "      \"path\": \"{}\",", json_escape(p));
                }
                None => out.push_str("      \"path\": null,\n"),
            }
            let _ = writeln!(
                out,
                "      \"root_dir\": \"{}\",",
                json_escape(&d.root_dir)
            );
            let mods: Vec<String> = d
                .modules
                .iter()
                .map(|m| format!("\"{}\"", json_escape(m)))
                .collect();
            let _ = writeln!(out, "      \"modules\": [{}]", mods.join(", "));
            if idx + 1 < deps.len() {
                out.push_str("    },\n");
            } else {
                out.push_str("    }\n");
            }
        }
        out.push_str("  ],\n");
    } else {
        out.push_str("],\n");
    }

    out.push_str("  \"modules\": [");
    if !program.modules.is_empty() {
        out.push('\n');
        for (idx, lm) in program.modules.iter().enumerate() {
            let mod_name = lm.path.join("::");
            let mut imports = Vec::new();
            for item in &lm.module.items {
                if let Item::Import(imp) = item {
                    imports.push(format!("\"{}\"", json_escape(&imp.path.join("::"))));
                }
            }
            out.push_str("    {\n");
            let _ = writeln!(out, "      \"index\": {idx},");
            let _ = writeln!(out, "      \"module\": \"{}\",", json_escape(&mod_name));
            let _ = writeln!(out, "      \"file\": \"{}\",", json_escape(&lm.file));
            let _ = writeln!(out, "      \"imports\": [{}]", imports.join(", "));
            if idx + 1 < program.modules.len() {
                out.push_str("    },\n");
            } else {
                out.push_str("    }\n");
            }
        }
        out.push_str("  ]\n");
    } else {
        out.push_str("]\n");
    }
    out.push('}');
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExtDepSpec {
    path: Option<String>,
    url: Option<String>,
    registry: Option<String>,
    version: Option<String>,
    sha256: Option<String>,
}

impl ExtDepSpec {
    fn is_remote(&self) -> bool {
        self.url.is_some() || self.registry.is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExtManifest {
    name: String,
    version: String,
    entry: String,
    dependencies: BTreeMap<String, ExtDepSpec>,
}

impl ExtManifest {
    fn parse(source: &str, file: &str) -> Result<ExtManifest, Vec<Diagnostic>> {
        #[derive(Copy, Clone, PartialEq, Eq)]
        enum Section {
            None,
            Package,
            Dependencies,
            Other,
        }

        let make_err = |line: usize, message: String, hint: Option<String>| -> Vec<Diagnostic> {
            vec![Diagnostic {
                code: "E0001",
                severity: Severity::Error,
                file: file.to_string(),
                span: toml_line_span(line),
                message,
                hint,
                fix: None,
            }]
        };

        let mut section = Section::None;
        let mut saw_package = false;
        let mut name: Option<String> = None;
        let mut version: Option<String> = None;
        let mut entry: Option<String> = None;
        let mut dependencies = BTreeMap::new();

        for (line_idx, raw_line) in source.lines().enumerate() {
            let line_num = line_idx + 1;
            let stripped = strip_toml_comment(raw_line).trim();
            if stripped.is_empty() {
                continue;
            }
            if stripped.starts_with('[') {
                if !stripped.ends_with(']') || stripped.starts_with("[[") {
                    return Err(make_err(
                        line_num,
                        format!("malformed section header `{stripped}` in `vitro.toml`"),
                        Some("Expected `[package]` or `[dependencies]`.".to_string()),
                    ));
                }
                let header = stripped[1..stripped.len() - 1].trim();
                section = match header {
                    "package" => {
                        saw_package = true;
                        Section::Package
                    }
                    "dependencies" => Section::Dependencies,
                    _ => Section::Other,
                };
                continue;
            }

            let Some((raw_key, raw_val)) = split_toml_kv(stripped) else {
                return Err(make_err(
                    line_num,
                    format!("expected `key = value` in `vitro.toml`, found `{stripped}`"),
                    None,
                ));
            };

            match section {
                Section::None | Section::Other => continue,
                Section::Package => {
                    let key = unquote_toml_key(raw_key.trim());
                    let val = parse_toml_string(raw_val.trim()).ok_or_else(|| {
                        make_err(
                            line_num,
                            format!("expected string value for `{key}` in `vitro.toml`"),
                            Some(format!("Use `{key} = \"...\"`.")),
                        )
                    })?;
                    match key.as_str() {
                        "name" => name = Some(val),
                        "version" => version = Some(val),
                        "entry" => entry = Some(val),
                        _ => {}
                    }
                }
                Section::Dependencies => {
                    let dep_name = unquote_toml_key(raw_key.trim());
                    if dep_name.is_empty() {
                        return Err(make_err(
                            line_num,
                            "dependency name cannot be empty in `vitro.toml`".to_string(),
                            None,
                        ));
                    }
                    let spec = parse_ext_dep_spec(&dep_name, raw_val.trim(), line_num, file)?;
                    dependencies.insert(dep_name, spec);
                }
            }
        }

        if !saw_package {
            return Err(make_err(
                1,
                "missing `[package]` section in `vitro.toml`".to_string(),
                Some("Add `[package]` with `name = \"...\"`.".to_string()),
            ));
        }

        let name = name.filter(|s| !s.trim().is_empty()).ok_or_else(|| {
            make_err(
                1,
                "missing `name` in `[package]` of `vitro.toml`".to_string(),
                Some("Add `name = \"my_app\"` under `[package]`.".to_string()),
            )
        })?;

        Ok(ExtManifest {
            name,
            version: version.unwrap_or_else(|| "0.0.1".to_string()),
            entry: entry.unwrap_or_else(|| "src/main.vt".to_string()),
            dependencies,
        })
    }

    fn to_toml(&self) -> String {
        let mut out = String::new();
        out.push_str("[package]\n");
        let _ = writeln!(out, "name = \"{}\"", escape_toml_string(&self.name));
        let _ = writeln!(out, "version = \"{}\"", escape_toml_string(&self.version));
        let _ = writeln!(out, "entry = \"{}\"", escape_toml_string(&self.entry));

        if !self.dependencies.is_empty() {
            out.push_str("\n[dependencies]\n");
            for (dep_name, spec) in &self.dependencies {
                let mut fields = Vec::new();
                if let Some(p) = &spec.path {
                    fields.push(format!("path = \"{}\"", escape_toml_string(p)));
                }
                if let Some(u) = &spec.url {
                    fields.push(format!("url = \"{}\"", escape_toml_string(u)));
                }
                if let Some(r) = &spec.registry {
                    fields.push(format!("registry = \"{}\"", escape_toml_string(r)));
                }
                if let Some(v) = &spec.version {
                    fields.push(format!("version = \"{}\"", escape_toml_string(v)));
                }
                if let Some(s) = &spec.sha256 {
                    fields.push(format!("sha256 = \"{}\"", escape_toml_string(s)));
                }
                let _ = writeln!(
                    out,
                    "{} = {{ {} }}",
                    format_toml_key(dep_name),
                    fields.join(", ")
                );
            }
        }
        out
    }
}

fn parse_ext_dep_spec(
    dep_name: &str,
    raw_val: &str,
    line_num: usize,
    file: &str,
) -> Result<ExtDepSpec, Vec<Diagnostic>> {
    let make_err = |message: String, hint: Option<String>| -> Vec<Diagnostic> {
        vec![Diagnostic {
            code: "E0001",
            severity: Severity::Error,
            file: file.to_string(),
            span: toml_line_span(line_num),
            message,
            hint,
            fix: None,
        }]
    };

    if let Some(path) = parse_toml_string(raw_val) {
        if path.trim().is_empty() {
            return Err(make_err(
                format!("dependency `{dep_name}` path cannot be empty in `vitro.toml`"),
                Some(format!("Use `{dep_name} = {{ path = \"../{dep_name}\" }}`.")),
            ));
        }
        return Ok(ExtDepSpec {
            path: Some(path),
            url: None,
            registry: None,
            version: None,
            sha256: None,
        });
    }

    if raw_val.starts_with('{') && raw_val.ends_with('}') {
        let inner = raw_val[1..raw_val.len() - 1].trim();
        let pairs = split_top_level_commas(inner);
        let mut path_val: Option<String> = None;
        let mut url_val: Option<String> = None;
        let mut registry_val: Option<String> = None;
        let mut version_val: Option<String> = None;
        let mut sha256_val: Option<String> = None;

        for pair in pairs {
            let trimmed = pair.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((raw_k, raw_v)) = split_toml_kv(trimmed) else {
                return Err(make_err(
                    format!(
                        "malformed dependency entry `{trimmed}` for `{dep_name}` in `vitro.toml`"
                    ),
                    Some(format!("Use `{dep_name} = {{ path = \"../{dep_name}\" }}`.")),
                ));
            };
            let k = unquote_toml_key(raw_k.trim());
            let v = parse_toml_string(raw_v.trim()).ok_or_else(|| {
                make_err(
                    format!("expected string value for `{k}` in dependency `{dep_name}`"),
                    Some(format!("Use `{dep_name} = {{ path = \"../{dep_name}\" }}`.")),
                )
            })?;
            match k.as_str() {
                "path" if !v.trim().is_empty() => path_val = Some(v),
                "url" if !v.trim().is_empty() => url_val = Some(v),
                "registry" if !v.trim().is_empty() => registry_val = Some(v),
                "version" if !v.trim().is_empty() => version_val = Some(v),
                "sha256" if !v.trim().is_empty() => {
                    let norm = normalize_sha256(&v).map_err(|msg| make_err(msg, None))?;
                    sha256_val = Some(norm);
                }
                _ => {}
            }
        }

        if path_val.is_none() && url_val.is_none() && registry_val.is_none() {
            return Err(make_err(
                format!(
                    "missing `path`, `url`, or `registry` in dependency `{dep_name}` in `vitro.toml`"
                ),
                Some(format!(
                    "Use `{dep_name} = {{ path = \"../{dep_name}\" }}`, `{{ url = \"...\", sha256 = \"...\" }}`, or `{{ registry = \"...\", sha256 = \"...\" }}`."
                )),
            ));
        }

        return Ok(ExtDepSpec {
            path: path_val,
            url: url_val,
            registry: registry_val,
            version: version_val,
            sha256: sha256_val,
        });
    }

    Err(make_err(
        format!("invalid dependency specification `{raw_val}` for `{dep_name}` in `vitro.toml`"),
        Some(format!(
            "Use `{dep_name} = {{ path = \"../{dep_name}\" }}` or `{dep_name} = \"../{dep_name}\"`."
        )),
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ExtLockedPackage {
    name: String,
    version: String,
    path: String,
    checksum: String,
    source: Option<String>,
    sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct ExtLockfile {
    packages: Vec<ExtLockedPackage>,
}

impl ExtLockfile {
    fn parse(source: &str) -> Result<Self, String> {
        #[derive(Default)]
        struct Pending {
            name: Option<String>,
            version: Option<String>,
            path: Option<String>,
            checksum: Option<String>,
            source: Option<String>,
            sha256: Option<String>,
        }

        let finalize = |p: Pending| -> Result<ExtLockedPackage, String> {
            let name = p
                .name
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "missing `name` in `[[package]]` entry of `vitro.lock`".to_string())?;
            let version = p.version.filter(|s| !s.is_empty()).ok_or_else(|| {
                format!("missing `version` for package `{name}` in `vitro.lock`")
            })?;
            let path = p
                .path
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("missing `path` for package `{name}` in `vitro.lock`"))?;
            let checksum = p.checksum.filter(|s| !s.is_empty()).ok_or_else(|| {
                format!("missing `checksum` for package `{name}` in `vitro.lock`")
            })?;
            Ok(ExtLockedPackage {
                name,
                version,
                path,
                checksum,
                source: p.source,
                sha256: p.sha256,
            })
        };

        let mut packages = Vec::new();
        let mut current: Option<Pending> = None;

        for raw_line in source.lines() {
            let stripped = strip_toml_comment(raw_line).trim();
            if stripped.is_empty() {
                continue;
            }
            if stripped.starts_with("[[") && stripped.ends_with("]]") {
                if let Some(prev) = current.take() {
                    packages.push(finalize(prev)?);
                }
                current = Some(Pending::default());
                continue;
            }
            if stripped.starts_with('[') {
                continue;
            }
            let Some((raw_key, raw_val)) = split_toml_kv(stripped) else {
                continue;
            };
            let key = unquote_toml_key(raw_key.trim());
            if let Some(pkg) = current.as_mut()
                && let Some(val) = parse_toml_string(raw_val.trim())
            {
                match key.as_str() {
                    "name" => pkg.name = Some(val),
                    "version" => pkg.version = Some(val),
                    "path" => pkg.path = Some(val),
                    "checksum" => pkg.checksum = Some(val),
                    "source" => pkg.source = Some(val),
                    "sha256" => pkg.sha256 = normalize_sha256(&val).ok(),
                    _ => {}
                }
            }
        }
        if let Some(last) = current {
            packages.push(finalize(last)?);
        }
        Ok(Self { packages })
    }

    fn to_toml(&self) -> String {
        let mut out =
            String::from("# This file is automatically generated by Vitro.\nversion = 1\n");
        for pkg in &self.packages {
            out.push_str("\n[[package]]\n");
            let _ = writeln!(out, "name = \"{}\"", escape_toml_string(&pkg.name));
            let _ = writeln!(out, "version = \"{}\"", escape_toml_string(&pkg.version));
            let _ = writeln!(out, "path = \"{}\"", escape_toml_string(&pkg.path));
            let _ = writeln!(out, "checksum = \"{}\"", escape_toml_string(&pkg.checksum));
            if let Some(source) = &pkg.source {
                let _ = writeln!(out, "source = \"{}\"", escape_toml_string(source));
            }
            if let Some(sha256) = &pkg.sha256 {
                let _ = writeln!(out, "sha256 = \"{}\"", escape_toml_string(sha256));
            }
        }
        out
    }
}

#[derive(Debug, Clone)]
struct ResolvedCachedPkg {
    name: String,
    version: String,
    pkg_dir: PathBuf,
    source_sha256: String,
    cache_hit: bool,
}

fn registry_cache_root() -> Result<PathBuf, String> {
    if let Some(dir) = env::var_os("VITRO_CACHE_DIR").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir).join("registry"));
    }
    let home = env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .ok_or_else(|| {
            "cannot determine registry cache directory (set `VITRO_CACHE_DIR` or `HOME`)"
                .to_string()
        })?;
    Ok(PathBuf::from(home)
        .join(".vitro")
        .join("cache")
        .join("registry"))
}

fn normalize_sha256(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let hex_part = trimmed
        .strip_prefix("sha256:")
        .or_else(|| trimmed.strip_prefix("SHA256:"))
        .unwrap_or(trimmed);
    if hex_part.len() != 64 || !hex_part.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "invalid SHA-256 digest `{raw}` (expected 64 hex characters, optionally prefixed with `sha256:`)"
        ));
    }
    Ok(format!("sha256:{}", hex_part.to_ascii_lowercase()))
}

fn sha256_hex_part(normalized_sha256: &str) -> &str {
    normalized_sha256
        .strip_prefix("sha256:")
        .unwrap_or(normalized_sha256)
}

fn lookup_cached_pkg(
    cache_root: &Path,
    expected_sha256: &str,
) -> Result<Option<ResolvedCachedPkg>, String> {
    let hex = sha256_hex_part(expected_sha256);
    let entry_dir = cache_root.join(hex);
    let pkg_dir = entry_dir.join("pkg");
    let meta_path = entry_dir.join(".vitro-pkg-meta");
    if !pkg_dir.join("vitro.toml").is_file() || !meta_path.is_file() {
        return Ok(None);
    }

    let meta_raw = fs::read_to_string(&meta_path)
        .map_err(|e| format!("failed to read `{}`: {e}", meta_path.display()))?;
    let mut source_sha: Option<String> = None;
    let mut content_sha: Option<String> = None;
    let mut pkg_name: Option<String> = None;
    let mut pkg_ver: Option<String> = None;
    for line in meta_raw.lines() {
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "source_sha256" => source_sha = Some(v.trim().to_string()),
                "content_sha256" => content_sha = Some(v.trim().to_string()),
                "name" => pkg_name = Some(v.trim().to_string()),
                "version" => pkg_ver = Some(v.trim().to_string()),
                _ => {}
            }
        }
    }

    if source_sha.as_deref() != Some(expected_sha256) {
        return Err(format!(
            "cached package integrity mismatch in `{}`: expected `{expected_sha256}`, found `{}`",
            entry_dir.display(),
            source_sha.as_deref().unwrap_or("<missing>")
        ));
    }

    let actual_content = compute_package_checksum(&pkg_dir).map_err(|e| {
        format!(
            "failed to verify cached package `{}`: {e}",
            pkg_dir.display()
        )
    })?;
    if content_sha.as_deref() != Some(actual_content.as_str()) {
        return Err(format!(
            "cached package SHA-256 verification failed in `{}`: expected `{}`, got `{actual_content}`",
            pkg_dir.display(),
            content_sha.as_deref().unwrap_or("<missing>")
        ));
    }

    let (name, version) = match (pkg_name, pkg_ver) {
        (Some(n), Some(v)) => (n, v),
        _ => {
            let toml_src = fs::read_to_string(pkg_dir.join("vitro.toml"))
                .map_err(|e| format!("failed to read cached `vitro.toml`: {e}"))?;
            let m = ExtManifest::parse(&toml_src, "vitro.toml")
                .map_err(|diags| diags.into_iter().map(|d| d.message).collect::<Vec<_>>().join("; "))?;
            (m.name, m.version)
        }
    };

    Ok(Some(ResolvedCachedPkg {
        name,
        version,
        pkg_dir,
        source_sha256: expected_sha256.to_string(),
        cache_hit: true,
    }))
}

fn store_pkg_in_cache(
    cache_root: &Path,
    src_pkg_dir: &Path,
    source_sha256: &str,
    content_sha256: &str,
    source_desc: &str,
) -> Result<ResolvedCachedPkg, String> {
    let toml_path = src_pkg_dir.join("vitro.toml");
    let toml_src = fs::read_to_string(&toml_path)
        .map_err(|e| format!("failed to read `{}`: {e}", toml_path.display()))?;
    let manifest = ExtManifest::parse(&toml_src, &toml_path.to_string_lossy()).map_err(|diags| {
        diags
            .into_iter()
            .map(|d| d.message)
            .collect::<Vec<_>>()
            .join("; ")
    })?;

    fs::create_dir_all(cache_root)
        .map_err(|e| format!("failed to create registry cache `{}`: {e}", cache_root.display()))?;

    let hex = sha256_hex_part(source_sha256);
    let entry_dir = cache_root.join(hex);
    let final_pkg_dir = entry_dir.join("pkg");

    if let Some(hit) = lookup_cached_pkg(cache_root, source_sha256)? {
        return Ok(hit);
    }

    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_entry = cache_root.join(format!(".tmp_{}_{}", std::process::id(), seq));
    let tmp_pkg = tmp_entry.join("pkg");
    copy_pkg_tree(src_pkg_dir, &tmp_pkg)?;

    let meta_body = format!(
        "source_sha256={source_sha256}\ncontent_sha256={content_sha256}\nsource={source_desc}\nname={}\nversion={}\n",
        manifest.name, manifest.version
    );
    fs::write(tmp_entry.join(".vitro-pkg-meta"), meta_body)
        .map_err(|e| format!("failed to write cache metadata: {e}"))?;

    if entry_dir.exists() {
        let _ = fs::remove_dir_all(&tmp_entry);
        if let Some(hit) = lookup_cached_pkg(cache_root, source_sha256)? {
            return Ok(hit);
        }
        let _ = fs::remove_dir_all(&entry_dir);
        fs::create_dir_all(&entry_dir).map_err(|e| e.to_string())?;
        copy_pkg_tree(src_pkg_dir, &final_pkg_dir)?;
        let meta_body = format!(
            "source_sha256={source_sha256}\ncontent_sha256={content_sha256}\nsource={source_desc}\nname={}\nversion={}\n",
            manifest.name, manifest.version
        );
        fs::write(entry_dir.join(".vitro-pkg-meta"), meta_body).map_err(|e| e.to_string())?;
    } else if let Err(err) = fs::rename(&tmp_entry, &entry_dir) {
        let _ = fs::remove_dir_all(&tmp_entry);
        if let Some(hit) = lookup_cached_pkg(cache_root, source_sha256)? {
            return Ok(hit);
        }
        return Err(format!(
            "failed to finalize cache entry `{}`: {err}",
            entry_dir.display()
        ));
    }

    Ok(ResolvedCachedPkg {
        name: manifest.name,
        version: manifest.version,
        pkg_dir: final_pkg_dir,
        source_sha256: source_sha256.to_string(),
        cache_hit: false,
    })
}

fn copy_pkg_tree(src: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst)
        .map_err(|e| format!("failed to create directory `{}`: {e}", dst.display()))?;
    let entries = fs::read_dir(src)
        .map_err(|e| format!("failed to read `{}`: {e}", src.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("directory entry error: {e}"))?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "target" || name_str == ".git" || name_str == ".vitro-cache" {
            continue;
        }
        let src_path = entry.path();
        let dst_path = dst.join(&name);
        if src_path.is_dir() {
            copy_pkg_tree(&src_path, &dst_path)?;
        } else if src_path.is_file() {
            fs::copy(&src_path, &dst_path).map_err(|e| {
                format!(
                    "failed to copy `{}` to `{}`: {e}",
                    src_path.display(),
                    dst_path.display()
                )
            })?;
        }
    }
    Ok(())
}

fn resolve_ext_dep(
    dep_key: &str,
    root_dir: &Path,
    spec: &ExtDepSpec,
    lockfile: Option<&ExtLockfile>,
) -> Result<ResolvedCachedPkg, String> {
    let locked_sha = lockfile.and_then(|lf| {
        lf.packages.iter().find_map(|p| {
            if p.name == dep_key || p.source.as_deref().is_some_and(|s| {
                spec.url.as_deref().is_some_and(|u| s == format!("url:{u}"))
                    || spec.registry.as_deref().is_some_and(|r| s == format!("registry:{r}"))
            }) {
                p.sha256.clone().or_else(|| Some(p.checksum.clone()))
            } else {
                None
            }
        })
    });

    if let (Some(spec_sha), Some(lock_sha)) = (&spec.sha256, &locked_sha)
        && spec_sha != lock_sha
    {
        return Err(format!(
            "SHA-256 mismatch for dependency `{dep_key}` between `vitro.toml` ({spec_sha}) and `vitro.lock` ({lock_sha})"
        ));
    }

    let effective_sha = spec.sha256.as_deref().or(locked_sha.as_deref());

    if let Some(url) = &spec.url {
        return resolve_url_package(dep_key, url, effective_sha);
    }
    if let Some(registry) = &spec.registry {
        return resolve_registry_package(dep_key, registry, spec.version.as_deref(), effective_sha);
    }
    if let Some(path_str) = &spec.path {
        let dep_dir = root_dir.join(path_str);
        if !dep_dir.is_dir() {
            return Err(format!(
                "dependency `{dep_key}` directory `{}` does not exist",
                dep_dir.display()
            ));
        }
        let toml_src = fs::read_to_string(dep_dir.join("vitro.toml"))
            .map_err(|e| format!("failed to read `{}`: {e}", dep_dir.display()))?;
        let m = ExtManifest::parse(&toml_src, "vitro.toml")
            .map_err(|diags| diags.into_iter().map(|d| d.message).collect::<Vec<_>>().join("; "))?;
        let checksum = compute_package_checksum(&dep_dir)
            .map_err(|e| format!("checksum error for `{}`: {e}", dep_dir.display()))?;
        return Ok(ResolvedCachedPkg {
            name: m.name,
            version: m.version,
            pkg_dir: dep_dir,
            source_sha256: checksum,
            cache_hit: false,
        });
    }

    Err(format!(
        "dependency `{dep_key}` has no `path`, `url`, or `registry`"
    ))
}

fn resolve_url_package(
    dep_name: &str,
    url: &str,
    expected_sha256: Option<&str>,
) -> Result<ResolvedCachedPkg, String> {
    let cache_root = registry_cache_root()?;
    if let Some(exp) = expected_sha256
        && let Some(hit) = lookup_cached_pkg(&cache_root, exp)?
    {
        return Ok(hit);
    }

    if url.starts_with("file://") {
        let local_path = parse_file_url(url)?;
        if local_path.is_dir() {
            if !local_path.join("vitro.toml").is_file() {
                return Err(format!(
                    "dependency `{dep_name}` at `{url}` does not contain `vitro.toml`"
                ));
            }
            let actual_sha = compute_package_checksum(&local_path).map_err(|e| {
                format!(
                    "failed to compute SHA-256 for `{}`: {e}",
                    local_path.display()
                )
            })?;
            if let Some(exp) = expected_sha256
                && actual_sha != exp
            {
                return Err(format!(
                    "SHA-256 verification failed for `{dep_name}` ({url}): expected {exp}, got {actual_sha}"
                ));
            }
            return store_pkg_in_cache(&cache_root, &local_path, &actual_sha, &actual_sha, url);
        }
        if local_path.is_file() {
            let bytes = fs::read(&local_path)
                .map_err(|e| format!("failed to read `{}`: {e}", local_path.display()))?;
            return verify_unpack_and_cache(
                dep_name,
                url,
                &bytes,
                expected_sha256,
                &cache_root,
            );
        }
        return Err(format!(
            "package URL `{url}` does not exist at `{}`",
            local_path.display()
        ));
    }

    if url.starts_with("http://") || url.starts_with("https://") {
        let bytes = fetch_url_bytes(url)?;
        return verify_unpack_and_cache(dep_name, url, &bytes, expected_sha256, &cache_root);
    }

    Err(format!(
        "unsupported URL scheme for `{dep_name}`: `{url}` (expected `file://`, `http://`, or `https://`)"
    ))
}

fn resolve_registry_package(
    dep_name: &str,
    registry: &str,
    version_opt: Option<&str>,
    expected_sha256: Option<&str>,
) -> Result<ResolvedCachedPkg, String> {
    let cache_root = registry_cache_root()?;
    if let Some(exp) = expected_sha256
        && let Some(hit) = lookup_cached_pkg(&cache_root, exp)?
    {
        return Ok(hit);
    }

    let base = registry.trim_end_matches('/');
    if base.starts_with("file://") {
        let reg_dir = parse_file_url(base)?;
        if !reg_dir.is_dir() {
            return Err(format!(
                "registry directory `{}` does not exist for `{registry}`",
                reg_dir.display()
            ));
        }

        // 1. Check JSON index candidates
        for idx_path in [
            reg_dir.join(format!("{dep_name}.json")),
            reg_dir.join("index").join(format!("{dep_name}.json")),
            reg_dir.join("index.json"),
        ] {
            if idx_path.is_file() {
                let raw = fs::read_to_string(&idx_path)
                    .map_err(|e| format!("failed to read `{}`: {e}", idx_path.display()))?;
                if let Some((pkg_url, idx_sha)) =
                    resolve_from_registry_json(&raw, dep_name, version_opt, base)?
                {
                    let merged_sha = merge_expected_sha(expected_sha256, idx_sha.as_deref())?;
                    return resolve_url_package(dep_name, &pkg_url, merged_sha.as_deref());
                }
            }
        }

        // 2. Check directory/archive conventions under reg_dir
        let candidates = if let Some(ver) = version_opt {
            vec![
                reg_dir.join(dep_name).join(ver),
                reg_dir.join(dep_name).join(format!("{ver}.tar.gz")),
                reg_dir.join(dep_name).join(format!("{ver}.tgz")),
                reg_dir.join(format!("{dep_name}-{ver}.tar.gz")),
                reg_dir.join(format!("{dep_name}-{ver}.tgz")),
                reg_dir.join(dep_name).join(format!("{ver}.tar")),
            ]
        } else {
            let mut list = vec![
                reg_dir.join(dep_name),
                reg_dir.join(format!("{dep_name}.tar.gz")),
                reg_dir.join(format!("{dep_name}.tgz")),
            ];
            let pkg_parent = reg_dir.join(dep_name);
            if pkg_parent.is_dir()
                && !pkg_parent.join("vitro.toml").is_file()
                && let Ok(entries) = fs::read_dir(&pkg_parent)
            {
                let mut vers: Vec<PathBuf> = entries
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| p.join("vitro.toml").is_file())
                    .collect();
                vers.sort();
                if let Some(latest) = vers.pop() {
                    list.insert(0, latest);
                }
            }
            list
        };

        for cand in candidates {
            if (cand.is_dir() && cand.join("vitro.toml").is_file()) || cand.is_file() {
                let file_url = format!("file://{}", cand.to_string_lossy());
                return resolve_url_package(dep_name, &file_url, expected_sha256);
            }
        }

        return Err(format!(
            "package `{dep_name}`{} was not found in registry `{registry}`",
            version_opt
                .map(|v| format!(" v{v}"))
                .unwrap_or_default()
        ));
    }

    if base.starts_with("http://") || base.starts_with("https://") {
        let idx_urls = [
            format!("{base}/{dep_name}.json"),
            format!("{base}/index/{dep_name}.json"),
            format!("{base}/index.json"),
        ];
        for idx_url in &idx_urls {
            if let Ok(bytes) = fetch_url_bytes(idx_url)
                && let Ok(raw) = String::from_utf8(bytes)
                && let Some((pkg_url, idx_sha)) =
                    resolve_from_registry_json(&raw, dep_name, version_opt, base)?
            {
                let merged_sha = merge_expected_sha(expected_sha256, idx_sha.as_deref())?;
                return resolve_url_package(dep_name, &pkg_url, merged_sha.as_deref());
            }
        }
        if let Some(ver) = version_opt {
            for pkg_url in [
                format!("{base}/{dep_name}/{ver}.tar.gz"),
                format!("{base}/{dep_name}-{ver}.tar.gz"),
            ] {
                if let Ok(res) = resolve_url_package(dep_name, &pkg_url, expected_sha256) {
                    return Ok(res);
                }
            }
        }
        return Err(format!(
            "package `{dep_name}` was not found in remote registry `{registry}`"
        ));
    }

    Err(format!(
        "unsupported registry URL `{registry}` (expected `file://`, `http://`, or `https://`)"
    ))
}

fn merge_expected_sha(
    manifest_sha: Option<&str>,
    index_sha: Option<&str>,
) -> Result<Option<String>, String> {
    let norm_idx = match index_sha {
        Some(s) => Some(normalize_sha256(s)?),
        None => None,
    };
    match (manifest_sha, norm_idx) {
        (Some(m), Some(i)) if m != i => Err(format!(
            "SHA-256 mismatch between manifest (`{m}`) and registry index (`{i}`)"
        )),
        (Some(m), _) => Ok(Some(m.to_string())),
        (None, Some(i)) => Ok(Some(i)),
        (None, None) => Ok(None),
    }
}

fn resolve_from_registry_json(
    raw: &str,
    dep_name: &str,
    version_opt: Option<&str>,
    registry_base: &str,
) -> Result<Option<(String, Option<String>)>, String> {
    let json = parse_json(raw).map_err(|e| format!("invalid registry index JSON: {}", e.message))?;
    let JsonValue::Object(root) = json else {
        return Err("registry index JSON root must be an object".to_string());
    };

    // Form 1: global index.json { "packages": { "<name>": ... } } or { "<name>": ... }
    let pkg_entry = if let Some(JsonValue::Object(pkgs)) = root.get("packages") {
        pkgs.get(dep_name)
    } else if root.contains_key(dep_name) {
        root.get(dep_name)
    } else {
        None
    };

    let target_obj = if let Some(entry) = pkg_entry {
        match entry {
            JsonValue::Object(obj) => obj,
            _ => return Ok(None),
        }
    } else if root.get("name").and_then(JsonValue::as_str) == Some(dep_name)
        || root.contains_key("url")
        || root.contains_key("versions")
    {
        &root
    } else {
        return Ok(None);
    };

    let selected = if let Some(JsonValue::Object(versions)) = target_obj.get("versions") {
        let ver_key = if let Some(v) = version_opt {
            v.to_string()
        } else if let Some(latest) = target_obj.get("latest").and_then(JsonValue::as_str) {
            latest.to_string()
        } else {
            versions
                .keys()
                .max()
                .cloned()
                .ok_or_else(|| format!("no versions found for `{dep_name}` in registry index"))?
        };
        match versions.get(&ver_key) {
            Some(JsonValue::Object(vobj)) => vobj,
            _ => {
                return Err(format!(
                    "version `{ver_key}` not found for `{dep_name}` in registry index"
                ));
            }
        }
    } else {
        if let Some(req_ver) = version_opt
            && let Some(found_ver) = target_obj.get("version").and_then(JsonValue::as_str)
            && found_ver != req_ver
        {
            return Err(format!(
                "registry index has version `{found_ver}` for `{dep_name}`, expected `{req_ver}`"
            ));
        }
        target_obj
    };

    let raw_url = selected
        .get("url")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| format!("registry index entry for `{dep_name}` missing `url`"))?;
    let resolved_url = if raw_url.contains("://") {
        raw_url.to_string()
    } else {
        format!("{}/{}", registry_base, raw_url.trim_start_matches('/'))
    };
    let sha = selected
        .get("sha256")
        .and_then(JsonValue::as_str)
        .map(str::to_string);
    Ok(Some((resolved_url, sha)))
}

fn verify_unpack_and_cache(
    dep_name: &str,
    source_url: &str,
    archive_bytes: &[u8],
    expected_sha256: Option<&str>,
    cache_root: &Path,
) -> Result<ResolvedCachedPkg, String> {
    let actual_sha = sha256_bytes(archive_bytes);
    if let Some(exp) = expected_sha256
        && actual_sha != exp
    {
        return Err(format!(
            "SHA-256 verification failed for `{dep_name}` ({source_url}): expected {exp}, got {actual_sha}"
        ));
    }

    if let Some(hit) = lookup_cached_pkg(cache_root, &actual_sha)? {
        return Ok(hit);
    }

    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let unpack_dir = env::temp_dir().join(format!(
        "vitro_unpack_{}_{}_{}",
        std::process::id(),
        seq,
        nanos
    ));
    fs::create_dir_all(&unpack_dir)
        .map_err(|e| format!("failed to create unpack dir: {e}"))?;

    let is_gzip = archive_bytes.starts_with(&[0x1f, 0x8b])
        || source_url.ends_with(".tar.gz")
        .then_some(true)
        .or_else(|| source_url.ends_with(".tgz").then_some(true))
        .unwrap_or(false);
    let archive_file = unpack_dir.join(if is_gzip { "pkg.tar.gz" } else { "pkg.tar" });
    let extract_dir = unpack_dir.join("extracted");
    fs::create_dir_all(&extract_dir)
        .map_err(|e| format!("failed to create extract dir: {e}"))?;

    let write_res = fs::write(&archive_file, archive_bytes);
    if let Err(err) = write_res {
        let _ = fs::remove_dir_all(&unpack_dir);
        return Err(format!("failed to write temporary archive: {err}"));
    }

    let mut cmd = Command::new("tar");
    if is_gzip {
        cmd.arg("-xzf");
    } else {
        cmd.arg("-xf");
    }
    cmd.arg(&archive_file).arg("-C").arg(&extract_dir);
    let out = cmd.output();
    match out {
        Ok(o) if o.status.success() => {}
        Ok(o) => {
            let stderr = String::from_utf8_lossy(&o.stderr).trim().to_string();
            let _ = fs::remove_dir_all(&unpack_dir);
            return Err(format!(
                "failed to unpack archive from `{source_url}`: {stderr}"
            ));
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&unpack_dir);
            return Err(format!("failed to invoke `tar` on `{source_url}`: {e}"));
        }
    }

    let pkg_root = find_unpacked_pkg_root(&extract_dir);
    let Some(pkg_root) = pkg_root else {
        let _ = fs::remove_dir_all(&unpack_dir);
        return Err(format!(
            "unpacked archive from `{source_url}` does not contain `vitro.toml`"
        ));
    };

    let content_sha = compute_package_checksum(&pkg_root).map_err(|e| {
        let _ = fs::remove_dir_all(&unpack_dir);
        format!("failed to compute package checksum: {e}")
    })?;
    let res = store_pkg_in_cache(cache_root, &pkg_root, &actual_sha, &content_sha, source_url);
    let _ = fs::remove_dir_all(&unpack_dir);
    res
}

fn find_unpacked_pkg_root(extract_dir: &Path) -> Option<PathBuf> {
    if extract_dir.join("vitro.toml").is_file() {
        return Some(extract_dir.to_path_buf());
    }
    let entries: Vec<PathBuf> = fs::read_dir(extract_dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    if entries.len() == 1 && entries[0].join("vitro.toml").is_file() {
        return Some(entries[0].clone());
    }
    None
}

fn parse_file_url(url: &str) -> Result<PathBuf, String> {
    let rest = url
        .strip_prefix("file://")
        .ok_or_else(|| format!("expected `file://` URL, got `{url}`"))?;
    let path_part = if let Some(after_host) = rest.strip_prefix("localhost/") {
        format!("/{after_host}")
    } else {
        rest.to_string()
    };
    let decoded = percent_decode(&path_part);
    if decoded.is_empty() {
        return Err(format!("empty path in `file://` URL `{url}`"));
    }
    Ok(PathBuf::from(decoded))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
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

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn fetch_url_bytes(url: &str) -> Result<Vec<u8>, String> {
    let mut current = url.to_string();
    for _ in 0..5 {
        if let Some(rest) = current.strip_prefix("http://") {
            let (host_port, path) = match rest.find('/') {
                Some(idx) => (&rest[..idx], &rest[idx..]),
                None => (rest, "/"),
            };
            if host_port.is_empty() {
                return Err(format!("missing host in URL `{current}`"));
            }
            let addr_str = if host_port.contains(':') {
                host_port.to_string()
            } else {
                format!("{host_port}:80")
            };
            let addr = addr_str
                .to_socket_addrs()
                .map_err(|e| format!("failed to resolve `{addr_str}`: {e}"))?
                .next()
                .ok_or_else(|| format!("no socket address found for `{addr_str}`"))?;
            let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
                .map_err(|e| format!("TCP connect failed for `{addr}`: {e}"))?;
            let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

            let req = format!(
                "GET {path} HTTP/1.1\r\nHost: {host_port}\r\nUser-Agent: vitro-pkg/0.1\r\nConnection: close\r\n\r\n"
            );
            stream
                .write_all(req.as_bytes())
                .map_err(|e| format!("failed writing HTTP request: {e}"))?;
            let _ = stream.flush();

            let mut raw = Vec::new();
            stream
                .read_to_end(&mut raw)
                .map_err(|e| format!("failed reading HTTP response: {e}"))?;

            let (head_bytes, body_bytes) = if let Some(pos) = find_subslice(&raw, b"\r\n\r\n") {
                (&raw[..pos], &raw[pos + 4..])
            } else if let Some(pos) = find_subslice(&raw, b"\n\n") {
                (&raw[..pos], &raw[pos + 2..])
            } else {
                return Err(format!("malformed HTTP response from `{current}`"));
            };

            let head_str = String::from_utf8_lossy(head_bytes);
            let status_line = head_str.lines().next().unwrap_or("");
            let status: u16 = status_line
                .split_whitespace()
                .nth(1)
                .and_then(|s| s.parse().ok())
                .unwrap_or(200);

            let mut is_chunked = false;
            let mut location: Option<String> = None;
            for line in head_str.lines().skip(1) {
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("transfer-encoding")
                        && v.to_ascii_lowercase().contains("chunked")
                    {
                        is_chunked = true;
                    } else if k.trim().eq_ignore_ascii_case("location") {
                        location = Some(v.trim().to_string());
                    }
                }
            }

            if (300..400).contains(&status)
                && let Some(loc) = location
            {
                current = loc;
                continue;
            }
            if !(200..300).contains(&status) {
                return Err(format!("HTTP {status} fetching `{current}`"));
            }
            if is_chunked {
                return decode_chunked_http(body_bytes);
            }
            return Ok(body_bytes.to_vec());
        }

        if current.starts_with("https://") {
            let mut cmd = Command::new("curl");
            cmd.args([
                "--silent",
                "--show-error",
                "--location",
                "--max-time",
                "30",
                "-w",
                "\n__VITRO_HTTP_STATUS__:%{http_code}",
                "--",
                &current,
            ]);
            cmd.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let out = cmd
                .output()
                .map_err(|e| format!("failed to spawn `curl` for HTTPS request: {e}"))?;
            if !out.status.success() {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(if stderr.is_empty() {
                    format!("HTTPS request failed for `{current}`")
                } else {
                    stderr
                });
            }
            let marker = b"\n__VITRO_HTTP_STATUS__:";
            if let Some(pos) = rfind_subslice(&out.stdout, marker) {
                let body = &out.stdout[..pos];
                let code_str = String::from_utf8_lossy(&out.stdout[pos + marker.len()..]);
                let status: u16 = code_str.trim().parse().unwrap_or(200);
                if !(200..300).contains(&status) {
                    return Err(format!("HTTP {status} fetching `{current}`"));
                }
                return Ok(body.to_vec());
            }
            return Ok(out.stdout);
        }

        return Err(format!("unsupported URL scheme `{current}`"));
    }
    Err(format!("too many HTTP redirects fetching `{url}`"))
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn rfind_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

fn decode_chunked_http(mut data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while let Some(pos) = find_subslice(data, b"\r\n") {
        let size_line = String::from_utf8_lossy(&data[..pos]);
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let len = usize::from_str_radix(size_hex, 16)
            .map_err(|_| format!("invalid chunk size `{size_hex}` in HTTP response"))?;
        data = &data[pos + 2..];
        if len == 0 {
            break;
        }
        if data.len() < len {
            return Err("truncated HTTP chunked response".to_string());
        }
        out.extend_from_slice(&data[..len]);
        data = &data[len..];
        if data.starts_with(b"\r\n") {
            data = &data[2..];
        }
    }
    Ok(out)
}

/// Resolves any remote/registry dependencies into the local SHA-256 cache before calling `vitro_check::load_program`.
pub(crate) fn load_program_resolved(path: &Path) -> Result<LoadedProgram, Vec<Diagnostic>> {
    let Some((root_dir, rel_target)) = find_manifest_root_for_input(path) else {
        return load_program(path);
    };
    let manifest_path = root_dir.join("vitro.toml");
    let manifest_src = match fs::read_to_string(&manifest_path) {
        Ok(s) => s,
        Err(_) => return load_program(path),
    };
    let ext_manifest = ExtManifest::parse(&manifest_src, &manifest_path.to_string_lossy())?;
    if !ext_manifest.dependencies.values().any(ExtDepSpec::is_remote) {
        return load_program(path);
    }

    let lockfile = fs::read_to_string(root_dir.join("vitro.lock"))
        .ok()
        .and_then(|s| ExtLockfile::parse(&s).ok());

    let mut resolved_deps: BTreeMap<String, String> = BTreeMap::new();
    for (dep_key, spec) in &ext_manifest.dependencies {
        match resolve_ext_dep(dep_key, &root_dir, spec, lockfile.as_ref()) {
            Ok(res) => {
                resolved_deps.insert(dep_key.clone(), res.pkg_dir.to_string_lossy().into_owned());
            }
            Err(msg) => {
                return Err(vec![Diagnostic {
                    code: "E1001",
                    severity: Severity::Error,
                    file: manifest_path.to_string_lossy().into_owned(),
                    span: toml_line_span(1),
                    message: msg,
                    hint: Some(
                        "Check dependency `url`/`registry`/`sha256` in `vitro.toml` or `VITRO_CACHE_DIR`."
                            .to_string(),
                    ),
                    fix: None,
                }]);
            }
        }
    }

    let seq = STAGE_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let stage_dir = env::temp_dir().join(format!(
        "vitro_stage_{}_{}_{}",
        std::process::id(),
        seq,
        nanos
    ));
    if let Err(err) = stage_workspace_with_resolved_deps(
        &root_dir,
        &stage_dir,
        &ext_manifest,
        &resolved_deps,
    ) {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(vec![Diagnostic {
            code: "E1001",
            severity: Severity::Error,
            file: manifest_path.to_string_lossy().into_owned(),
            span: toml_line_span(1),
            message: err,
            hint: None,
            fix: None,
        }]);
    }

    let staged_input = match rel_target {
        Some(rel) => stage_dir.join(rel),
        None => stage_dir.clone(),
    };
    let result = load_program(&staged_input);
    let canon_stage = canonical_or_raw(&stage_dir);
    let _ = fs::remove_dir_all(&stage_dir);

    match result {
        Ok(mut prog) => {
            prog.root_dir = root_dir.clone();
            for lm in &mut prog.modules {
                lm.file = remap_staged_path(&lm.file, &stage_dir, &canon_stage, &root_dir);
            }
            Ok(prog)
        }
        Err(mut diags) => {
            for d in &mut diags {
                d.file = remap_staged_path(&d.file, &stage_dir, &canon_stage, &root_dir);
            }
            Err(diags)
        }
    }
}

fn find_manifest_root_for_input(path: &Path) -> Option<(PathBuf, Option<PathBuf>)> {
    if path.file_name().and_then(|n| n.to_str()) == Some("vitro.toml") {
        let root = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        return Some((root, Some(PathBuf::from("vitro.toml"))));
    }
    if path.is_dir() && path.join("vitro.toml").is_file() {
        return Some((path.to_path_buf(), None));
    }
    if path.is_file() {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        for cand in [Some(parent), parent.parent()].into_iter().flatten() {
            if cand.join("vitro.toml").is_file() {
                let rel = path.strip_prefix(cand).ok().map(Path::to_path_buf);
                return Some((cand.to_path_buf(), rel));
            }
        }
    }
    None
}

fn stage_workspace_with_resolved_deps(
    real_root: &Path,
    stage_dir: &Path,
    ext_manifest: &ExtManifest,
    resolved_deps: &BTreeMap<String, String>,
) -> Result<(), String> {
    fs::create_dir_all(stage_dir)
        .map_err(|e| format!("failed to create staging dir `{}`: {e}", stage_dir.display()))?;
    let entries = fs::read_dir(real_root)
        .map_err(|e| format!("failed to read `{}`: {e}", real_root.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("directory entry error: {e}"))?;
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str == "vitro.toml"
            || name_str == "target"
            || name_str == ".git"
            || name_str == ".vitro-cache"
        {
            continue;
        }
        let src_path = entry.path();
        let dst_path = stage_dir.join(&name);
        if src_path.is_dir() {
            copy_pkg_tree(&src_path, &dst_path)?;
        } else if src_path.is_file() {
            fs::copy(&src_path, &dst_path).map_err(|e| {
                format!(
                    "failed to copy `{}` to `{}`: {e}",
                    src_path.display(),
                    dst_path.display()
                )
            })?;
        }
    }

    let mut rewritten = ExtManifest {
        name: ext_manifest.name.clone(),
        version: ext_manifest.version.clone(),
        entry: ext_manifest.entry.clone(),
        dependencies: BTreeMap::new(),
    };
    let abs_real_root = canonical_or_raw(real_root);
    for (dep_key, spec) in &ext_manifest.dependencies {
        let resolved_path = if let Some(remote_cached) = resolved_deps.get(dep_key) {
            remote_cached.clone()
        } else if let Some(p) = &spec.path {
            canonical_or_raw(&abs_real_root.join(p))
                .to_string_lossy()
                .into_owned()
        } else {
            continue;
        };
        rewritten.dependencies.insert(
            dep_key.clone(),
            ExtDepSpec {
                path: Some(resolved_path),
                url: None,
                registry: None,
                version: None,
                sha256: None,
            },
        );
    }
    fs::write(stage_dir.join("vitro.toml"), rewritten.to_toml())
        .map_err(|e| format!("failed to write staged `vitro.toml`: {e}"))?;
    Ok(())
}

fn remap_staged_path(raw: &str, stage_dir: &Path, canon_stage: &Path, real_root: &Path) -> String {
    let p = Path::new(raw);
    if let Ok(rel) = p.strip_prefix(stage_dir) {
        return real_root.join(rel).to_string_lossy().into_owned();
    }
    if let Ok(rel) = p.strip_prefix(canon_stage) {
        return real_root.join(rel).to_string_lossy().into_owned();
    }
    raw.to_string()
}

fn toml_line_span(line: usize) -> Span {
    Span {
        start: 0,
        end: 0,
        line,
        col: 1,
        end_line: line,
        end_col: 1,
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_quotes {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quotes = false;
            }
        } else if ch == '"' {
            in_quotes = true;
        } else if ch == '#' {
            return &line[..idx];
        }
    }
    line
}

fn split_toml_kv(s: &str) -> Option<(&str, &str)> {
    let mut in_quotes = false;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_quotes {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quotes = false;
            }
        } else if ch == '"' {
            in_quotes = true;
        } else if ch == '=' {
            return Some((&s[..idx], &s[idx + 1..]));
        }
    }
    None
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut in_quotes = false;
    let mut escaped = false;
    let mut start = 0usize;
    for (idx, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_quotes {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quotes = false;
            }
        } else if ch == '"' {
            in_quotes = true;
        } else if ch == ',' {
            out.push(&s[start..idx]);
            start = idx + 1;
        }
    }
    out.push(&s[start..]);
    out
}

fn unquote_toml_key(raw: &str) -> String {
    parse_toml_string(raw).unwrap_or_else(|| raw.to_string())
}

fn parse_toml_string(raw: &str) -> Option<String> {
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next()? {
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => out.push(other),
                }
            } else {
                out.push(ch);
            }
        }
        return Some(out);
    }
    if raw.len() >= 2 && raw.starts_with('\'') && raw.ends_with('\'') {
        return Some(raw[1..raw.len() - 1].to_string());
    }
    None
}

fn escape_toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn format_toml_key(k: &str) -> String {
    if !k.is_empty()
        && k.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        k.to_string()
    } else {
        format!("\"{}\"", escape_toml_string(k))
    }
}

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const SHA256_H0: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

fn sha256_bytes(input: &[u8]) -> String {
    let mut state = SHA256_H0;
    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(input.len() + 64);
    padded.extend_from_slice(input);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0x00);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let (chunks, _) = padded.as_chunks::<64>();
    for chunk in chunks {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut hex = String::with_capacity(64);
    for word in state {
        let _ = write!(hex, "{word:08x}");
    }
    format!("sha256:{hex}")
}
