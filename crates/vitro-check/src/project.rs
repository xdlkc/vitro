use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use vitro_syntax::{Item, Module, Span, parse_module};

use crate::checker::check_loaded_program;
use crate::diagnostic::{CheckReport, Diagnostic, Severity};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencySpec {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub entry: String,
    pub dependencies: BTreeMap<String, DependencySpec>,
}

impl Manifest {
    pub fn parse(source: &str, file: &str) -> Result<Manifest, Vec<Diagnostic>> {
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
                span: line_span(line),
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

            let Some((raw_key, raw_val)) = split_key_value(stripped) else {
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
                    let spec = parse_dependency_spec(&dep_name, raw_val.trim(), line_num, file)?;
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

        Ok(Manifest {
            name,
            version: version.unwrap_or_else(|| "0.0.1".to_string()),
            entry: entry.unwrap_or_else(|| "src/main.vt".to_string()),
            dependencies,
        })
    }

    pub fn to_toml(&self) -> String {
        let mut out = String::new();
        out.push_str("[package]\n");
        let _ = writeln!(out, "name = \"{}\"", escape_toml_string(&self.name));
        let _ = writeln!(out, "version = \"{}\"", escape_toml_string(&self.version));
        let _ = writeln!(out, "entry = \"{}\"", escape_toml_string(&self.entry));

        if !self.dependencies.is_empty() {
            out.push_str("\n[dependencies]\n");
            for (dep_name, spec) in &self.dependencies {
                let _ = writeln!(
                    out,
                    "{} = {{ path = \"{}\" }}",
                    format_toml_key(dep_name),
                    escape_toml_string(&spec.path)
                );
            }
        }

        out
    }
}

fn parse_dependency_spec(
    dep_name: &str,
    raw_val: &str,
    line_num: usize,
    file: &str,
) -> Result<DependencySpec, Vec<Diagnostic>> {
    let make_err = |message: String, hint: Option<String>| -> Vec<Diagnostic> {
        vec![Diagnostic {
            code: "E0001",
            severity: Severity::Error,
            file: file.to_string(),
            span: line_span(line_num),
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
        return Ok(DependencySpec { path });
    }

    if raw_val.starts_with('{') && raw_val.ends_with('}') {
        let inner = raw_val[1..raw_val.len() - 1].trim();
        let pairs = split_top_level_commas(inner);
        let mut path_val: Option<String> = None;

        for pair in pairs {
            let trimmed = pair.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Some((raw_k, raw_v)) = split_key_value(trimmed) else {
                return Err(make_err(
                    format!("malformed dependency entry `{trimmed}` for `{dep_name}` in `vitro.toml`"),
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
            if k == "path" {
                path_val = Some(v);
            }
        }

        let path = path_val.filter(|p| !p.trim().is_empty()).ok_or_else(|| {
            make_err(
                format!("missing `path` in dependency `{dep_name}` in `vitro.toml`"),
                Some(format!("Use `{dep_name} = {{ path = \"../{dep_name}\" }}`.")),
            )
        })?;
        return Ok(DependencySpec { path });
    }

    Err(make_err(
        format!("invalid dependency specification `{raw_val}` for `{dep_name}` in `vitro.toml`"),
        Some(format!(
            "Use `{dep_name} = {{ path = \"../{dep_name}\" }}` or `{dep_name} = \"../{dep_name}\"`."
        )),
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockedPackage {
    pub name: String,
    pub version: String,
    pub path: String,
    pub checksum: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Lockfile {
    pub packages: Vec<LockedPackage>,
}

impl Lockfile {
    pub fn parse(source: &str, file: &str) -> Result<Lockfile, Vec<Diagnostic>> {
        let make_err = |line: usize, message: String, hint: Option<String>| -> Vec<Diagnostic> {
            vec![Diagnostic {
                code: "E0001",
                severity: Severity::Error,
                file: file.to_string(),
                span: line_span(line),
                message,
                hint,
                fix: None,
            }]
        };

        #[derive(Default)]
        struct PendingPkg {
            start_line: usize,
            name: Option<String>,
            version: Option<String>,
            path: Option<String>,
            checksum: Option<String>,
        }

        let finalize_pkg = |pending: PendingPkg| -> Result<LockedPackage, Vec<Diagnostic>> {
            let line = pending.start_line;
            let name = pending.name.filter(|s| !s.is_empty()).ok_or_else(|| {
                make_err(
                    line,
                    "missing `name` in `[[package]]` entry of `vitro.lock`".to_string(),
                    None,
                )
            })?;
            let version = pending.version.filter(|s| !s.is_empty()).ok_or_else(|| {
                make_err(
                    line,
                    format!("missing `version` for package `{name}` in `vitro.lock`"),
                    None,
                )
            })?;
            let path = pending.path.filter(|s| !s.is_empty()).ok_or_else(|| {
                make_err(
                    line,
                    format!("missing `path` for package `{name}` in `vitro.lock`"),
                    None,
                )
            })?;
            let checksum = pending.checksum.filter(|s| !s.is_empty()).ok_or_else(|| {
                make_err(
                    line,
                    format!("missing `checksum` for package `{name}` in `vitro.lock`"),
                    None,
                )
            })?;
            Ok(LockedPackage {
                name,
                version,
                path,
                checksum,
            })
        };

        let mut packages = Vec::new();
        let mut current: Option<PendingPkg> = None;

        for (line_idx, raw_line) in source.lines().enumerate() {
            let line_num = line_idx + 1;
            let stripped = strip_toml_comment(raw_line).trim();
            if stripped.is_empty() {
                continue;
            }
            if stripped.starts_with("[[") {
                if !stripped.ends_with("]]") {
                    return Err(make_err(
                        line_num,
                        format!("malformed array table header `{stripped}` in `vitro.lock`"),
                        Some("Expected `[[package]]`.".to_string()),
                    ));
                }
                let header = stripped[2..stripped.len() - 2].trim();
                if header != "package" {
                    return Err(make_err(
                        line_num,
                        format!("unexpected section `[[{header}]]` in `vitro.lock`"),
                        Some("Expected `[[package]]`.".to_string()),
                    ));
                }
                if let Some(prev) = current.take() {
                    packages.push(finalize_pkg(prev)?);
                }
                current = Some(PendingPkg {
                    start_line: line_num,
                    ..PendingPkg::default()
                });
                continue;
            }
            if stripped.starts_with('[') {
                return Err(make_err(
                    line_num,
                    format!("unexpected section header `{stripped}` in `vitro.lock`"),
                    Some("Expected `[[package]]`.".to_string()),
                ));
            }

            let Some((raw_key, raw_val)) = split_key_value(stripped) else {
                return Err(make_err(
                    line_num,
                    format!("expected `key = value` in `vitro.lock`, found `{stripped}`"),
                    None,
                ));
            };
            let key = unquote_toml_key(raw_key.trim());
            let raw_val = raw_val.trim();

            if let Some(pkg) = current.as_mut() {
                let val = parse_toml_string(raw_val).ok_or_else(|| {
                    make_err(
                        line_num,
                        format!("expected string value for `{key}` in `vitro.lock`"),
                        Some(format!("Use `{key} = \"...\"`.")),
                    )
                })?;
                match key.as_str() {
                    "name" => pkg.name = Some(val),
                    "version" => pkg.version = Some(val),
                    "path" => pkg.path = Some(val),
                    "checksum" => pkg.checksum = Some(val),
                    _ => {}
                }
            } else if key == "version" {
                // Allow optional top-level `version = 1` or `version = "1"`.
                if parse_toml_string(raw_val).is_none() && raw_val.parse::<u64>().is_err() {
                    return Err(make_err(
                        line_num,
                        format!("invalid lockfile version `{raw_val}` in `vitro.lock`"),
                        None,
                    ));
                }
            } else {
                return Err(make_err(
                    line_num,
                    format!("unexpected top-level key `{key}` outside `[[package]]` in `vitro.lock`"),
                    None,
                ));
            }
        }

        if let Some(last) = current {
            packages.push(finalize_pkg(last)?);
        }

        Ok(Lockfile { packages })
    }

    pub fn to_toml(&self) -> String {
        let mut out = String::from("# This file is automatically generated by Vitro.\nversion = 1\n");
        for pkg in &self.packages {
            out.push_str("\n[[package]]\n");
            let _ = writeln!(out, "name = \"{}\"", escape_toml_string(&pkg.name));
            let _ = writeln!(out, "version = \"{}\"", escape_toml_string(&pkg.version));
            let _ = writeln!(out, "path = \"{}\"", escape_toml_string(&pkg.path));
            let _ = writeln!(out, "checksum = \"{}\"", escape_toml_string(&pkg.checksum));
        }
        out
    }
}

/// Computes a deterministic SHA-256 content hash (`sha256:<hex>`) over all `.vt` files under `root`.
pub fn compute_package_checksum(root: &Path) -> std::io::Result<String> {
    let mut files = Vec::new();
    collect_vt_files(root, root, &mut files)?;
    files.sort_by(|a, b| a.0.cmp(&b.0));

    let mut payload = Vec::new();
    payload.extend_from_slice(b"vitro-pkg-v1\0");
    for (rel_path, full_path) in files {
        let bytes = fs::read(&full_path)?;
        payload.extend_from_slice(rel_path.as_bytes());
        payload.push(0);
        payload.extend_from_slice(&(bytes.len() as u64).to_be_bytes());
        payload.push(0);
        payload.extend_from_slice(&bytes);
        payload.push(0);
    }

    Ok(format!("sha256:{}", sha256_hex(&payload)))
}

fn collect_vt_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, PathBuf)>,
) -> std::io::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let file_name = entry.file_name();
        let name_str = file_name.to_string_lossy();
        if name_str == ".git" || name_str == "target" {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            collect_vt_files(root, &path, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("vt") {
            let rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.push((rel, path));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedDependency {
    pub name: String,
    pub version: String,
    pub root_dir: PathBuf,
    pub modules: Vec<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct LoadedModule {
    pub path: Vec<String>,
    pub file: String,
    pub source: String,
    pub module: Module,
}

#[derive(Debug, Clone)]
pub struct LoadedProgram {
    pub manifest: Option<Manifest>,
    pub root_dir: PathBuf,
    pub entry_module: Vec<String>,
    pub modules: Vec<LoadedModule>,
    pub dependencies: Vec<ResolvedDependency>,
    pub import_edges: Vec<BTreeMap<Vec<String>, usize>>,
}

impl LoadedProgram {
    pub(crate) fn search_roots(&self) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        if self.manifest.is_some() {
            let src_dir = self.root_dir.join("src");
            if src_dir.is_dir() {
                roots.push(src_dir);
            }
        }
        if let Some(entry) = self.modules.first() {
            let entry_path = Path::new(&entry.file);
            if let Some(parent) = entry_path.parent()
                && !parent.as_os_str().is_empty()
                && !roots.iter().any(|r| same_dir(r, parent))
            {
                roots.push(parent.to_path_buf());
            }
        }
        if !roots.iter().any(|r| same_dir(r, &self.root_dir)) {
            roots.push(self.root_dir.clone());
        }
        roots
    }

    pub fn resolve_import_index(&self, importer_idx: usize, import_path: &[String]) -> Option<usize> {
        if let Some(edge_map) = self.import_edges.get(importer_idx)
            && let Some(&idx) = edge_map.get(import_path)
            && idx < self.modules.len()
        {
            return Some(idx);
        }

        let roots = self.search_roots();
        let entry_prefix = self.entry_module.first().map(String::as_str);
        let importer_dir = self
            .modules
            .get(importer_idx)
            .and_then(|m| Path::new(&m.file).parent())
            .filter(|p| !p.as_os_str().is_empty());

        if let Some(resolved_file) = resolve_import_file(
            import_path,
            &roots,
            importer_dir,
            self.manifest.as_ref(),
            entry_prefix,
            None,
        ) {
            let target_canon = canonical_or_raw(&resolved_file);
            if let Some(idx) = self
                .modules
                .iter()
                .position(|m| canonical_or_raw(Path::new(&m.file)) == target_canon)
            {
                return Some(idx);
            }
        }

        // Fallback match by declared `module` path (useful for synthetic/in-memory programs)
        if let Some(idx) = self.modules.iter().position(|m| m.path == import_path) {
            return Some(idx);
        }
        if let Some(manifest) = &self.manifest
            && import_path.len() > 1
            && import_path[0] == manifest.name
            && let Some(idx) = self.modules.iter().position(|m| m.path == import_path[1..])
        {
            return Some(idx);
        }
        if let Some(prefix) = entry_prefix
            && import_path.len() > 1
            && import_path[0] == prefix
            && let Some(idx) = self.modules.iter().position(|m| m.path == import_path[1..])
        {
            return Some(idx);
        }
        None
    }
}

pub fn load_program(path: &Path) -> Result<LoadedProgram, Vec<Diagnostic>> {
    let (manifest, root_dir, entry_file) = locate_project_entry(path)?;
    let root_pkg = PackageContext::new_root(manifest.clone(), &root_dir, &entry_file);

    let mut loader = ProgramLoader {
        visiting: Vec::new(),
        canon_to_idx: HashMap::new(),
        modules: Vec::new(),
        import_edges: Vec::new(),
        dep_order: Vec::new(),
        deps_by_root: HashMap::new(),
        dep_manifests: HashMap::new(),
        diagnostics: Vec::new(),
    };

    let entry_idx = loader.load_file(&entry_file, &root_pkg, None, None);
    if !loader.diagnostics.is_empty() {
        return Err(loader.diagnostics);
    }

    let entry_module = entry_idx
        .and_then(|idx| loader.modules.get(idx))
        .map(|m| m.path.clone())
        .unwrap_or_default();

    let dependencies = loader
        .dep_order
        .into_iter()
        .filter_map(|root| loader.deps_by_root.remove(&root))
        .collect();

    Ok(LoadedProgram {
        manifest,
        root_dir,
        entry_module,
        modules: loader.modules,
        dependencies,
        import_edges: loader.import_edges,
    })
}

pub fn check_program(program: &LoadedProgram) -> CheckReport {
    check_loaded_program(program)
}

#[derive(Clone)]
struct PackageContext {
    alias: String,
    name: String,
    version: String,
    root_dir: PathBuf,
    canon_root: PathBuf,
    manifest: Option<Manifest>,
    search_roots: Vec<PathBuf>,
    is_dependency: bool,
}

impl PackageContext {
    fn new_root(manifest: Option<Manifest>, root_dir: &Path, entry_file: &Path) -> Self {
        let mut search_roots = Vec::new();
        let src_dir = root_dir.join("src");
        if manifest.is_some() && src_dir.is_dir() {
            search_roots.push(src_dir);
        }
        if let Some(entry_dir) = entry_file.parent()
            && !entry_dir.as_os_str().is_empty()
            && !search_roots.iter().any(|r| same_dir(r, entry_dir))
        {
            search_roots.push(entry_dir.to_path_buf());
        }
        if !search_roots.iter().any(|r| same_dir(r, root_dir)) {
            search_roots.push(root_dir.to_path_buf());
        }

        let name = manifest
            .as_ref()
            .map(|m| m.name.clone())
            .unwrap_or_else(|| {
                root_dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "root".to_string())
            });
        let version = manifest
            .as_ref()
            .map(|m| m.version.clone())
            .unwrap_or_else(|| "0.0.1".to_string());

        Self {
            alias: name.clone(),
            name,
            version,
            root_dir: root_dir.to_path_buf(),
            canon_root: canonical_or_raw(root_dir),
            manifest,
            search_roots,
            is_dependency: false,
        }
    }

    fn new_dependency(dep_key: &str, dep_root: &Path, manifest: Option<Manifest>) -> Self {
        let canon_root = canonical_or_raw(dep_root);
        let mut search_roots = Vec::new();
        let src_dir = canon_root.join("src");
        if src_dir.is_dir() {
            search_roots.push(src_dir);
        }
        if !search_roots.iter().any(|r| same_dir(r, &canon_root)) {
            search_roots.push(canon_root.clone());
        }

        let name = manifest
            .as_ref()
            .map(|m| m.name.clone())
            .unwrap_or_else(|| dep_key.to_string());
        let version = manifest
            .as_ref()
            .map(|m| m.version.clone())
            .unwrap_or_else(|| "0.0.1".to_string());

        Self {
            alias: dep_key.to_string(),
            name,
            version,
            root_dir: canon_root.clone(),
            canon_root,
            manifest,
            search_roots,
            is_dependency: true,
        }
    }
}

struct ProgramLoader {
    visiting: Vec<PathBuf>,
    canon_to_idx: HashMap<PathBuf, usize>,
    modules: Vec<LoadedModule>,
    import_edges: Vec<BTreeMap<Vec<String>, usize>>,
    dep_order: Vec<PathBuf>,
    deps_by_root: HashMap<PathBuf, ResolvedDependency>,
    dep_manifests: HashMap<PathBuf, Option<Manifest>>,
    diagnostics: Vec<Diagnostic>,
}

impl ProgramLoader {
    fn record_dep_module(&mut self, pkg: &PackageContext, mod_path: &[String]) {
        if !pkg.is_dependency {
            return;
        }
        let entry = self
            .deps_by_root
            .entry(pkg.canon_root.clone())
            .or_insert_with(|| {
                self.dep_order.push(pkg.canon_root.clone());
                ResolvedDependency {
                    name: pkg.name.clone(),
                    version: pkg.version.clone(),
                    root_dir: pkg.canon_root.clone(),
                    modules: Vec::new(),
                }
            });
        let path_vec = mod_path.to_vec();
        if !entry.modules.contains(&path_vec) {
            entry.modules.push(path_vec);
        }
    }

    fn load_dep_manifest(
        &mut self,
        dep_root: &Path,
        importer_file: &str,
        span: Span,
    ) -> Result<Option<Manifest>, ()> {
        let canon = canonical_or_raw(dep_root);
        if let Some(cached) = self.dep_manifests.get(&canon) {
            return Ok(cached.clone());
        }
        let toml_path = canon.join("vitro.toml");
        if !toml_path.is_file() {
            self.dep_manifests.insert(canon, None);
            return Ok(None);
        }
        match read_manifest(&toml_path) {
            Ok(m) => {
                self.dep_manifests.insert(canon, Some(m.clone()));
                Ok(Some(m))
            }
            Err(mut errs) => {
                if errs.is_empty() {
                    self.diagnostics.push(Diagnostic {
                        code: "E1001",
                        severity: Severity::Error,
                        file: importer_file.to_string(),
                        span,
                        message: format!("failed to parse `{}`", toml_path.display()),
                        hint: None,
                        fix: None,
                    });
                } else {
                    self.diagnostics.append(&mut errs);
                }
                Err(())
            }
        }
    }

    fn load_file(
        &mut self,
        file_path: &Path,
        pkg: &PackageContext,
        pkg_entry_prefix: Option<&str>,
        import_site: Option<(&str, Span, &str)>,
    ) -> Option<usize> {
        let canon = canonical_or_raw(file_path);

        if self.visiting.contains(&canon) {
            if let Some((importer_file, span, import_name)) = import_site {
                self.diagnostics.push(Diagnostic {
                    code: "E1003",
                    severity: Severity::Error,
                    file: importer_file.to_string(),
                    span,
                    message: format!("cyclic import detected for module `{import_name}`"),
                    hint: Some("Break the circular `import` dependency between modules.".to_string()),
                    fix: None,
                });
            }
            return None;
        }

        if let Some(&existing) = self.canon_to_idx.get(&canon) {
            let mod_path = self.modules[existing].path.clone();
            self.record_dep_module(pkg, &mod_path);
            return Some(existing);
        }

        let display_file = file_path.to_string_lossy().to_string();
        let source = match fs::read_to_string(file_path) {
            Ok(s) => s,
            Err(err) => {
                let (err_file, span, msg) = if let Some((importer_file, span, import_name)) = import_site {
                    (
                        importer_file.to_string(),
                        span,
                        format!("cannot read imported module `{import_name}` at `{display_file}`: {err}"),
                    )
                } else {
                    (
                        display_file,
                        line_span(1),
                        format!("cannot read `{}`: {err}", file_path.display()),
                    )
                };
                self.diagnostics.push(Diagnostic {
                    code: "E1001",
                    severity: Severity::Error,
                    file: err_file,
                    span,
                    message: msg,
                    hint: None,
                    fix: None,
                });
                return None;
            }
        };

        let module = match parse_module(&source) {
            Ok(m) => m,
            Err(errs) => {
                for e in errs {
                    self.diagnostics.push(Diagnostic {
                        code: "E0001",
                        severity: Severity::Error,
                        file: display_file.clone(),
                        span: e.span,
                        message: e.message,
                        hint: e.hint,
                        fix: None,
                    });
                }
                return None;
            }
        };

        let next_entry_prefix = pkg_entry_prefix
            .map(str::to_string)
            .or_else(|| module.path.first().cloned());

        let idx = self.modules.len();
        self.canon_to_idx.insert(canon.clone(), idx);
        let imports: Vec<_> = module
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Import(imp) => Some(imp.clone()),
                _ => None,
            })
            .collect();

        let mod_path = module.path.clone();
        self.modules.push(LoadedModule {
            path: mod_path.clone(),
            file: display_file.clone(),
            source,
            module,
        });
        self.import_edges.push(BTreeMap::new());
        self.record_dep_module(pkg, &mod_path);

        self.visiting.push(canon);
        let current_dir = file_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf);

        for imp in imports {
            let import_name = imp.path.join("::");
            if let Some(dep_name) = imp.path.first()
                && let Some(dep_spec) = pkg
                    .manifest
                    .as_ref()
                    .and_then(|m| m.dependencies.get(dep_name))
            {
                let dep_root = pkg.root_dir.join(&dep_spec.path);
                if !dep_root.is_dir() {
                    self.diagnostics.push(Diagnostic {
                        code: "E1001",
                        severity: Severity::Error,
                        file: display_file.clone(),
                        span: imp.span,
                        message: format!(
                            "cannot find dependency `{dep_name}` at `{}`",
                            dep_root.display()
                        ),
                        hint: Some(format!(
                            "Check the path for `{dep_name}` in `{}/vitro.toml`.",
                            pkg.root_dir.display()
                        )),
                        fix: None,
                    });
                    continue;
                }
                let Ok(dep_manifest) = self.load_dep_manifest(&dep_root, &display_file, imp.span)
                else {
                    continue;
                };
                let dep_ctx = PackageContext::new_dependency(dep_name, &dep_root, dep_manifest);
                if let Some(target_file) = resolve_dependency_import_file(&dep_ctx, &imp.path) {
                    if let Some(target_idx) = self.load_file(
                        &target_file,
                        &dep_ctx,
                        None,
                        Some((&display_file, imp.span, &import_name)),
                    ) {
                        self.import_edges[idx].insert(imp.path.clone(), target_idx);
                    }
                } else {
                    self.diagnostics.push(Diagnostic {
                        code: "E1001",
                        severity: Severity::Error,
                        file: display_file.clone(),
                        span: imp.span,
                        message: format!(
                            "cannot find module `{import_name}` in dependency `{dep_name}`"
                        ),
                        hint: Some(format!(
                            "Expected `src/lib.vt`, `src/main.vt`, or `src/<submod>.vt` under `{}`.",
                            dep_ctx.root_dir.display()
                        )),
                        fix: None,
                    });
                }
                continue;
            }

            if let Some(target_file) = resolve_import_file(
                &imp.path,
                &pkg.search_roots,
                current_dir.as_deref(),
                pkg.manifest.as_ref(),
                next_entry_prefix.as_deref(),
                Some(pkg.alias.as_str()),
            ) {
                if let Some(target_idx) = self.load_file(
                    &target_file,
                    pkg,
                    next_entry_prefix.as_deref(),
                    Some((&display_file, imp.span, &import_name)),
                ) {
                    self.import_edges[idx].insert(imp.path.clone(), target_idx);
                }
            } else {
                self.diagnostics.push(Diagnostic {
                    code: "E1001",
                    severity: Severity::Error,
                    file: display_file.clone(),
                    span: imp.span,
                    message: format!("cannot find module `{import_name}`"),
                    hint: Some(format!(
                        "Expected `{}.vt` relative to `{}`.",
                        imp.path.join("/"),
                        pkg.search_roots
                            .first()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| ".".to_string())
                    )),
                    fix: None,
                });
            }
        }
        self.visiting.pop();

        Some(idx)
    }
}

fn resolve_dependency_import_file(pkg: &PackageContext, import_path: &[String]) -> Option<PathBuf> {
    if import_path.is_empty() {
        return None;
    }
    if import_path.len() == 1 {
        let src_lib = pkg.root_dir.join("src").join("lib.vt");
        if src_lib.is_file() {
            return Some(src_lib);
        }
        let src_main = pkg.root_dir.join("src").join("main.vt");
        if src_main.is_file() {
            return Some(src_main);
        }
        if let Some(manifest) = &pkg.manifest {
            let entry = pkg.root_dir.join(&manifest.entry);
            if entry.is_file() {
                return Some(entry);
            }
        }
        let root_lib = pkg.root_dir.join("lib.vt");
        if root_lib.is_file() {
            return Some(root_lib);
        }
        let root_main = pkg.root_dir.join("main.vt");
        if root_main.is_file() {
            return Some(root_main);
        }
        return None;
    }

    let sub = &import_path[1..];
    for root in &pkg.search_roots {
        if let Some(found) = check_slice_under_root(root, sub) {
            return Some(found);
        }
    }
    None
}

fn locate_project_entry(path: &Path) -> Result<(Option<Manifest>, PathBuf, PathBuf), Vec<Diagnostic>> {
    if path.file_name().and_then(|n| n.to_str()) == Some("vitro.toml") {
        let root_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let manifest = read_manifest(path)?;
        let entry_file = root_dir.join(&manifest.entry);
        return Ok((Some(manifest), root_dir, entry_file));
    }

    if path.is_dir() {
        let toml_path = path.join("vitro.toml");
        if toml_path.is_file() {
            let manifest = read_manifest(&toml_path)?;
            let entry_file = path.join(&manifest.entry);
            return Ok((Some(manifest), path.to_path_buf(), entry_file));
        }
        let src_main = path.join("src").join("main.vt");
        if src_main.is_file() {
            return Ok((None, path.to_path_buf(), src_main));
        }
        let main_vt = path.join("main.vt");
        if main_vt.is_file() {
            return Ok((None, path.to_path_buf(), main_vt));
        }
        return Err(vec![Diagnostic {
            code: "E1001",
            severity: Severity::Error,
            file: path.display().to_string(),
            span: line_span(1),
            message: format!(
                "no `vitro.toml`, `src/main.vt`, or `main.vt` found in `{}`",
                path.display()
            ),
            hint: Some("Pass a `.vt` file, `vitro.toml`, or project directory.".to_string()),
            fix: None,
        }]);
    }

    // `path` is a `.vt` file (or nonexistent path)
    if !path.exists() {
        return Err(vec![Diagnostic {
            code: "E1001",
            severity: Severity::Error,
            file: path.display().to_string(),
            span: line_span(1),
            message: format!("file `{}` does not exist", path.display()),
            hint: None,
            fix: None,
        }]);
    }

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let candidates = [Some(parent), parent.parent()];
    for cand_opt in candidates.into_iter().flatten() {
        let toml_path = cand_opt.join("vitro.toml");
        if toml_path.is_file() {
            let manifest = read_manifest(&toml_path)?;
            return Ok((Some(manifest), cand_opt.to_path_buf(), path.to_path_buf()));
        }
    }

    Ok((None, parent.to_path_buf(), path.to_path_buf()))
}

fn read_manifest(toml_path: &Path) -> Result<Manifest, Vec<Diagnostic>> {
    let file_str = toml_path.to_string_lossy().to_string();
    let content = fs::read_to_string(toml_path).map_err(|err| {
        vec![Diagnostic {
            code: "E1001",
            severity: Severity::Error,
            file: file_str.clone(),
            span: line_span(1),
            message: format!("cannot read `{file_str}`: {err}"),
            hint: None,
            fix: None,
        }]
    })?;
    Manifest::parse(&content, &file_str)
}

fn resolve_import_file(
    import_path: &[String],
    search_roots: &[PathBuf],
    current_dir: Option<&Path>,
    manifest: Option<&Manifest>,
    entry_prefix: Option<&str>,
    pkg_alias: Option<&str>,
) -> Option<PathBuf> {
    if import_path.is_empty() {
        return None;
    }

    let mut roots: Vec<&Path> = search_roots.iter().map(PathBuf::as_path).collect();
    if let Some(cur) = current_dir
        && !roots.iter().any(|r| same_dir(r, cur))
    {
        roots.push(cur);
    }

    let mut candidate_slices: Vec<&[String]> = vec![import_path];
    if let Some(m) = manifest
        && import_path.len() > 1
        && import_path[0] == m.name
    {
        candidate_slices.push(&import_path[1..]);
    }
    if let Some(alias) = pkg_alias
        && import_path.len() > 1
        && import_path[0] == alias
        && manifest.is_none_or(|m| m.name != alias)
    {
        candidate_slices.push(&import_path[1..]);
    }
    if let Some(prefix) = entry_prefix
        && import_path.len() > 1
        && import_path[0] == prefix
        && manifest.is_none_or(|m| m.name != prefix)
        && pkg_alias.is_none_or(|a| a != prefix)
    {
        candidate_slices.push(&import_path[1..]);
    }

    for slice in candidate_slices {
        for root in &roots {
            if let Some(found) = check_slice_under_root(root, slice) {
                return Some(found);
            }
        }
    }

    None
}

fn check_slice_under_root(root: &Path, segments: &[String]) -> Option<PathBuf> {
    if segments.is_empty() {
        return None;
    }
    let mut file_candidate = root.to_path_buf();
    for (idx, seg) in segments.iter().enumerate() {
        if idx + 1 == segments.len() {
            file_candidate.push(format!("{seg}.vt"));
        } else {
            file_candidate.push(seg);
        }
    }
    if file_candidate.is_file() {
        return Some(file_candidate);
    }

    let mut mod_candidate = root.to_path_buf();
    for seg in segments {
        mod_candidate.push(seg);
    }
    mod_candidate.push("mod.vt");
    if mod_candidate.is_file() {
        return Some(mod_candidate);
    }

    None
}

fn canonical_or_raw(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn same_dir(a: &Path, b: &Path) -> bool {
    canonical_or_raw(a) == canonical_or_raw(b)
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '#' if !in_double && !in_single => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn split_key_value(s: &str) -> Option<(&str, &str)> {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            '=' if !in_double && !in_single => {
                return Some((&s[..idx], &s[idx + 1..]));
            }
            _ => {}
        }
    }
    None
}

fn split_top_level_commas(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match ch {
            '\\' if in_double => escaped = true,
            '"' if !in_single => in_double = !in_double,
            '\'' if !in_double => in_single = !in_single,
            ',' if !in_double && !in_single => {
                parts.push(&s[start..idx]);
                start = idx + 1;
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

fn unquote_toml_key(raw: &str) -> String {
    parse_toml_string(raw).unwrap_or_else(|| raw.to_string())
}

fn format_toml_key(key: &str) -> String {
    if !key.is_empty()
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        key.to_string()
    } else {
        format!("\"{}\"", escape_toml_string(key))
    }
}

fn escape_toml_string(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

fn parse_toml_string(raw: &str) -> Option<String> {
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next()? {
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    '\\' => out.push('\\'),
                    '"' => out.push('"'),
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

fn line_span(line: usize) -> Span {
    Span {
        start: 0,
        end: 0,
        line,
        col: 1,
        end_line: line,
        end_col: 1,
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

pub(crate) fn sha256_hex(input: &[u8]) -> String {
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

    let mut out = String::with_capacity(64);
    for word in state {
        let _ = write!(out, "{word:08x}");
    }
    out
}
