pub mod audit;
pub mod cache;
pub mod checker;
pub mod diagnostic;
pub mod project;
pub mod query;
pub mod types;

pub use audit::{
    AuditCallEdge, AuditEntry, AuditReport, PRIVILEGED_EFFECTS, audit_program_effects,
    is_privileged_effect,
};
pub use cache::{CachedCheckReport, check_program_cached};
pub use diagnostic::{CheckReport, Diagnostic, Fix, Severity};
pub use project::{
    DependencySpec, LoadedModule, LoadedProgram, Lockfile, LockedPackage, Manifest,
    ResolvedDependency, check_program, compute_package_checksum, load_program,
};
pub use query::{ImpactReport, QueryReport, SymbolEntry, query_impact, query_module};

use vitro_syntax::parse_module;

pub fn check_source(file: &str, source: &str) -> Vec<Diagnostic> {
    match parse_module(source) {
        Ok(module) => checker::check_module(file, &module),
        Err(syntax_errors) => syntax_errors
            .into_iter()
            .map(|e| Diagnostic {
                code: "E0001",
                severity: Severity::Error,
                file: file.to_string(),
                span: e.span,
                message: e.message,
                hint: e.hint,
                fix: None,
            })
            .collect(),
    }
}

pub fn check_files<'a>(inputs: impl IntoIterator<Item = (&'a str, &'a str)>) -> CheckReport {
    let mut files_checked = 0usize;
    let mut diagnostics = Vec::new();
    for (file, source) in inputs {
        files_checked += 1;
        diagnostics.extend(check_source(file, source));
    }
    CheckReport {
        files_checked,
        diagnostics,
    }
}
