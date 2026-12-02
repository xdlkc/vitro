use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use vitro_check::{
    DependencySpec, LoadedModule, LoadedProgram, Manifest, ResolvedDependency,
};
use vitro_syntax::{Item, parse_module};

use crate::error::{RuntimeError, RuntimeErrorKind};
use crate::json::{JsonValue, parse_json};
use crate::report::RunReport;
use crate::vm::Program;

pub const BUNDLE_MARKER: &str = "###VITRO_BUNDLE_V1###";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleBuildReport {
    pub output_path: PathBuf,
    pub bundle_bytes: usize,
    pub modules_bundled: usize,
}

pub fn build_bundle_executable(
    program: &LoadedProgram,
    output_path: &Path,
    release: bool,
) -> Result<BundleBuildReport, RuntimeError> {
    if program.modules.is_empty() {
        return Err(RuntimeError::new(
            RuntimeErrorKind::MissingMain,
            "cannot build bundle for empty program",
        ));
    }

    let vm_program = Program::from_loaded_program(program);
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

    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|err| {
            RuntimeError::new(
                RuntimeErrorKind::IoError,
                format!("failed to create directory `{}`: {err}", parent.display()),
            )
        })?;
    }

    let payload_json = serialize_loaded_program(program, release);
    let payload_str = if release {
        payload_json.to_compact_string()
    } else {
        payload_json.to_pretty_string()
    };

    let content = format!(
        "#!/bin/sh\nexec \"${{VITRO_BIN:-$(command -v vitro 2>/dev/null || echo \"$HOME/.vitro/bin/vitro\")}}\" __exec \"$0\" \"$@\"\n{BUNDLE_MARKER}\n{payload_str}\n"
    );

    fs::write(output_path, content.as_bytes()).map_err(|err| {
        RuntimeError::new(
            RuntimeErrorKind::IoError,
            format!("failed to write bundle `{}`: {err}", output_path.display()),
        )
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(output_path)
            .map_err(|err| {
                RuntimeError::new(
                    RuntimeErrorKind::IoError,
                    format!("failed to read permissions for `{}`: {err}", output_path.display()),
                )
            })?
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(output_path, perms).map_err(|err| {
            RuntimeError::new(
                RuntimeErrorKind::IoError,
                format!("failed to set executable permissions on `{}`: {err}", output_path.display()),
            )
        })?;
    }

    Ok(BundleBuildReport {
        output_path: output_path.to_path_buf(),
        bundle_bytes: content.len(),
        modules_bundled: program.modules.len(),
    })
}

pub fn exec_bundle_file(bundle_path: &Path, prog_args: &[String]) -> Result<RunReport, RuntimeError> {
    let raw = fs::read_to_string(bundle_path).map_err(|err| {
        RuntimeError::new(
            RuntimeErrorKind::IoError,
            format!("failed to read bundle `{}`: {err}", bundle_path.display()),
        )
    })?;

    let payload = extract_bundle_payload(&raw).ok_or_else(|| {
        RuntimeError::new(
            RuntimeErrorKind::ParseError,
            format!(
                "invalid Vitro bundle `{}`: missing `{BUNDLE_MARKER}` marker",
                bundle_path.display()
            ),
        )
    })?;

    let json = parse_json(payload)?;
    let loaded = deserialize_loaded_program(&json)?;
    crate::run_program_main_with_args(&loaded, Some(prog_args.to_vec()))
}

fn extract_bundle_payload(raw: &str) -> Option<&str> {
    let marker_pos = raw.find(BUNDLE_MARKER)?;
    let after_marker = &raw[marker_pos + BUNDLE_MARKER.len()..];
    if let Some(rest) = after_marker.strip_prefix('\n') {
        Some(rest)
    } else if let Some(rest) = after_marker.strip_prefix("\r\n") {
        Some(rest)
    } else {
        None
    }
}

fn serialize_loaded_program(program: &LoadedProgram, release: bool) -> JsonValue {
    let mut root = BTreeMap::new();
    root.insert(
        "format".into(),
        JsonValue::String("vitro-bundle-v1".to_string()),
    );
    root.insert("release".into(), JsonValue::Bool(release));
    root.insert(
        "root_dir".into(),
        JsonValue::String(program.root_dir.to_string_lossy().into_owned()),
    );
    root.insert(
        "entry_module".into(),
        JsonValue::Array(
            program
                .entry_module
                .iter()
                .cloned()
                .map(JsonValue::String)
                .collect(),
        ),
    );

    let manifest_json = match &program.manifest {
        Some(m) => {
            let mut mobj = BTreeMap::new();
            mobj.insert("name".into(), JsonValue::String(m.name.clone()));
            mobj.insert("version".into(), JsonValue::String(m.version.clone()));
            mobj.insert("entry".into(), JsonValue::String(m.entry.clone()));
            let mut deps_obj = BTreeMap::new();
            for (k, spec) in &m.dependencies {
                deps_obj.insert(k.clone(), JsonValue::String(spec.path.clone()));
            }
            mobj.insert("dependencies".into(), JsonValue::Object(deps_obj));
            JsonValue::Object(mobj)
        }
        None => JsonValue::Null,
    };
    root.insert("manifest".into(), manifest_json);

    let deps_json = program
        .dependencies
        .iter()
        .map(|dep| {
            let mut dobj = BTreeMap::new();
            dobj.insert("name".into(), JsonValue::String(dep.name.clone()));
            dobj.insert("version".into(), JsonValue::String(dep.version.clone()));
            dobj.insert(
                "root_dir".into(),
                JsonValue::String(dep.root_dir.to_string_lossy().into_owned()),
            );
            dobj.insert(
                "modules".into(),
                JsonValue::Array(
                    dep.modules
                        .iter()
                        .map(|mp| {
                            JsonValue::Array(mp.iter().cloned().map(JsonValue::String).collect())
                        })
                        .collect(),
                ),
            );
            JsonValue::Object(dobj)
        })
        .collect();
    root.insert("dependencies".into(), JsonValue::Array(deps_json));

    let modules_json = program
        .modules
        .iter()
        .enumerate()
        .map(|(idx, lm)| {
            let mut mobj = BTreeMap::new();
            mobj.insert(
                "path".into(),
                JsonValue::Array(lm.path.iter().cloned().map(JsonValue::String).collect()),
            );
            mobj.insert("file".into(), JsonValue::String(lm.file.clone()));
            mobj.insert("source".into(), JsonValue::String(lm.source.clone()));

            let mut resolved_edges: BTreeMap<Vec<String>, usize> = program
                .import_edges
                .get(idx)
                .cloned()
                .unwrap_or_default();
            for item in &lm.module.items {
                if let Item::Import(imp) = item
                    && !resolved_edges.contains_key(&imp.path)
                    && let Some(target_idx) = program.resolve_import_index(idx, &imp.path)
                {
                    resolved_edges.insert(imp.path.clone(), target_idx);
                }
            }

            let imports_json = resolved_edges
                .into_iter()
                .map(|(imp_path, target_idx)| {
                    let mut iobj = BTreeMap::new();
                    iobj.insert(
                        "path".into(),
                        JsonValue::Array(imp_path.into_iter().map(JsonValue::String).collect()),
                    );
                    iobj.insert("target_idx".into(), JsonValue::Int(target_idx as i64));
                    JsonValue::Object(iobj)
                })
                .collect();
            mobj.insert("imports".into(), JsonValue::Array(imports_json));

            JsonValue::Object(mobj)
        })
        .collect();
    root.insert("modules".into(), JsonValue::Array(modules_json));

    JsonValue::Object(root)
}

fn deserialize_loaded_program(json: &JsonValue) -> Result<LoadedProgram, RuntimeError> {
    let format = json
        .get("format")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| {
            RuntimeError::new(RuntimeErrorKind::ParseError, "missing bundle `format` field")
        })?;
    if format != "vitro-bundle-v1" {
        return Err(RuntimeError::new(
            RuntimeErrorKind::ParseError,
            format!("unsupported bundle format `{format}`"),
        ));
    }

    let root_dir = json
        .get("root_dir")
        .and_then(JsonValue::as_str)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    let entry_module = parse_string_array(
        json.get("entry_module").ok_or_else(|| {
            RuntimeError::new(RuntimeErrorKind::ParseError, "missing bundle `entry_module`")
        })?,
        "entry_module",
    )?;

    let manifest = match json.get("manifest") {
        Some(JsonValue::Null) | None => None,
        Some(mval) => {
            let name = mval
                .get("name")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::ParseError, "missing bundle manifest `name`")
                })?
                .to_string();
            let version = mval
                .get("version")
                .and_then(JsonValue::as_str)
                .unwrap_or("0.0.1")
                .to_string();
            let entry = mval
                .get("entry")
                .and_then(JsonValue::as_str)
                .unwrap_or("src/main.vt")
                .to_string();
            let mut dependencies = BTreeMap::new();
            if let Some(deps_obj) = mval.get("dependencies").and_then(JsonValue::as_object) {
                for (dep_name, dep_val) in deps_obj {
                    let dep_path = dep_val.as_str().ok_or_else(|| {
                        RuntimeError::new(
                            RuntimeErrorKind::ParseError,
                            format!("invalid dependency path for `{dep_name}` in bundle"),
                        )
                    })?;
                    dependencies.insert(
                        dep_name.clone(),
                        DependencySpec {
                            path: dep_path.to_string(),
                        },
                    );
                }
            }
            Some(Manifest {
                name,
                version,
                entry,
                dependencies,
            })
        }
    };

    let mut dependencies = Vec::new();
    if let Some(deps_arr) = json.get("dependencies").and_then(JsonValue::as_array) {
        for dep_val in deps_arr {
            let name = dep_val
                .get("name")
                .and_then(JsonValue::as_str)
                .ok_or_else(|| {
                    RuntimeError::new(RuntimeErrorKind::ParseError, "missing dependency `name` in bundle")
                })?
                .to_string();
            let version = dep_val
                .get("version")
                .and_then(JsonValue::as_str)
                .unwrap_or("0.0.1")
                .to_string();
            let dep_root = dep_val
                .get("root_dir")
                .and_then(JsonValue::as_str)
                .map(PathBuf::from)
                .unwrap_or_default();
            let mut dep_mods = Vec::new();
            if let Some(mods_arr) = dep_val.get("modules").and_then(JsonValue::as_array) {
                for mp in mods_arr {
                    dep_mods.push(parse_string_array(mp, "dependency.modules")?);
                }
            }
            dependencies.push(ResolvedDependency {
                name,
                version,
                root_dir: dep_root,
                modules: dep_mods,
            });
        }
    }

    let modules_arr = json
        .get("modules")
        .and_then(JsonValue::as_array)
        .ok_or_else(|| {
            RuntimeError::new(RuntimeErrorKind::ParseError, "missing bundle `modules` array")
        })?;

    let mut modules = Vec::with_capacity(modules_arr.len());
    let mut import_edges = Vec::with_capacity(modules_arr.len());

    for mod_val in modules_arr {
        let path = parse_string_array(
            mod_val.get("path").ok_or_else(|| {
                RuntimeError::new(RuntimeErrorKind::ParseError, "missing module `path` in bundle")
            })?,
            "module.path",
        )?;
        let file = mod_val
            .get("file")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                RuntimeError::new(RuntimeErrorKind::ParseError, "missing module `file` in bundle")
            })?
            .to_string();
        let source = mod_val
            .get("source")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| {
                RuntimeError::new(RuntimeErrorKind::ParseError, "missing module `source` in bundle")
            })?
            .to_string();

        let parsed = parse_module(&source).map_err(|errs| {
            let msgs: Vec<String> = errs.into_iter().map(|e| e.message).collect();
            RuntimeError::new(
                RuntimeErrorKind::ParseError,
                format!("failed to parse bundled module `{file}`: {}", msgs.join("; ")),
            )
        })?;

        let mut edges = BTreeMap::new();
        if let Some(imports_arr) = mod_val.get("imports").and_then(JsonValue::as_array) {
            for imp_val in imports_arr {
                let imp_path = parse_string_array(
                    imp_val.get("path").ok_or_else(|| {
                        RuntimeError::new(RuntimeErrorKind::ParseError, "missing import `path`")
                    })?,
                    "import.path",
                )?;
                let target_idx = imp_val
                    .get("target_idx")
                    .and_then(JsonValue::as_i64)
                    .ok_or_else(|| {
                        RuntimeError::new(
                            RuntimeErrorKind::ParseError,
                            "missing import `target_idx`",
                        )
                    })?;
                if target_idx < 0 || (target_idx as usize) >= modules_arr.len() {
                    return Err(RuntimeError::new(
                        RuntimeErrorKind::ParseError,
                        format!("invalid import `target_idx` {target_idx} in bundle"),
                    ));
                }
                edges.insert(imp_path, target_idx as usize);
            }
        }

        modules.push(LoadedModule {
            path,
            file,
            source,
            module: parsed,
        });
        import_edges.push(edges);
    }

    Ok(LoadedProgram {
        manifest,
        root_dir,
        entry_module,
        modules,
        dependencies,
        import_edges,
    })
}

fn parse_string_array(val: &JsonValue, field: &str) -> Result<Vec<String>, RuntimeError> {
    let arr = val.as_array().ok_or_else(|| {
        RuntimeError::new(
            RuntimeErrorKind::ParseError,
            format!("expected string array for `{field}` in bundle"),
        )
    })?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item.as_str().ok_or_else(|| {
            RuntimeError::new(
                RuntimeErrorKind::ParseError,
                format!("expected string element in `{field}` in bundle"),
            )
        })?;
        out.push(s.to_string());
    }
    Ok(out)
}
