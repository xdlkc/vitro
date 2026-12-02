use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::ExitCode;

use vitro_check::diagnostic::json_escape;
use vitro_check::{
    CheckReport, DependencySpec, LoadedProgram, LockedPackage, Lockfile, Manifest,
    compute_package_checksum,
};
use vitro_edit::format_source;
use vitro_syntax::Item;

use crate::{indent_json, load_program_for_cmd};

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
    let manifest = Manifest {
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
    let manifest = Manifest {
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
    let mut positional = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--path=") {
            dep_path = Some(val.to_string());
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
                "-h" | "--help" => {
                    println!("USAGE: vitro add <name> --path <dir>");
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
        eprintln!("error: `vitro add` expects `<name> --path <dir>`");
        return ExitCode::from(2);
    }
    let Some(dep_path_str) = dep_path.filter(|p| !p.trim().is_empty()) else {
        eprintln!("error: `vitro add` requires `--path <dir>`");
        return ExitCode::from(2);
    };

    let dep_name = &positional[0];
    if dep_name.trim().is_empty() {
        eprintln!("error: dependency name cannot be empty");
        return ExitCode::from(2);
    }

    let root_dir = Path::new(".");
    let manifest_path = root_dir.join("vitro.toml");
    let mut manifest = match read_manifest_from(&manifest_path) {
        Ok(m) => m,
        Err(code) => return code,
    };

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
    let dep_manifest = match read_manifest_from(&dep_manifest_path) {
        Ok(m) => m,
        Err(code) => return code,
    };

    manifest.dependencies.insert(
        dep_name.clone(),
        DependencySpec {
            path: dep_path_str.clone(),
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
    ExitCode::SUCCESS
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
    let mut manifest = match read_manifest_from(&manifest_path) {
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

fn read_manifest_from(path: &Path) -> Result<Manifest, ExitCode> {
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
    Manifest::parse(&content, &file_str).map_err(|diags| {
        let report = CheckReport {
            files_checked: 1,
            diagnostics: diags,
        };
        eprintln!("{}", report.to_human());
        ExitCode::from(1)
    })
}

fn regenerate_lockfile(root_dir: &Path, root_manifest: &Manifest) -> Result<Lockfile, String> {
    let lock_path = root_dir.join("vitro.lock");
    let abs_root = canonical_or_raw(root_dir);
    let mut by_key: BTreeMap<(String, String), LockedPackage> = BTreeMap::new();
    let mut visited_roots: HashSet<PathBuf> = HashSet::new();
    visited_roots.insert(abs_root.clone());

    collect_locked_packages(
        root_dir,
        &abs_root,
        root_manifest,
        &mut visited_roots,
        &mut by_key,
    )?;

    let lockfile = Lockfile {
        packages: by_key.into_values().collect(),
    };
    fs::write(&lock_path, lockfile.to_toml())
        .map_err(|e| format!("failed to write `{}`: {e}", lock_path.display()))?;
    Ok(lockfile)
}

fn collect_locked_packages(
    pkg_dir: &Path,
    workspace_root: &Path,
    manifest: &Manifest,
    visited_roots: &mut HashSet<PathBuf>,
    out: &mut BTreeMap<(String, String), LockedPackage>,
) -> Result<(), String> {
    for (dep_key, spec) in &manifest.dependencies {
        let dep_dir = pkg_dir.join(&spec.path);
        if !dep_dir.is_dir() {
            return Err(format!(
                "dependency `{dep_key}` directory `{}` does not exist",
                dep_dir.display()
            ));
        }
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
            Manifest::parse(&dep_src, &dep_toml.to_string_lossy()).map_err(|diags| {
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
        let display_path = if canonical_or_raw(pkg_dir) == *workspace_root {
            spec.path.clone()
        } else {
            relative_path_display(workspace_root, &canon_dep)
        };

        out.insert(
            (dep_manifest.name.clone(), display_path.clone()),
            LockedPackage {
                name: dep_manifest.name.clone(),
                version: dep_manifest.version.clone(),
                path: display_path,
                checksum,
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
