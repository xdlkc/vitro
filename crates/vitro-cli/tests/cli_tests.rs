use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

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

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "vitro_cli_{label}_{}_{}_{}",
        std::process::id(),
        seq,
        nanos
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn cli_check_examples_succeeds_human_and_json() {
    let examples = repo_root().join("examples");

    let human = Command::new(vitro_bin())
        .args(["check"])
        .arg(&examples)
        .output()
        .expect("run vitro check");
    assert!(
        human.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&human.stderr)
    );
    let human_out = String::from_utf8_lossy(&human.stdout);
    assert!(human_out.contains("OK: checked 4 file(s), 0 errors, 0 warnings"));

    let json = Command::new(vitro_bin())
        .args(["check", "--json"])
        .arg(&examples)
        .output()
        .expect("run vitro check --json");
    assert!(json.status.success());
    let json_out = String::from_utf8_lossy(&json.stdout);
    assert!(json_out.contains("\"ok\": true"));
    assert!(json_out.contains("\"files_checked\": 4"));
    assert!(json_out.contains("\"error_count\": 0"));
}

#[test]
fn cli_check_invalid_file_exits_1_with_json_diagnostics() {
    let dir = unique_temp_dir("check_bad");
    let tmp = dir.join("bad.vt");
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
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(out.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"ok\": false"));
    assert!(stdout.contains("\"code\": \"E2001\""));
    assert!(stdout.contains("\"kind\": \"add_effect\""));
}

#[test]
fn cli_query_and_impact_output_json() {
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
    assert!(stdout.contains("\"impact\""));

    let impact = Command::new(vitro_bin())
        .args(["query", "--json", "--impact"])
        .arg(&ledger)
        .arg("TransferErr")
        .output()
        .expect("run vitro query --impact --json");
    assert!(impact.status.success());
    let impact_out = String::from_utf8_lossy(&impact.stdout);
    assert!(impact_out.contains("\"symbol\": \"TransferErr\""));
    assert!(impact_out.contains("\"transfer\""));
    assert!(impact_out.contains("\"format_err\""));
}

#[test]
fn cli_run_hello_service_succeeds_human_and_json() {
    let hello = repo_root().join("examples").join("hello_service.vt");

    let human = Command::new(vitro_bin())
        .arg("run")
        .arg(&hello)
        .output()
        .expect("run vitro run");
    assert!(
        human.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&human.stderr)
    );
    let human_out = String::from_utf8_lossy(&human.stdout);
    assert!(human_out.contains("\"service\":\"edge-gateway\""));
    assert!(human_out.contains("[info] service.summary:"));

    let json = Command::new(vitro_bin())
        .args(["run", "--json"])
        .arg(&hello)
        .output()
        .expect("run vitro run --json");
    assert!(json.status.success());
    let json_out = String::from_utf8_lossy(&json.stdout);
    assert!(json_out.contains("\"ok\": true"));
    assert!(json_out.contains("\"module\": \"service::hello\""));
}

#[test]
fn cli_test_and_replay_examples_end_to_end() {
    let examples = repo_root().join("examples");
    let trace_dir = unique_temp_dir("traces");

    let out = Command::new(vitro_bin())
        .args(["test", "--json", "--trace-dir"])
        .arg(&trace_dir)
        .arg(&examples)
        .output()
        .expect("run vitro test --json --trace-dir");
    assert!(
        out.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"ok\": true"));
    assert!(stdout.contains("\"files_tested\": 4"));
    assert!(stdout.contains("\"failed\": 0"));

    // Find a generated trace JSON file and replay it via `vitro replay`
    let trace_file = fs::read_dir(&trace_dir)
        .expect("read trace dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.starts_with("trace_hello_service") && n.ends_with(".json"))
        })
        .expect("trace file for hello_service unit test must exist");

    let replay = Command::new(vitro_bin())
        .args(["replay", "--json"])
        .arg(&trace_file)
        .output()
        .expect("run vitro replay --json");
    assert!(
        replay.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&replay.stderr)
    );
    let replay_out = String::from_utf8_lossy(&replay.stdout);
    assert!(replay_out.contains("\"matched\": true"));

    // Also verify `--source` override
    let hello = examples.join("hello_service.vt");
    let replay_src = Command::new(vitro_bin())
        .args(["replay", "--source"])
        .arg(&hello)
        .arg(&trace_file)
        .output()
        .expect("run vitro replay --source");
    assert!(replay_src.status.success());
    assert!(String::from_utf8_lossy(&replay_src.stdout).contains("Replay [MATCH]"));

    let _ = fs::remove_dir_all(&trace_dir);
}

#[test]
fn cli_build_emits_rust_and_compiles_executable_binary() {
    let hello = repo_root().join("examples").join("hello_service.vt");
    let dir = unique_temp_dir("build");
    let bin_path = dir.join("hello_service_bin");

    let emit = Command::new(vitro_bin())
        .args(["build", "--emit-rust"])
        .arg(&hello)
        .output()
        .expect("run vitro build --emit-rust");
    assert!(emit.status.success());
    let rust_src = String::from_utf8_lossy(&emit.stdout);
    assert!(rust_src.contains("fn main()"));

    let build = Command::new(vitro_bin())
        .args(["build", "-o"])
        .arg(&bin_path)
        .arg(&hello)
        .output()
        .expect("run vitro build -o");
    assert!(
        build.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(bin_path.exists());

    let run_bin = Command::new(&bin_path)
        .output()
        .expect("execute compiled native binary");
    assert!(
        run_bin.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run_bin.stderr)
    );
    let bin_stdout = String::from_utf8_lossy(&run_bin.stdout);
    assert!(bin_stdout.contains("\"service\":\"edge-gateway\""));
    assert!(bin_stdout.contains("\"served\":1"));
    assert!(bin_stdout.contains("\"total_cost\":20"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_fmt_checks_examples_and_formats_files() {
    let examples = repo_root().join("examples");
    let check_examples = Command::new(vitro_bin())
        .args(["fmt", "--check"])
        .arg(&examples)
        .output()
        .expect("run vitro fmt --check examples/");
    assert!(
        check_examples.status.success(),
        "stdout: {}",
        String::from_utf8_lossy(&check_examples.stdout)
    );

    let dir = unique_temp_dir("fmt");
    let file = dir.join("messy.vt");
    fs::write(&file, "module fmt::test\nfn add(a:Int,b:Int)->Int{a+b}\n").unwrap();

    let check_before = Command::new(vitro_bin())
        .args(["fmt", "--check"])
        .arg(&file)
        .output()
        .expect("run fmt --check on messy file");
    assert_eq!(check_before.status.code(), Some(1));

    let fmt_apply = Command::new(vitro_bin())
        .arg("fmt")
        .arg(&file)
        .output()
        .expect("run fmt on messy file");
    assert!(fmt_apply.status.success());

    let check_after = Command::new(vitro_bin())
        .args(["fmt", "--check"])
        .arg(&file)
        .output()
        .expect("run fmt --check after formatting");
    assert!(check_after.status.success());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_edit_applies_add_effect_replace_fn_and_add_variant() {
    let dir = unique_temp_dir("edit");
    let file = dir.join("editable.vt");
    let initial = r#"module app::edit

enum Mode {
  Fast,
  Safe,
}

fn describe(m: Mode) -> String {
  match m {
    Mode::Fast => "fast",
    Mode::Safe => "safe",
  }
}

fn greet(name: String) -> Unit {
  io.println("hi " + name)
}
"#;
    fs::write(&file, initial).unwrap();

    // 1. Dry-run add-effect does not mutate file and returns ok=true
    let dry = Command::new(vitro_bin())
        .args(["edit", "--json", "add-effect", "--dry-run"])
        .arg(&file)
        .args(["greet", "io.write"])
        .output()
        .expect("run edit add-effect --dry-run");
    assert!(dry.status.success());
    let dry_out = String::from_utf8_lossy(&dry.stdout);
    assert!(dry_out.contains("\"ok\": true"));
    assert_eq!(fs::read_to_string(&file).unwrap(), initial);

    // 2. Apply add-effect writes file back and passes check
    let apply_eff = Command::new(vitro_bin())
        .args(["edit", "--json", "add-effect"])
        .arg(&file)
        .args(["greet", "io.write"])
        .output()
        .expect("run edit add-effect");
    assert!(apply_eff.status.success());
    assert!(
        fs::read_to_string(&file)
            .unwrap()
            .contains("effects [io.write]")
    );

    // 3. Apply replace-fn
    let replace = Command::new(vitro_bin())
        .args(["edit", "--json", "replace-fn"])
        .arg(&file)
        .args(["greet", "io.println(\"hello \" + name)"])
        .output()
        .expect("run edit replace-fn");
    assert!(replace.status.success());
    assert!(
        fs::read_to_string(&file)
            .unwrap()
            .contains("io.println(\"hello \" + name)")
    );

    // 4. Apply add-variant triggers E2002 on non-exhaustive match and exits 1
    let add_var = Command::new(vitro_bin())
        .args(["edit", "--json", "add-variant"])
        .arg(&file)
        .args(["Mode", "Turbo"])
        .output()
        .expect("run edit add-variant");
    assert_eq!(add_var.status.code(), Some(1));
    let add_var_out = String::from_utf8_lossy(&add_var.stdout);
    assert!(add_var_out.contains("\"applied\": true"));
    assert!(add_var_out.contains("\"ok\": false"));
    assert!(add_var_out.contains("\"code\": \"E2002\""));

    let _ = fs::remove_dir_all(&dir);
}
