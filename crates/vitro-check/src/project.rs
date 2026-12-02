use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use vitro_syntax::{Item, Module, Span, parse_module};

use crate::checker::check_loaded_program;
use crate::diagnostic::{CheckReport, Diagnostic, Severity};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub entry: String,
}

impl Manifest {
    pub fn parse(source: &str, file: &str) -> Result<Manifest, Vec<Diagnostic>> {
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
        let mut in_package = false;
        let mut saw_package = false;
        let mut name: Option<String> = None;
        let mut version: Option<String> = None;
        let mut entry: Option<String> = None;

        for (line_idx, raw_line) in source.lines().enumerate() {
            let line_num = line_idx + 1;
            let stripped = strip_toml_comment(raw_line).trim();
            if stripped.is_empty() {
                continue;
            }
            if stripped.starts_with('[') {
                if !stripped.ends_with(']') {
                    return Err(make_err(
                        line_num,
                        format!("malformed section header `{stripped}` in `vitro.toml`"),
                        Some("Expected `[package]`.".to_string()),
                    ));
                }
                let section = stripped[1..stripped.len() - 1].trim();
                in_package = section == "package";
                if in_package {
                    saw_package = true;
                }
                continue;
            }

            let Some((raw_key, raw_val)) = stripped.split_once('=') else {
                return Err(make_err(
                    line_num,
                    format!("expected `key = \"value\"` in `vitro.toml`, found `{stripped}`"),
                    None,
                ));
            };

            if !in_package {
                continue;
            }

            let key = raw_key.trim();
            let val = parse_toml_string(raw_val.trim()).ok_or_else(|| {
                make_err(
                    line_num,
                    format!("expected string value for `{key}` in `vitro.toml`"),
                    Some(format!("Use `{key} = \"...\"`.")),
                )
            })?;

            match key {
                "name" => name = Some(val),
                "version" => version = Some(val),
                "entry" => entry = Some(val),
                _ => {}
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
            version: version.unwrap_or_else(|| "0.1.0".to_string()),
            entry: entry.unwrap_or_else(|| "src/main.vt".to_string()),
        })
    }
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

    pub(crate) fn resolve_import_index(
        &self,
        importer_idx: usize,
        import_path: &[String],
    ) -> Option<usize> {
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

        // Fallback match by declared `module` path (useful for synthetic in-memory programs)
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
        None
    }
}

pub fn load_program(path: &Path) -> Result<LoadedProgram, Vec<Diagnostic>> {
    let (manifest, root_dir, entry_file) = locate_project_entry(path)?;
    let mut loader = ProgramLoader {
        manifest,
        root_dir,
        entry_prefix: None,
        search_roots: Vec::new(),
        visiting: Vec::new(),
        canon_to_idx: HashMap::new(),
        modules: Vec::new(),
        diagnostics: Vec::new(),
    };

    let src_dir = loader.root_dir.join("src");
    if loader.manifest.is_some() && src_dir.is_dir() {
        loader.search_roots.push(src_dir);
    }
    if let Some(entry_dir) = entry_file.parent()
        && !entry_dir.as_os_str().is_empty()
        && !loader.search_roots.iter().any(|r| same_dir(r, entry_dir))
    {
        loader.search_roots.push(entry_dir.to_path_buf());
    }

    let entry_idx = loader.load_file(&entry_file, None);
    if !loader.diagnostics.is_empty() {
        return Err(loader.diagnostics);
    }

    let entry_module = entry_idx
        .and_then(|idx| loader.modules.get(idx))
        .map(|m| m.path.clone())
        .unwrap_or_default();

    Ok(LoadedProgram {
        manifest: loader.manifest,
        root_dir: loader.root_dir,
        entry_module,
        modules: loader.modules,
    })
}

pub fn check_program(program: &LoadedProgram) -> CheckReport {
    check_loaded_program(program)
}

struct ProgramLoader {
    manifest: Option<Manifest>,
    root_dir: PathBuf,
    entry_prefix: Option<String>,
    search_roots: Vec<PathBuf>,
    visiting: Vec<PathBuf>,
    canon_to_idx: HashMap<PathBuf, usize>,
    modules: Vec<LoadedModule>,
    diagnostics: Vec<Diagnostic>,
}

impl ProgramLoader {
    fn load_file(&mut self, file_path: &Path, import_site: Option<(&str, Span, &str)>) -> Option<usize> {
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

        if self.entry_prefix.is_none() {
            self.entry_prefix = module.path.first().cloned();
        }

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

        self.modules.push(LoadedModule {
            path: module.path.clone(),
            file: display_file.clone(),
            source,
            module,
        });

        self.visiting.push(canon);
        let current_dir = file_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf);

        for imp in imports {
            let import_name = imp.path.join("::");
            if let Some(target_file) = resolve_import_file(
                &imp.path,
                &self.search_roots,
                current_dir.as_deref(),
                self.manifest.as_ref(),
                self.entry_prefix.as_deref(),
            ) {
                self.load_file(&target_file, Some((&display_file, imp.span, &import_name)));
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
                        self.search_roots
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
    if let Some(prefix) = entry_prefix
        && import_path.len() > 1
        && import_path[0] == prefix
        && manifest.is_none_or(|m| m.name != prefix)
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
