use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn vitro_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_vitro"))
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn cli_check_examples_succeeds_human_and_json() {
    let examples = repo_root().join("examples");

    let human = Command::new(vitro_bin())
        .args(["check"])
        .arg(&examples)
        .output()
        .expect("run vitro check");
    assert!(human.status.success(), "stderr: {}", String::from_utf8_lossy(&human.stderr));
    let human_out = String::from_utf8_lossy(&human.stdout);
    assert!(human_out.contains("OK: checked 3 file(s), 0 errors, 0 warnings"));

    let json = Command::new(vitro_bin())
        .args(["check", "--json"])
        .arg(&examples)
        .output()
        .expect("run vitro check --json");
    assert!(json.status.success());
    let json_out = String::from_utf8_lossy(&json.stdout);
    assert!(json_out.contains("\"ok\": true"));
    assert!(json_out.contains("\"files_checked\": 3"));
    assert!(json_out.contains("\"error_count\": 0"));
}

#[test]
fn cli_check_invalid_file_exits_1_with_json_diagnostics() {
    let mut tmp = std::env::temp_dir();
    tmp.push(format!("vitro_cli_test_{}.vt", std::process::id()));
    let bad_src = r#"
module bad::demo
capability net {
  fn fetch(url: String) -> String effects [net.read]
}
fn run(u: String) -> String {
  net.fetch(u)
}
"#;
    fs::write(&tmp, bad_src).expect("write temp .vt file");

    let out = Command::new(vitro_bin())
        .args(["check", "--json"])
        .arg(&tmp)
        .output()
        .expect("run vitro check --json on invalid file");
    let _ = fs::remove_file(&tmp);

    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"ok\": false"));
    assert!(stdout.contains("\"code\": \"E2001\""));
    assert!(stdout.contains("\"kind\": \"add_effect\""));
}

#[test]
fn cli_query_ledger_transfer_outputs_json() {
    let ledger = repo_root().join("examples").join("ledger.vt");
    let out = Command::new(vitro_bin())
        .args(["query", "--json"])
        .arg(&ledger)
        .arg("transfer")
        .output()
        .expect("run vitro query --json");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"module\": \"ledger::transfer\""));
    assert!(stdout.contains("\"name\": \"transfer\""));
    assert!(stdout.contains("\"db.write\""));
}
