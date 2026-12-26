use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
fn cli_help_lists_all_nine_subcommands() {
    let out = Command::new(vitro_bin())
        .arg("--help")
        .output()
        .expect("run vitro --help");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    for cmd in [
        "check", "query", "run", "test", "replay", "build", "fmt", "edit", "new", "lsp", "debug",
    ] {
        assert!(stdout.contains(cmd), "help missing subcommand `{cmd}`");
    }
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
    assert!(
        human_out.contains("OK: checked 14 file(s), 0 errors, 0 warnings"),
        "unexpected human output: {human_out}"
    );

    let json = Command::new(vitro_bin())
        .args(["check", "--json"])
        .arg(&examples)
        .output()
        .expect("run vitro check --json");
    assert!(json.status.success());
    let json_out = String::from_utf8_lossy(&json.stdout);
    assert!(json_out.contains("\"ok\": true"));
    assert!(json_out.contains("\"files_checked\": 14"));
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
    assert!(stdout.contains("\"files_tested\": 11"));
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
        .env("VITRO_BIN", vitro_bin())
        .output()
        .expect("execute compiled bundle binary");
    assert!(
        run_bin.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run_bin.stderr)
    );
    let bin_stdout = String::from_utf8_lossy(&run_bin.stdout);
    assert!(bin_stdout.contains("\"service\":\"edge-gateway\""));
    assert!(bin_stdout.contains("\"served\":1"));
    assert!(bin_stdout.contains("\"total_cost\":20"));

    let native_bin_path = dir.join("hello_service_native_bin");
    let build_native = Command::new(vitro_bin())
        .args(["build", "--backend", "native", "-o"])
        .arg(&native_bin_path)
        .arg(&hello)
        .output()
        .expect("run vitro build --backend native -o");
    assert!(
        build_native.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build_native.stderr)
    );
    let run_native = Command::new(&native_bin_path)
        .output()
        .expect("execute compiled native binary");
    assert!(run_native.status.success());
    let native_stdout = String::from_utf8_lossy(&run_native.stdout);
    assert!(native_stdout.contains("\"service\":\"edge-gateway\""));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_fmt_checks_examples_and_preserves_comments() {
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
    let messy = r#"// leading comment
module fmt::test

// function comment
fn add(a:Int,b:Int)->Int{
  // inside body
  a+b
}
"#;
    fs::write(&file, messy).unwrap();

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

    let formatted = fs::read_to_string(&file).unwrap();
    assert!(formatted.contains("// leading comment"));
    assert!(formatted.contains("// function comment"));
    assert!(formatted.contains("// inside body"));

    let check_after = Command::new(vitro_bin())
        .args(["fmt", "--check"])
        .arg(&file)
        .output()
        .expect("run fmt --check after formatting");
    assert!(check_after.status.success());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_edit_applies_add_effect_replace_fn_and_add_variant_preserving_comments() {
    let dir = unique_temp_dir("edit");
    let file = dir.join("editable.vt");
    let initial = r#"module app::edit

// Execution mode enum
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

// Greet user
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

    // 2. Apply add-effect writes file back, preserves comments, and passes check
    let apply_eff = Command::new(vitro_bin())
        .args(["edit", "--json", "add-effect"])
        .arg(&file)
        .args(["greet", "io.write"])
        .output()
        .expect("run edit add-effect");
    assert!(apply_eff.status.success());
    let after_eff = fs::read_to_string(&file).unwrap();
    assert!(after_eff.contains("effects [io.write]"));
    assert!(after_eff.contains("// Execution mode enum"));
    assert!(after_eff.contains("// Greet user"));

    // 3. Apply replace-fn
    let replace = Command::new(vitro_bin())
        .args(["edit", "--json", "replace-fn"])
        .arg(&file)
        .args(["greet", "io.println(\"hello \" + name)"])
        .output()
        .expect("run edit replace-fn");
    assert!(replace.status.success());
    let after_replace = fs::read_to_string(&file).unwrap();
    assert!(after_replace.contains("io.println(\"hello \" + name)"));
    assert!(after_replace.contains("// Greet user"));

    // 4. Apply add-variant triggers E2002 on non-exhaustive match, omits formatted_source, and exits 0 unless --strict-exit
    let add_var = Command::new(vitro_bin())
        .args(["edit", "--json", "add-variant"])
        .arg(&file)
        .args(["Mode", "Turbo"])
        .output()
        .expect("run edit add-variant");
    assert!(
        add_var.status.success(),
        "default applied edit should exit 0 even with remaining E2002: {}",
        String::from_utf8_lossy(&add_var.stderr)
    );
    let add_var_out = String::from_utf8_lossy(&add_var.stdout);
    assert!(add_var_out.contains("\"applied\": true"));
    assert!(add_var_out.contains("\"ok\": false"));
    assert!(add_var_out.contains("\"code\": \"E2002\""));
    assert!(!add_var_out.contains("\"formatted_source\""));
    assert!(
        fs::read_to_string(&file)
            .unwrap()
            .contains("// Execution mode enum")
    );

    // 5. Verify --include-source includes formatted_source and --strict-exit exits 1 when ok=false
    let strict_dry = Command::new(vitro_bin())
        .args([
            "edit",
            "--json",
            "--include-source",
            "--strict-exit",
            "--dry-run",
            "add-variant",
        ])
        .arg(&file)
        .args(["Mode", "Ultra"])
        .output()
        .expect("run edit add-variant --strict-exit --include-source");
    assert_eq!(strict_dry.status.code(), Some(1));
    let strict_out = String::from_utf8_lossy(&strict_dry.stdout);
    assert!(strict_out.contains("\"applied\": true"));
    assert!(strict_out.contains("\"ok\": false"));
    assert!(strict_out.contains("\"formatted_source\":"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_edit_batch_and_compact_json() {
    let dir = unique_temp_dir("edit_batch");
    let file = dir.join("order.vt");
    let ops_file = dir.join("ops.json");
    let initial = r#"module app::order

// Order lifecycle
enum OrderState {
  Pending,
  Paid,
}

fn state_code(s: OrderState) -> String {
  match s {
    OrderState::Pending => "PENDING",
    OrderState::Paid => "PAID",
  }
}

// Audit helper
fn log_refund(id: Int) -> Unit {
  io.println("refund " + to_string(id))
}
"#;
    fs::write(&file, initial).unwrap();

    // 1. Inline --ops batch applies 3 edits in one call, omits formatted_source, preserves comments, passes check
    let inline_ops = r#"[
      {"op": "add-variant", "target": "OrderState", "value": "Refunded"},
      {"op": "add-effect", "target": "log_refund", "value": "io.write"},
      {"op": "replace-fn", "target": "state_code", "value": "{\n  match s {\n    OrderState::Pending => \"PENDING\",\n    OrderState::Paid => \"PAID\",\n    OrderState::Refunded => \"REFUNDED\",\n  }\n}"}
    ]"#;
    let batch_ok = Command::new(vitro_bin())
        .args(["edit", "--json", "batch"])
        .arg(&file)
        .args(["--ops", inline_ops])
        .output()
        .expect("run edit batch");
    assert!(
        batch_ok.status.success(),
        "stderr: {}\nstdout: {}",
        String::from_utf8_lossy(&batch_ok.stderr),
        String::from_utf8_lossy(&batch_ok.stdout)
    );
    let batch_out = String::from_utf8_lossy(&batch_ok.stdout);
    assert!(batch_out.contains("\"ok\": true"), "out: {batch_out}");
    assert!(batch_out.contains("\"applied\": true"), "out: {batch_out}");
    assert!(
        batch_out.contains("\"operation\": \"batch(3)\""),
        "out: {batch_out}"
    );
    assert!(!batch_out.contains("\"formatted_source\""));

    let updated = fs::read_to_string(&file).unwrap();
    assert!(updated.contains("Refunded"));
    assert!(updated.contains("effects [io.write]"));
    assert!(updated.contains("OrderState::Refunded => \"REFUNDED\""));
    assert!(updated.contains("// Order lifecycle"));
    assert!(updated.contains("// Audit helper"));

    let chk = Command::new(vitro_bin())
        .args(["check", "--json"])
        .arg(&file)
        .output()
        .expect("run vitro check");
    assert!(chk.status.success());

    // 2. Atomic rollback when step 2 fails (file must remain unchanged on disk)
    fs::write(
        &ops_file,
        r#"[
          {"op": "add-variant", "target": "OrderState", "value": "Disputed"},
          {"op": "replace-fn", "target": "missing_fn", "value": "{ 1 }"}
        ]"#,
    )
    .unwrap();
    let batch_fail = Command::new(vitro_bin())
        .args(["edit", "--json", "--include-source", "batch"])
        .arg(&file)
        .arg("--ops-file")
        .arg(&ops_file)
        .output()
        .expect("run failing edit batch");
    assert_eq!(batch_fail.status.code(), Some(1));
    let fail_out = String::from_utf8_lossy(&batch_fail.stdout);
    assert!(fail_out.contains("\"applied\": false"));
    assert!(fail_out.contains("\"formatted_source\": null"));
    assert!(fail_out.contains("step 2/2"));
    assert_eq!(fs::read_to_string(&file).unwrap(), updated);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_new_scaffolds_formatted_runnable_and_buildable_project() {
    let base = unique_temp_dir("new_proj");
    let proj = base.join("my-demo");
    let bin_path = base.join("my_demo_bin");

    let scaffold = Command::new(vitro_bin())
        .arg("new")
        .arg(&proj)
        .output()
        .expect("run vitro new");
    assert!(
        scaffold.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&scaffold.stderr)
    );
    assert!(proj.join("vitro.toml").is_file());
    assert!(proj.join("src/models.vt").is_file());
    assert!(proj.join("src/main.vt").is_file());
    assert!(
        fs::read_to_string(proj.join("vitro.toml"))
            .unwrap()
            .contains("name = \"my_demo\"")
    );

    // Re-running on existing project fails cleanly
    let dup = Command::new(vitro_bin())
        .arg("new")
        .arg(&proj)
        .output()
        .expect("run vitro new on existing project");
    assert_eq!(dup.status.code(), Some(1));

    // fmt --check passes on scaffolded files
    let fmt_check = Command::new(vitro_bin())
        .args(["fmt", "--check"])
        .arg(&proj)
        .output()
        .expect("run fmt --check on scaffolded project");
    assert!(
        fmt_check.status.success(),
        "stdout: {}",
        String::from_utf8_lossy(&fmt_check.stdout)
    );

    // check, test, run, and build all succeed
    let check = Command::new(vitro_bin())
        .args(["check", "--json"])
        .arg(&proj)
        .output()
        .expect("check scaffolded project");
    assert!(check.status.success());
    assert!(String::from_utf8_lossy(&check.stdout).contains("\"files_checked\": 2"));

    let test = Command::new(vitro_bin())
        .arg("test")
        .arg(&proj)
        .output()
        .expect("test scaffolded project");
    assert!(test.status.success());

    let run = Command::new(vitro_bin())
        .arg("run")
        .arg(&proj)
        .output()
        .expect("run scaffolded project");
    assert!(run.status.success());
    assert!(String::from_utf8_lossy(&run.stdout).contains("Hello, world (#1)!"));

    let build = Command::new(vitro_bin())
        .args(["build", "-o"])
        .arg(&bin_path)
        .arg(&proj)
        .output()
        .expect("build scaffolded project");
    assert!(
        build.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let bin_out = Command::new(&bin_path)
        .env("VITRO_BIN", vitro_bin())
        .output()
        .expect("execute scaffolded binary");
    assert!(bin_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&bin_out.stdout).trim(),
        "Hello, world (#1)!"
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn cli_task_hub_multifile_project_check_query_test_replay_run_and_build() {
    let task_hub = repo_root().join("examples").join("task_hub");
    let manifest = task_hub.join("vitro.toml");
    let trace_dir = unique_temp_dir("task_hub_traces");
    let bin_dir = unique_temp_dir("task_hub_bin");
    let bin_path = bin_dir.join("task_hub");

    // 1. Check via directory and via vitro.toml
    let check_dir = Command::new(vitro_bin())
        .args(["check", "--json"])
        .arg(&task_hub)
        .output()
        .expect("check task_hub dir");
    assert!(check_dir.status.success());
    let check_json = String::from_utf8_lossy(&check_dir.stdout);
    assert!(check_json.contains("\"ok\": true"));
    assert!(check_json.contains("\"files_checked\": 4"));

    let check_toml = Command::new(vitro_bin())
        .arg("check")
        .arg(&manifest)
        .output()
        .expect("check task_hub/vitro.toml");
    assert!(check_toml.status.success());
    assert!(
        String::from_utf8_lossy(&check_toml.stdout)
            .contains("OK: checked 4 file(s), 0 errors, 0 warnings")
    );

    // 2. Query & impact across multi-file project
    let query_page = Command::new(vitro_bin())
        .args(["query", "--json"])
        .arg(&task_hub)
        .arg("Page")
        .output()
        .expect("query Page in task_hub");
    assert!(query_page.status.success());
    let query_out = String::from_utf8_lossy(&query_page.stdout);
    assert!(query_out.contains("\"name\": \"Page\""));
    assert!(query_out.contains("struct Page<T>"));

    let query_impact = Command::new(vitro_bin())
        .args(["query", "--json", "--impact"])
        .arg(&task_hub)
        .arg("Task")
        .output()
        .expect("query --impact Task in task_hub");
    assert!(query_impact.status.success());
    assert!(String::from_utf8_lossy(&query_impact.stdout).contains("\"symbol\": \"Task\""));

    // 3. Run in VM
    let run = Command::new(vitro_bin())
        .args(["run", "--json"])
        .arg(&task_hub)
        .output()
        .expect("run task_hub");
    assert!(
        run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let run_out = String::from_utf8_lossy(&run.stdout);
    assert!(run_out.contains("\"ok\": true"));
    assert!(run_out.contains("\\\"project\\\":\\\"task_hub\\\""));

    // 4. Test + trace generation + multi-file replay
    let test = Command::new(vitro_bin())
        .args(["test", "--json", "--trace-dir"])
        .arg(&trace_dir)
        .arg(&task_hub)
        .output()
        .expect("test task_hub");
    assert!(
        test.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&test.stdout),
        String::from_utf8_lossy(&test.stderr)
    );
    let test_out = String::from_utf8_lossy(&test.stdout);
    assert!(test_out.contains("\"ok\": true"));
    assert!(test_out.contains("\"passed\": 7"));
    assert!(test_out.contains("\"failed\": 0"));

    let trace_file = fs::read_dir(&trace_dir)
        .expect("read task_hub trace dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.contains("task_hub") && n.ends_with(".json"))
        })
        .expect("task_hub trace file must exist");

    let replay = Command::new(vitro_bin())
        .args(["replay", "--json", "--source"])
        .arg(&task_hub)
        .arg(&trace_file)
        .output()
        .expect("replay task_hub trace");
    assert!(
        replay.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&replay.stderr)
    );
    assert!(String::from_utf8_lossy(&replay.stdout).contains("\"matched\": true"));

    // 5. Build native binary + emit Rust + execute binary
    let emit = Command::new(vitro_bin())
        .args(["build", "--emit-rust"])
        .arg(&task_hub)
        .output()
        .expect("emit-rust task_hub");
    assert!(emit.status.success());
    assert!(String::from_utf8_lossy(&emit.stdout).contains("__vt_mod_"));

    let build = Command::new(vitro_bin())
        .args(["build", "-o"])
        .arg(&bin_path)
        .arg(&task_hub)
        .output()
        .expect("build task_hub binary");
    assert!(
        build.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let bin_out = Command::new(&bin_path)
        .env("VITRO_BIN", vitro_bin())
        .output()
        .expect("execute task_hub binary");
    assert!(
        bin_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&bin_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&bin_out.stdout);
    assert!(stdout.contains("\"project\":\"task_hub\""));
    assert!(stdout.contains("\"total\":2"));
    assert!(stdout.contains("#1 Design multi-file modules [done]"));
    assert!(stdout.contains("#3 Ship native CLI [in_progress]"));

    let _ = fs::remove_dir_all(&trace_dir);
    let _ = fs::remove_dir_all(&bin_dir);
}

#[test]
fn cli_generics_closures_json_sha256_and_http_serve_e2e() {
    let dir = unique_temp_dir("v2_features");
    let feature_file = dir.join("pipeline.vt");
    let server_file = dir.join("server.vt");
    let feature_bin = dir.join("pipeline_bin");
    let server_bin = dir.join("server_bin");

    let feature_src = r#"module demo::pipeline

struct Boxed<T> {
  item: T,
}

fn transform<T>(b: Boxed<T>, f: Fn(T) -> T) -> T {
  f(b.item)
}

fn main() -> Result<Unit, String> effects [io.write] {
  let b = Boxed { item: 20 }
  let val = transform(b, |n| n + 1)
  let nums = [1, 2, 3, 4].map(|x| x * 2).filter(|x| x >= 6)
  let sum = nums.fold(0, |acc, x| acc + x)
  let raw = "{\"service\":\"task_hub\",\"count\":3}"
  let obj = json.parse_object(raw)?
  let svc = match obj["service"] {
    Some(s) => s,
    None => "none",
  }
  let digest = hash.sha256("abc")
  io.println(svc + ":" + to_string(val + sum) + ":" + digest)
  Ok(())
}
"#;
    fs::write(&feature_file, feature_src).unwrap();

    let check = Command::new(vitro_bin())
        .arg("check")
        .arg(&feature_file)
        .output()
        .expect("check v2 feature file");
    assert!(
        check.status.success(),
        "stdout: {}",
        String::from_utf8_lossy(&check.stdout)
    );

    let run = Command::new(vitro_bin())
        .arg("run")
        .arg(&feature_file)
        .output()
        .expect("run v2 feature file");
    assert!(run.status.success());
    let expected_line = "task_hub:35:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    assert!(String::from_utf8_lossy(&run.stdout).contains(expected_line));

    let build = Command::new(vitro_bin())
        .args(["build", "-o"])
        .arg(&feature_bin)
        .arg(&feature_file)
        .output()
        .expect("build v2 feature binary");
    assert!(
        build.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let bin_out = Command::new(&feature_bin)
        .env("VITRO_BIN", vitro_bin())
        .output()
        .expect("execute v2 feature binary");
    assert!(bin_out.status.success());
    assert_eq!(String::from_utf8_lossy(&bin_out.stdout).trim(), expected_line);

    // Live http.serve native binary test via CLI
    let probe = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let port = probe.local_addr().expect("local addr").port();
    drop(probe);

    let server_src = format!(
        r#"module demo::http_cli

fn main() -> Result<Unit, String> effects [net.http, io.write] {{
  let prefix = "cli:"
  let handled = http.serve({port}, 2, |method, path| prefix + method + " " + path)?
  io.println("served=" + to_string(handled))
  Ok(())
}}
"#
    );
    fs::write(&server_file, server_src).unwrap();

    let build_srv = Command::new(vitro_bin())
        .args(["build", "-o"])
        .arg(&server_bin)
        .arg(&server_file)
        .output()
        .expect("build http.serve binary");
    assert!(
        build_srv.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build_srv.stderr)
    );

    let child = Command::new(&server_bin)
        .env("VITRO_BIN", vitro_bin())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn http.serve binary");

    let handle = thread::spawn(move || {
        let mut responses = Vec::new();
        for path in ["/ping", "/tasks"] {
            let mut got = None;
            for _ in 0..250 {
                if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
                    let req = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
                    stream.write_all(req.as_bytes()).expect("write request");
                    let mut buf = String::new();
                    stream.read_to_string(&mut buf).expect("read response");
                    got = Some(buf);
                    break;
                }
                thread::sleep(Duration::from_millis(20));
            }
            responses.push(got.expect("failed to connect to http.serve binary"));
        }
        responses
    });

    let resps = handle.join().expect("client thread");
    let srv_out = child.wait_with_output().expect("wait server process");
    assert!(
        srv_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&srv_out.stderr)
    );
    assert!(resps[0].ends_with("cli:GET /ping"), "resp0: {}", resps[0]);
    assert!(resps[1].ends_with("cli:GET /tasks"), "resp1: {}", resps[1]);
    assert_eq!(String::from_utf8_lossy(&srv_out.stdout).trim(), "served=2");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_version_and_help_cover_cargo_parity_subcommands() {
    let ver = Command::new(vitro_bin())
        .arg("--version")
        .output()
        .expect("run vitro --version");
    assert!(ver.status.success());
    assert_eq!(String::from_utf8_lossy(&ver.stdout).trim(), "vitro 0.0.1");

    let help = Command::new(vitro_bin())
        .arg("--help")
        .output()
        .expect("run vitro --help");
    assert!(help.status.success());
    let stdout = String::from_utf8_lossy(&help.stdout);
    for cmd in [
        "new", "init", "add", "remove", "check", "build", "run", "test", "replay", "fmt", "query",
        "edit", "doc", "tree", "metadata", "clean", "install", "uninstall",
    ] {
        assert!(stdout.contains(cmd), "help missing subcommand `{cmd}`");
    }
    assert!(
        !stdout.contains("__exec"),
        "hidden `__exec` must not appear in --help"
    );
}

#[test]
fn cli_new_init_add_remove_tree_metadata_doc_and_clean_e2e() {
    let base = unique_temp_dir("cargo_parity");
    let lib_dir = base.join("shared_math");
    let app_dir = base.join("my_service");
    let bad_dep = base.join("not_a_pkg");
    fs::create_dir_all(&bad_dep).unwrap();

    // 1. `vitro new` scaffolds vitro.toml (0.0.1) + .gitignore + src/{models,main}.vt
    let new_lib = Command::new(vitro_bin())
        .arg("new")
        .arg(&lib_dir)
        .output()
        .expect("run vitro new shared_math");
    assert!(
        new_lib.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&new_lib.stderr)
    );
    let lib_toml = fs::read_to_string(lib_dir.join("vitro.toml")).unwrap();
    assert!(lib_toml.contains("version = \"0.0.1\""));
    assert!(lib_dir.join(".gitignore").is_file());
    fs::write(
        lib_dir.join("vitro.toml"),
        "[package]\nname = \"shared_math\"\nversion = \"0.0.1\"\nentry = \"src/lib.vt\"\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src/lib.vt"),
        r#"module shared_math

// Adds a fixed offset to an integer.
pub fn boost(x: Int) -> Int
  requires x >= 0
  ensures |r| r > x
{
  x + 10
}
"#,
    )
    .unwrap();

    // 2. `vitro init` in existing directory preserves existing src/main.vt
    fs::create_dir_all(app_dir.join("src")).unwrap();
    let custom_main = r#"module main

import shared_math

// Entrypoint of my_service.
pub fn greet_args(args: List<String>) -> String
  requires args.len() >= 0
{
  if args.len() > 0 {
    "arg=" + args[0]
  } else {
    "no-args"
  }
}

fn main() -> Int effects [env.read, io.write] {
  let args = env.args()
  io.println(greet_args(args))
  shared_math::boost(args.len())
}

test "greet_args works" {
  assert(greet_args(["hi"]) == "arg=hi", "forwards first arg")
}
"#;
    fs::write(app_dir.join("src/main.vt"), custom_main).unwrap();

    let init_app = Command::new(vitro_bin())
        .arg("init")
        .current_dir(&app_dir)
        .output()
        .expect("run vitro init in cwd");
    assert!(
        init_app.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&init_app.stderr)
    );
    let app_toml = fs::read_to_string(app_dir.join("vitro.toml")).unwrap();
    assert!(app_toml.contains("name = \"my_service\""));
    assert!(app_toml.contains("version = \"0.0.1\""));
    assert!(app_dir.join(".gitignore").is_file());
    assert_eq!(
        fs::read_to_string(app_dir.join("src/main.vt")).unwrap(),
        custom_main
    );

    // 3. `vitro add` rejects dir without vitro.toml, then succeeds with valid dep and creates vitro.lock
    let add_bad = Command::new(vitro_bin())
        .args(["add", "not_a_pkg", "--path", "../not_a_pkg"])
        .current_dir(&app_dir)
        .output()
        .expect("run vitro add on invalid dir");
    assert!(!add_bad.status.success());

    let add_ok = Command::new(vitro_bin())
        .args(["add", "shared_math", "--path", "../shared_math"])
        .current_dir(&app_dir)
        .output()
        .expect("run vitro add shared_math");
    assert!(
        add_ok.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&add_ok.stderr)
    );
    let updated_toml = fs::read_to_string(app_dir.join("vitro.toml")).unwrap();
    assert!(updated_toml.contains("[dependencies]"));
    assert!(updated_toml.contains("shared_math = { path = \"../shared_math\" }"));
    let lock_src = fs::read_to_string(app_dir.join("vitro.lock")).unwrap();
    assert!(lock_src.contains("name = \"shared_math\""));
    assert!(lock_src.contains("checksum = \"sha256:"));

    // 4. Default `.` behavior for check, test, fmt, tree, metadata, doc
    let check_cwd = Command::new(vitro_bin())
        .arg("check")
        .current_dir(&app_dir)
        .output()
        .expect("run vitro check in cwd");
    assert!(
        check_cwd.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&check_cwd.stdout),
        String::from_utf8_lossy(&check_cwd.stderr)
    );

    let test_cwd = Command::new(vitro_bin())
        .arg("test")
        .current_dir(&app_dir)
        .output()
        .expect("run vitro test in cwd");
    assert!(
        test_cwd.status.success(),
        "stdout: {}",
        String::from_utf8_lossy(&test_cwd.stdout)
    );

    let tree_human = Command::new(vitro_bin())
        .arg("tree")
        .current_dir(&app_dir)
        .output()
        .expect("run vitro tree");
    assert!(tree_human.status.success());
    let tree_out = String::from_utf8_lossy(&tree_human.stdout);
    assert!(tree_out.contains("my_service v0.0.1"));
    assert!(tree_out.contains("shared_math v0.0.1"));
    assert!(tree_out.contains("module main"));

    let tree_json = Command::new(vitro_bin())
        .args(["tree", "--json"])
        .current_dir(&app_dir)
        .output()
        .expect("run vitro tree --json");
    assert!(tree_json.status.success());
    let tree_json_out = String::from_utf8_lossy(&tree_json.stdout);
    assert!(tree_json_out.contains("\"name\": \"my_service\""));
    assert!(tree_json_out.contains("\"name\": \"shared_math\""));

    let meta_json = Command::new(vitro_bin())
        .args(["metadata", "--json"])
        .current_dir(&app_dir)
        .output()
        .expect("run vitro metadata --json");
    assert!(meta_json.status.success());
    let meta_out = String::from_utf8_lossy(&meta_json.stdout);
    assert!(meta_out.contains("\"entry\": \"src/main.vt\""));
    assert!(meta_out.contains("\"entry_module\": \"main\""));
    assert!(meta_out.contains("\"shared_math\""));

    // 5. `vitro doc` writes Markdown reference into target/doc/
    let doc_out = Command::new(vitro_bin())
        .arg("doc")
        .current_dir(&app_dir)
        .output()
        .expect("run vitro doc");
    assert!(
        doc_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&doc_out.stderr)
    );
    let doc_dir = app_dir.join("target").join("doc");
    assert!(doc_dir.join("index.md").is_file());
    let main_doc = fs::read_to_string(doc_dir.join("main.md")).unwrap();
    assert!(main_doc.contains("greet_args"));
    assert!(main_doc.contains("Entrypoint of my_service."));
    let dep_doc = fs::read_to_string(doc_dir.join("shared_math.md")).unwrap();
    assert!(dep_doc.contains("boost"));
    assert!(dep_doc.contains("Adds a fixed offset to an integer."));
    assert!(dep_doc.contains("**Requires:** `x >= 0`"));
    assert!(dep_doc.contains("**Ensures:** `|r| r > x`"));

    // 6. `vitro clean` removes target/
    assert!(app_dir.join("target").is_dir());
    let clean = Command::new(vitro_bin())
        .arg("clean")
        .current_dir(&app_dir)
        .output()
        .expect("run vitro clean");
    assert!(clean.status.success());
    assert!(!app_dir.join("target").exists());

    // 7. `vitro remove` removes dependency from vitro.toml and updates vitro.lock
    let rem = Command::new(vitro_bin())
        .args(["remove", "shared_math"])
        .current_dir(&app_dir)
        .output()
        .expect("run vitro remove shared_math");
    assert!(
        rem.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&rem.stderr)
    );
    let toml_after_rem = fs::read_to_string(app_dir.join("vitro.toml")).unwrap();
    assert!(!toml_after_rem.contains("shared_math"));
    let lock_after_rem = fs::read_to_string(app_dir.join("vitro.lock")).unwrap();
    assert!(!lock_after_rem.contains("[[package]]"));

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn cli_build_bundle_without_rustc_run_args_and_install_uninstall_e2e() {
    let base = unique_temp_dir("bundle_install");
    let proj = base.join("cli_tool");
    let install_root = base.join("vitro_home");
    fs::create_dir_all(proj.join("src")).unwrap();

    fs::write(
        proj.join("vitro.toml"),
        "[package]\nname = \"cli_tool\"\nversion = \"0.0.1\"\nentry = \"src/main.vt\"\n",
    )
    .unwrap();
    fs::write(
        proj.join("src/main.vt"),
        r#"module main

fn main() -> Int effects [env.read, io.write] {
  let args = env.args()
  io.println("count=" + to_string(args.len()))
  for a in args {
    io.println("arg:" + a)
  }
  args.len()
}
"#,
    )
    .unwrap();

    // 1. `vitro run -- <args...>` forwards args to env.args()
    let run = Command::new(vitro_bin())
        .args(["run", "--", "alpha", "--flag"])
        .current_dir(&proj)
        .output()
        .expect("run vitro run -- args");
    assert!(
        run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let run_out = String::from_utf8_lossy(&run.stdout);
    assert!(run_out.contains("count=2"));
    assert!(run_out.contains("arg:alpha"));
    assert!(run_out.contains("arg:--flag"));
    assert!(run_out.contains("=> 2"));

    // 2. Default `vitro build` (bundle) works WITHOUT rustc on PATH and outputs target/debug/cli_tool
    let build_debug = Command::new(vitro_bin())
        .arg("build")
        .env("PATH", "/bin:/usr/bin")
        .current_dir(&proj)
        .output()
        .expect("run vitro build without rustc");
    assert!(
        build_debug.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build_debug.stderr)
    );
    let debug_bin = proj.join("target/debug/cli_tool");
    assert!(debug_bin.is_file());

    let exec_debug = Command::new(&debug_bin)
        .args(["one", "two", "three"])
        .env("VITRO_BIN", vitro_bin())
        .output()
        .expect("execute debug bundle");
    assert!(
        exec_debug.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&exec_debug.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&exec_debug.stdout).trim(),
        "count=3\narg:one\narg:two\narg:three"
    );

    // 3. `vitro build --release` outputs target/release/cli_tool
    let build_rel = Command::new(vitro_bin())
        .args(["build", "--release"])
        .env("PATH", "/bin:/usr/bin")
        .current_dir(&proj)
        .output()
        .expect("run vitro build --release");
    assert!(build_rel.status.success());
    assert!(proj.join("target/release/cli_tool").is_file());

    // 4. `vitro build --backend native` compiles native AOT binary
    let native_out_path = base.join("cli_tool_native");
    let build_native = Command::new(vitro_bin())
        .args(["build", "--backend", "native", "-o"])
        .arg(&native_out_path)
        .arg(&proj)
        .output()
        .expect("run vitro build --backend native");
    assert!(
        build_native.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build_native.stderr)
    );
    let exec_native = Command::new(&native_out_path)
        .arg("native_arg")
        .output()
        .expect("execute native binary");
    assert!(exec_native.status.success());
    let native_stdout = String::from_utf8_lossy(&exec_native.stdout);
    assert!(native_stdout.contains("count=2"), "stdout: {native_stdout}");
    assert!(
        native_stdout.contains("arg:native_arg"),
        "stdout: {native_stdout}"
    );

    // 5. `vitro install --root <tmp>` & `vitro uninstall --root <tmp>`
    let install = Command::new(vitro_bin())
        .args(["install", "--root"])
        .arg(&install_root)
        .current_dir(&proj)
        .output()
        .expect("run vitro install");
    assert!(
        install.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&install.stderr)
    );
    let installed_bin = install_root.join("bin/cli_tool");
    assert!(installed_bin.is_file());

    let exec_installed = Command::new(&installed_bin)
        .arg("hi")
        .env("VITRO_BIN", vitro_bin())
        .output()
        .expect("execute installed bundle");
    assert!(exec_installed.status.success());
    assert_eq!(
        String::from_utf8_lossy(&exec_installed.stdout).trim(),
        "count=1\narg:hi"
    );

    let uninstall = Command::new(vitro_bin())
        .args(["uninstall", "--root"])
        .arg(&install_root)
        .arg("cli_tool")
        .output()
        .expect("run vitro uninstall");
    assert!(
        uninstall.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&uninstall.stderr)
    );
    assert!(!installed_bin.exists());

    let uninstall_missing = Command::new(vitro_bin())
        .args(["uninstall", "--root"])
        .arg(&install_root)
        .arg("cli_tool")
        .output()
        .expect("run vitro uninstall on missing binary");
    assert!(!uninstall_missing.status.success());

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn cli_concurrent_pipeline_check_test_run_bundle_and_native_e2e() {
    let conc_file = repo_root().join("examples").join("concurrent_pipeline.vt");
    let dir = unique_temp_dir("concurrent_pipeline");
    let bundle_bin = dir.join("concurrent_pipeline_bundle");
    let native_bin = dir.join("concurrent_pipeline_native");

    // 1. `vitro check`
    let check = Command::new(vitro_bin())
        .args(["check", "--json"])
        .arg(&conc_file)
        .output()
        .expect("run vitro check on concurrent_pipeline.vt");
    assert!(
        check.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&check.stdout),
        String::from_utf8_lossy(&check.stderr)
    );
    let check_out = String::from_utf8_lossy(&check.stdout);
    assert!(check_out.contains("\"ok\": true"));
    assert!(check_out.contains("\"error_count\": 0"));

    // 2. `vitro test`
    let test = Command::new(vitro_bin())
        .args(["test", "--json"])
        .arg(&conc_file)
        .output()
        .expect("run vitro test on concurrent_pipeline.vt");
    assert!(
        test.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&test.stdout),
        String::from_utf8_lossy(&test.stderr)
    );
    let test_out = String::from_utf8_lossy(&test.stdout);
    assert!(test_out.contains("\"ok\": true"));
    assert!(test_out.contains("\"passed\": 2"));
    assert!(test_out.contains("\"failed\": 0"));

    // 3. `vitro run`
    let run = Command::new(vitro_bin())
        .arg("run")
        .arg(&conc_file)
        .output()
        .expect("run vitro run on concurrent_pipeline.vt");
    assert!(
        run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let run_out = String::from_utf8_lossy(&run.stdout);
    assert!(run_out.contains("mapped=11,21,31,41,51,61"), "stdout: {run_out}");
    assert!(run_out.contains("stream_sum=216"), "stdout: {run_out}");
    assert!(run_out.contains("worker=worker-ok"), "stdout: {run_out}");

    // 4. `vitro build` (zero-rustc bundle) + execute bundle with rustc stripped from PATH
    let build_bundle = Command::new(vitro_bin())
        .args(["build", "-o"])
        .arg(&bundle_bin)
        .arg(&conc_file)
        .env("PATH", "/bin:/usr/bin")
        .output()
        .expect("run vitro build bundle without rustc");
    assert!(
        build_bundle.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build_bundle.stderr)
    );
    assert!(bundle_bin.is_file());

    let exec_bundle = Command::new(&bundle_bin)
        .env("PATH", "/bin:/usr/bin")
        .env("VITRO_BIN", vitro_bin())
        .output()
        .expect("execute concurrent_pipeline bundle without rustc");
    assert!(
        exec_bundle.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&exec_bundle.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&exec_bundle.stdout).trim(),
        "mapped=11,21,31,41,51,61\nstream_sum=216\nworker=worker-ok"
    );

    // 5. `vitro build --backend native` + execute compiled native binary
    let build_native = Command::new(vitro_bin())
        .args(["build", "--backend", "native", "-o"])
        .arg(&native_bin)
        .arg(&conc_file)
        .output()
        .expect("run vitro build --backend native on concurrent_pipeline.vt");
    assert!(
        build_native.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build_native.stderr)
    );
    assert!(native_bin.is_file());

    let exec_native = Command::new(&native_bin)
        .output()
        .expect("execute concurrent_pipeline native binary");
    assert!(
        exec_native.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&exec_native.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&exec_native.stdout).trim(),
        "mapped=11,21,31,41,51,61\nstream_sum=216\nworker=worker-ok"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_traits_and_async_check_test_run_doc_query_bundle_and_native_e2e() {
    use std::net::TcpListener;

    let src_file = repo_root().join("examples").join("traits_and_async.vt");
    let dir = unique_temp_dir("traits_and_async");
    let probe = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let port = probe.local_addr().expect("local addr").port();
    drop(probe);

    let tmp_txt = dir.join("demo_async.txt");
    let raw = fs::read_to_string(&src_file).expect("read traits_and_async.vt");
    let custom_src = raw
        .replace("18765", &port.to_string())
        .replace(
            "/tmp/vitro_traits_async_demo.txt",
            &tmp_txt.to_string_lossy().replace('\\', "/"),
        );
    let custom_file = dir.join("traits_and_async.vt");
    fs::write(&custom_file, &custom_src).expect("write temp traits_and_async.vt");

    let bundle_bin = dir.join("traits_async_bundle");
    let native_bin = dir.join("traits_async_native");

    // 1. `vitro check --json` & `fmt --check`
    let check = Command::new(vitro_bin())
        .args(["check", "--json"])
        .arg(&src_file)
        .output()
        .expect("run vitro check on traits_and_async.vt");
    assert!(
        check.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&check.stdout),
        String::from_utf8_lossy(&check.stderr)
    );
    let check_out = String::from_utf8_lossy(&check.stdout);
    assert!(check_out.contains("\"error_count\": 0"), "{check_out}");

    let fmt_check = Command::new(vitro_bin())
        .args(["fmt", "--check"])
        .arg(&src_file)
        .output()
        .expect("run vitro fmt --check");
    assert!(
        fmt_check.status.success(),
        "fmt --check failed:\n{}",
        String::from_utf8_lossy(&fmt_check.stdout)
    );

    // 2. `vitro query` & `vitro doc`
    let query = Command::new(vitro_bin())
        .args(["query", "--json"])
        .arg(&src_file)
        .output()
        .expect("run vitro query");
    assert!(query.status.success());
    let query_out = String::from_utf8_lossy(&query.stdout);
    assert!(query_out.contains("\"kind\": \"trait\""), "{query_out}");
    assert!(query_out.contains("\"kind\": \"impl\""), "{query_out}");

    let doc_dir = dir.join("doc_out");
    let doc = Command::new(vitro_bin())
        .args(["doc", "-o"])
        .arg(&doc_dir)
        .arg(&src_file)
        .output()
        .expect("run vitro doc");
    assert!(doc.status.success());
    let mut doc_out = String::new();
    for entry in fs::read_dir(&doc_dir).expect("read doc_out") {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) == Some("md") {
            doc_out.push_str(&fs::read_to_string(&path).unwrap());
        }
    }
    assert!(doc_out.contains("## Traits"), "{doc_out}");
    assert!(doc_out.contains("async fn fetch"), "{doc_out}");
    assert!(doc_out.contains("<T: Summarizable>"), "{doc_out}");

    // 3. `vitro test --json`
    let test = Command::new(vitro_bin())
        .args(["test", "--json"])
        .arg(&custom_file)
        .output()
        .expect("run vitro test");
    assert!(
        test.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&test.stdout),
        String::from_utf8_lossy(&test.stderr)
    );
    let test_out = String::from_utf8_lossy(&test.stdout);
    assert!(test_out.contains("\"passed\": 3"), "{test_out}");
    assert!(test_out.contains("\"failed\": 0"), "{test_out}");

    // 4. `vitro build` (zero-rustc bundle) + execute
    let build_bundle = Command::new(vitro_bin())
        .args(["build", "-o"])
        .arg(&bundle_bin)
        .arg(&custom_file)
        .env("PATH", "/bin:/usr/bin")
        .output()
        .expect("run vitro build bundle");
    assert!(build_bundle.status.success());

    let exec_bundle = Command::new(&bundle_bin)
        .env("PATH", "/bin:/usr/bin")
        .env("VITRO_BIN", vitro_bin())
        .output()
        .expect("execute bundle");
    assert!(
        exec_bundle.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&exec_bundle.stderr)
    );
    let bundle_out = String::from_utf8_lossy(&exec_bundle.stdout);
    assert!(bundle_out.contains("summary=auth-gw(12ms) -> 20"), "{bundle_out}");
    assert!(bundle_out.contains("primitive=code#200 -> 201"), "{bundle_out}");
    assert!(bundle_out.contains("http=GET:/health,GET:/ready(2)"), "{bundle_out}");

    // 5. `vitro build --backend native` + execute
    let build_native = Command::new(vitro_bin())
        .args(["build", "--backend", "native", "-o"])
        .arg(&native_bin)
        .arg(&custom_file)
        .output()
        .expect("run vitro build --backend native");
    assert!(
        build_native.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build_native.stderr)
    );
    let exec_native = Command::new(&native_bin).output().expect("run native binary");
    assert!(
        exec_native.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&exec_native.stderr)
    );
    let native_out = String::from_utf8_lossy(&exec_native.stdout);
    assert_eq!(native_out.trim(), bundle_out.trim());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_lsp_stdio_json_rpc_e2e() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;

    fn frame(body: &str) -> String {
        format!("Content-Length: {}\r\n\r\n{body}", body.len())
    }

    fn read_msg(reader: &mut BufReader<std::process::ChildStdout>) -> String {
        let mut len: Option<usize> = None;
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).expect("read header");
            assert!(n > 0, "unexpected EOF reading LSP header");
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':')
                && k.trim().eq_ignore_ascii_case("content-length")
            {
                len = Some(v.trim().parse().expect("parse Content-Length"));
            }
        }
        let n = len.expect("Content-Length header present");
        let mut buf = vec![0u8; n];
        reader.read_exact(&mut buf).expect("read LSP body");
        String::from_utf8(buf).expect("utf8 LSP body")
    }

    let dir = unique_temp_dir("lsp_e2e");
    let file_path = dir.join("app.vt");
    let uri = format!("file://{}", file_path.display());
    let src = "module app::lsp\n\nfn greet(name: String) -> Unit {\nio.println(\"hi \" + name)\n}\n";
    fs::write(&file_path, src).unwrap();

    let mut child = Command::new(vitro_bin())
        .args(["lsp", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn vitro lsp");

    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    // 1. initialize
    stdin
        .write_all(frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#).as_bytes())
        .unwrap();
    stdin.flush().unwrap();
    let init_resp = read_msg(&mut reader);
    assert!(init_resp.contains("\"id\":1"), "{init_resp}");
    assert!(init_resp.contains("hoverProvider"), "{init_resp}");
    assert!(init_resp.contains("codeActionProvider"), "{init_resp}");

    // 2. initialized + didOpen (missing effect E2001)
    let escaped_src = src.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
    let did_open = format!(
        "{{\"jsonrpc\":\"2.0\",\"method\":\"textDocument/didOpen\",\"params\":{{\"textDocument\":{{\"uri\":\"{uri}\",\"languageId\":\"vitro\",\"version\":1,\"text\":\"{escaped_src}\"}}}}}}"
    );
    stdin.write_all(frame(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#).as_bytes()).unwrap();
    stdin.write_all(frame(&did_open).as_bytes()).unwrap();
    stdin.flush().unwrap();

    let diag_msg = read_msg(&mut reader);
    assert!(diag_msg.contains("textDocument/publishDiagnostics"), "{diag_msg}");
    assert!(diag_msg.contains("E2001"), "{diag_msg}");

    // 3. codeAction quickfix on E2001 line 3
    let ca_req = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"textDocument/codeAction\",\"params\":{{\"textDocument\":{{\"uri\":\"{uri}\"}},\"range\":{{\"start\":{{\"line\":3,\"character\":0}},\"end\":{{\"line\":3,\"character\":20}}}}}}}}"
    );
    stdin.write_all(frame(&ca_req).as_bytes()).unwrap();
    stdin.flush().unwrap();
    let ca_resp = read_msg(&mut reader);
    assert!(ca_resp.contains("\"id\":2"), "{ca_resp}");
    assert!(ca_resp.contains("Add effect `io.write` to `greet`"), "{ca_resp}");

    // 4. hover on `greet` + documentSymbol + completion + formatting
    let hover_req = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"textDocument/hover\",\"params\":{{\"textDocument\":{{\"uri\":\"{uri}\"}},\"position\":{{\"line\":2,\"character\":4}}}}}}"
    );
    let sym_req = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":4,\"method\":\"textDocument/documentSymbol\",\"params\":{{\"textDocument\":{{\"uri\":\"{uri}\"}}}}}}"
    );
    let comp_req = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":5,\"method\":\"textDocument/completion\",\"params\":{{\"textDocument\":{{\"uri\":\"{uri}\"}},\"position\":{{\"line\":3,\"character\":3}}}}}}"
    );
    let fmt_req = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":6,\"method\":\"textDocument/formatting\",\"params\":{{\"textDocument\":{{\"uri\":\"{uri}\"}}}}}}"
    );
    stdin.write_all(frame(&hover_req).as_bytes()).unwrap();
    stdin.write_all(frame(&sym_req).as_bytes()).unwrap();
    stdin.write_all(frame(&comp_req).as_bytes()).unwrap();
    stdin.write_all(frame(&fmt_req).as_bytes()).unwrap();
    stdin.flush().unwrap();

    let hover_resp = read_msg(&mut reader);
    assert!(hover_resp.contains("\"id\":3") && hover_resp.contains("greet"), "{hover_resp}");
    let sym_resp = read_msg(&mut reader);
    assert!(sym_resp.contains("\"id\":4") && sym_resp.contains("\"greet\""), "{sym_resp}");
    let comp_resp = read_msg(&mut reader);
    assert!(comp_resp.contains("\"id\":5") && comp_resp.contains("println"), "{comp_resp}");
    let fmt_resp = read_msg(&mut reader);
    assert!(fmt_resp.contains("\"id\":6") && fmt_resp.contains("newText"), "{fmt_resp}");

    // Apply a full replacement followed by two UTF-16 edits to the same line.
    assert!(init_resp.contains("\"textDocumentSync\":2"), "{init_resp}");
    let change = r#"{"jsonrpc":"2.0","method":"textDocument/didChange","params":{
        "textDocument":{"uri":"$uri","version":2},
        "contentChanges":[
            {"text":"module a\nfn f() -> Unit { let x = \"a\" }"},
            {"range":{"start":{"line":1,"character":26},"end":{"line":1,"character":27}},"text":"你好🍀"},
            {"range":{"start":{"line":1,"character":32},"end":{"line":1,"character":32}},"text":"io.println(x) "}
        ]}}"#.replace("$uri", &uri);
    stdin.write_all(frame(&change).as_bytes()).unwrap();
    stdin.flush().unwrap();
    let diag_msg = read_msg(&mut reader);
    assert!(diag_msg.contains("E2001"), "{diag_msg}");
    assert!(diag_msg.contains(r#""start":{"character":32,"line":1}"#), "{diag_msg}");

    // 5. shutdown + exit
    stdin.write_all(frame(r#"{"jsonrpc":"2.0","id":7,"method":"shutdown","params":null}"#).as_bytes()).unwrap();
    stdin.flush().unwrap();
    let shut_resp = read_msg(&mut reader);
    assert!(shut_resp.contains("\"id\":7"), "{shut_resp}");
    stdin.write_all(frame(r#"{"jsonrpc":"2.0","method":"exit","params":null}"#).as_bytes()).unwrap();
    stdin.flush().unwrap();
    drop(stdin);

    let status = child.wait().expect("wait vitro lsp");
    assert!(status.success(), "vitro lsp exit status: {status}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_help_lists_audit_profile_cache_and_registry_flags() {
    let help = Command::new(vitro_bin())
        .arg("--help")
        .output()
        .expect("run vitro --help");
    assert!(help.status.success());
    let stdout = String::from_utf8_lossy(&help.stdout);
    for token in ["audit", "profile", "--cache", "--url", "--registry", "--sha256"] {
        assert!(stdout.contains(token), "help missing `{token}`:\n{stdout}");
    }
}

#[test]
fn cli_audit_reports_privileged_effects_human_and_json() {
    let dir = unique_temp_dir("audit");
    let priv_file = dir.join("priv.vt");
    let clean_file = dir.join("clean.vt");

    fs::write(
        &priv_file,
        r#"module sec::audit

fn touch_disk(p: String) -> Result<Unit, String> effects [fs.write] {
  fs.write_bytes(p, Bytes::from_string("ok"))
}

fn orchestrate(p: String) -> Result<Unit, String> effects [fs.write, net.tcp, sys.signal] {
  sys.install_signal_trap("SIGTERM")?;
  let lid = tcp.listen("127.0.0.1:0")?;
  let _ = tcp.close(lid)?;
  touch_disk(p)
}

fn pure_helper(x: Int) -> Int {
  x + 1
}
"#,
    )
    .unwrap();

    fs::write(
        &clean_file,
        r#"module sec::pure_only

fn add(a: Int, b: Int) -> Int {
  a + b
}
"#,
    )
    .unwrap();

    let human = Command::new(vitro_bin())
        .arg("audit")
        .arg(&priv_file)
        .output()
        .expect("run vitro audit");
    assert!(human.status.success());
    let human_out = String::from_utf8_lossy(&human.stdout);
    assert!(human_out.contains("sec::audit::touch_disk"), "{human_out}");
    assert!(human_out.contains("sec::audit::orchestrate"), "{human_out}");
    assert!(!human_out.contains("pure_helper"), "{human_out}");
    assert!(human_out.contains("fs.write"), "{human_out}");
    assert!(human_out.contains("net.tcp"), "{human_out}");
    assert!(human_out.contains("sys.signal"), "{human_out}");

    let json = Command::new(vitro_bin())
        .args(["audit", "--json"])
        .arg(&priv_file)
        .output()
        .expect("run vitro audit --json");
    assert!(json.status.success());
    let json_out = String::from_utf8_lossy(&json.stdout);
    assert!(json_out.contains("\"privileged_count\": 2"), "{json_out}");
    assert!(json_out.contains("\"function\": \"orchestrate\""), "{json_out}");
    assert!(json_out.contains("\"transitive_calls\":"), "{json_out}");

    let clean = Command::new(vitro_bin())
        .arg("audit")
        .arg(&clean_file)
        .output()
        .expect("run vitro audit on clean file");
    assert!(clean.status.success());
    assert!(
        String::from_utf8_lossy(&clean.stdout).contains("0 functions touching privileged effects")
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_profile_outputs_table_json_and_flamegraph() {
    let dir = unique_temp_dir("profile");
    let file = dir.join("work.vt");
    fs::write(
        &file,
        r#"module perf::demo

fn inner_step(x: Int) -> Int {
  x * 2 + 1
}

fn outer_loop(n: Int) -> Int {
  let mut acc = 0
  for i in 0..n {
    acc = acc + inner_step(i)
  }
  acc
}

fn main() -> Int {
  outer_loop(20)
}
"#,
    )
    .unwrap();

    let human = Command::new(vitro_bin())
        .arg("profile")
        .arg(&file)
        .output()
        .expect("run vitro profile");
    assert!(
        human.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&human.stderr)
    );
    let human_out = String::from_utf8_lossy(&human.stdout);
    assert!(human_out.contains("perf::demo::outer_loop"), "{human_out}");
    assert!(human_out.contains("perf::demo::inner_step"), "{human_out}");
    assert!(human_out.contains("=> 400"), "{human_out}");

    let json = Command::new(vitro_bin())
        .args(["profile", "--json"])
        .arg(&file)
        .output()
        .expect("run vitro profile --json");
    assert!(json.status.success());
    let json_out = String::from_utf8_lossy(&json.stdout);
    assert!(json_out.contains("\"ok\": true"), "{json_out}");
    assert!(json_out.contains("\"entries\":"), "{json_out}");
    assert!(json_out.contains("\"folded_stacks\":"), "{json_out}");
    assert!(json_out.contains("\"calls\": 20"), "{json_out}");

    let flame = Command::new(vitro_bin())
        .args(["profile", "--flamegraph"])
        .arg(&file)
        .output()
        .expect("run vitro profile --flamegraph");
    assert!(flame.status.success());
    let flame_out = String::from_utf8_lossy(&flame.stdout);
    assert!(
        flame_out.contains("perf::demo::main;perf::demo::outer_loop;perf::demo::inner_step "),
        "{flame_out}"
    );

    let conflict = Command::new(vitro_bin())
        .args(["profile", "--json", "--flamegraph"])
        .arg(&file)
        .output()
        .expect("run vitro profile --json --flamegraph");
    assert_eq!(conflict.status.code(), Some(2));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_check_cache_creates_cache_hits_and_invalidates_on_edit() {
    let dir = unique_temp_dir("check_cache");
    let src_dir = dir.join("src");
    fs::create_dir_all(&src_dir).unwrap();
    fs::write(
        dir.join("vitro.toml"),
        "[package]\nname = \"cached_app\"\nversion = \"0.0.1\"\nentry = \"src/main.vt\"\n",
    )
    .unwrap();
    let main_vt = src_dir.join("main.vt");
    fs::write(&main_vt, "module main\n\nfn main() -> Int {\n  42\n}\n").unwrap();

    // 1. Cold check -> cache miss + populates .vitro-cache/
    let first = Command::new(vitro_bin())
        .args(["check", "--cache", "--json"])
        .arg(&dir)
        .output()
        .expect("first vitro check --cache");
    assert!(first.status.success());
    let first_out = String::from_utf8_lossy(&first.stdout);
    assert!(first_out.contains("\"ok\": true"), "{first_out}");
    assert!(first_out.contains("\"cached\": false"), "{first_out}");
    assert!(first_out.contains("\"cache_misses\": 1"), "{first_out}");
    assert!(dir.join(".vitro-cache").is_dir());

    // 2. Second check -> cache hit (JSON + human)
    let second = Command::new(vitro_bin())
        .args(["check", "--cache", "--json"])
        .arg(&dir)
        .output()
        .expect("second vitro check --cache --json");
    assert!(second.status.success());
    let second_out = String::from_utf8_lossy(&second.stdout);
    assert!(second_out.contains("\"cached\": true"), "{second_out}");
    assert!(second_out.contains("\"cache_hits\": 1"), "{second_out}");

    let second_human = Command::new(vitro_bin())
        .args(["check", "--cache"])
        .arg(&dir)
        .output()
        .expect("second vitro check --cache human");
    assert!(second_human.status.success());
    assert!(
        String::from_utf8_lossy(&second_human.stdout).contains("(cache: hit)"),
        "{}",
        String::from_utf8_lossy(&second_human.stdout)
    );

    // 3. Edit source -> cache invalidated (miss again)
    fs::write(&main_vt, "module main\n\nfn main() -> Int {\n  99\n}\n").unwrap();
    let third = Command::new(vitro_bin())
        .args(["check", "--cache", "--json"])
        .arg(&dir)
        .output()
        .expect("third vitro check --cache after edit");
    assert!(third.status.success());
    let third_out = String::from_utf8_lossy(&third.stdout);
    assert!(third_out.contains("\"cached\": false"), "{third_out}");
    assert!(third_out.contains("\"cache_misses\": 1"), "{third_out}");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_build_native_incremental_cache_hit_on_second_run() {
    let dir = unique_temp_dir("native_cache");
    let src_dir = dir.join("src");
    fs::create_dir_all(&src_dir).unwrap();
    fs::write(
        dir.join("vitro.toml"),
        "[package]\nname = \"native_cached\"\nversion = \"0.0.1\"\nentry = \"src/main.vt\"\n",
    )
    .unwrap();
    fs::write(
        src_dir.join("helper.vt"),
        "module helper\n\npub fn answer() -> Int {\n  77\n}\n",
    )
    .unwrap();
    fs::write(
        src_dir.join("main.vt"),
        "module main\n\nimport helper::{answer}\n\nfn main() -> Unit effects [io.write] {\n  io.println(\"ans=\" + to_string(answer()))\n}\n",
    )
    .unwrap();
    let bin_out = dir.join("app_native");

    let build1 = Command::new(vitro_bin())
        .args(["build", "--backend", "native", "-o"])
        .arg(&bin_out)
        .arg(&dir)
        .output()
        .expect("first native build");
    assert!(
        build1.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build1.stderr)
    );
    let out1 = String::from_utf8_lossy(&build1.stdout);
    assert!(out1.contains("native)"), "unexpected build1 output: {out1}");
    assert!(!out1.contains("cached"), "build1 should not be cached: {out1}");

    let build2 = Command::new(vitro_bin())
        .args(["build", "--backend", "native", "-o"])
        .arg(&bin_out)
        .arg(&dir)
        .output()
        .expect("second native build");
    assert!(
        build2.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&build2.stderr)
    );
    let out2 = String::from_utf8_lossy(&build2.stdout);
    assert!(out2.contains("native, cached)"), "expected cached build2 output: {out2}");

    let run = Command::new(&bin_out).output().expect("execute native binary");
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "ans=77");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_pkg_registry_url_resolution_cache_hit_and_sha256_verification() {
    let base = unique_temp_dir("pkg_registry");
    let cache_dir = base.join("cache");
    let reg_dir = base.join("registry");
    let remote_pkg = base.join("remote_math");
    let app_dir = base.join("app");

    // 1. Create a remote package directory for `file://` URL resolution
    fs::create_dir_all(remote_pkg.join("src")).unwrap();
    fs::write(
        remote_pkg.join("vitro.toml"),
        "[package]\nname = \"remote_math\"\nversion = \"0.2.0\"\nentry = \"src/lib.vt\"\n",
    )
    .unwrap();
    fs::write(
        remote_pkg.join("src/lib.vt"),
        "module remote_math\n\npub fn triple(x: Int) -> Int {\n  x * 3\n}\n",
    )
    .unwrap();

    // Create a tar.gz package inside a local `file://` registry with index JSON
    fs::create_dir_all(reg_dir.join("reg_util")).unwrap();
    let reg_src = base.join("reg_util_src");
    fs::create_dir_all(reg_src.join("src")).unwrap();
    fs::write(
        reg_src.join("vitro.toml"),
        "[package]\nname = \"reg_util\"\nversion = \"0.1.0\"\nentry = \"src/lib.vt\"\n",
    )
    .unwrap();
    fs::write(
        reg_src.join("src/lib.vt"),
        "module reg_util\n\npub fn bump(x: Int) -> Int {\n  x + 5\n}\n",
    )
    .unwrap();
    let tgz_path = reg_dir.join("reg_util").join("0.1.0.tar.gz");
    let tar_ok = Command::new("tar")
        .args(["-czf"])
        .arg(&tgz_path)
        .args(["-C"])
        .arg(&reg_src)
        .arg(".")
        .output()
        .expect("pack reg_util.tar.gz");
    assert!(tar_ok.status.success());

    // Also host the same tarball over local loopback HTTP to verify http:// fetch + offline cache
    let tgz_bytes = fs::read(&tgz_path).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock http server");
    let port = listener.local_addr().unwrap().port();
    let http_bytes = tgz_bytes.clone();
    let http_thread = thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf);
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                http_bytes.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            let _ = stream.write_all(&http_bytes);
            let _ = stream.flush();
        }
    });

    // 2. Scaffold app
    fs::create_dir_all(app_dir.join("src")).unwrap();
    fs::write(
        app_dir.join("vitro.toml"),
        "[package]\nname = \"reg_app\"\nversion = \"0.0.1\"\nentry = \"src/main.vt\"\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("src/main.vt"),
        r#"module main

import remote_math
import reg_util
import http_util

fn main() -> Int effects [io.write] {
  let out = remote_math::triple(4) + reg_util::bump(1) + http_util::bump(2)
  io.println("sum=" + to_string(out))
  out
}
"#,
    )
    .unwrap();

    // 3. Reject wrong --sha256 before caching
    let remote_url = format!("file://{}", remote_pkg.to_string_lossy());
    let wrong_sha = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
    let bad_add = Command::new(vitro_bin())
        .args(["add", "remote_math", "--url", &remote_url, "--sha256", wrong_sha])
        .env("VITRO_CACHE_DIR", &cache_dir)
        .current_dir(&app_dir)
        .output()
        .expect("vitro add with bad sha256");
    assert_eq!(bad_add.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&bad_add.stderr).contains("SHA-256 verification failed"),
        "{}",
        String::from_utf8_lossy(&bad_add.stderr)
    );

    // 4. Add `file://` URL dep, `file://` registry dep, and `http://` URL dep
    let add_url = Command::new(vitro_bin())
        .args(["add", "remote_math", "--url", &remote_url])
        .env("VITRO_CACHE_DIR", &cache_dir)
        .current_dir(&app_dir)
        .output()
        .expect("vitro add --url");
    assert!(
        add_url.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&add_url.stderr)
    );

    let reg_url = format!("file://{}", reg_dir.to_string_lossy());
    let add_reg = Command::new(vitro_bin())
        .args(["add", "reg_util", "--registry", &reg_url, "--version", "0.1.0"])
        .env("VITRO_CACHE_DIR", &cache_dir)
        .current_dir(&app_dir)
        .output()
        .expect("vitro add --registry");
    assert!(
        add_reg.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&add_reg.stderr)
    );

    let http_url = format!("http://127.0.0.1:{port}/reg_util-0.1.0.tar.gz");
    let add_http = Command::new(vitro_bin())
        .args(["add", "http_util", "--url", &http_url])
        .env("VITRO_CACHE_DIR", &cache_dir)
        .current_dir(&app_dir)
        .output()
        .expect("vitro add --url http://");
    assert!(
        add_http.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&add_http.stderr)
    );
    http_thread.join().expect("mock http thread finished");

    let app_toml = fs::read_to_string(app_dir.join("vitro.toml")).unwrap();
    assert!(app_toml.contains("url = \"file://"), "{app_toml}");
    assert!(app_toml.contains("registry = \"file://"), "{app_toml}");
    assert!(app_toml.contains("sha256 = \"sha256:"), "{app_toml}");
    let app_lock = fs::read_to_string(app_dir.join("vitro.lock")).unwrap();
    assert!(app_lock.contains("checksum = \"sha256:"), "{app_lock}");
    assert!(cache_dir.join("registry").is_dir());

    // 5. Delete ALL origin sources (remote_pkg & reg_dir) — HTTP server is already closed!
    fs::remove_dir_all(&remote_pkg).unwrap();
    fs::remove_dir_all(&reg_dir).unwrap();

    // Offline cache hit must check, run, and build cleanly!
    let check_cached = Command::new(vitro_bin())
        .arg("check")
        .env("VITRO_CACHE_DIR", &cache_dir)
        .current_dir(&app_dir)
        .output()
        .expect("vitro check from registry cache");
    assert!(
        check_cached.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&check_cached.stderr)
    );

    let run_cached = Command::new(vitro_bin())
        .arg("run")
        .env("VITRO_CACHE_DIR", &cache_dir)
        .current_dir(&app_dir)
        .output()
        .expect("vitro run from registry cache");
    assert!(
        run_cached.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run_cached.stderr)
    );
    assert!(
        String::from_utf8_lossy(&run_cached.stdout).contains("sum=25"),
        "{}",
        String::from_utf8_lossy(&run_cached.stdout)
    );

    // 6. Tamper with a cached .vt file -> SHA-256 verification must detect corruption!
    let mut tampered = false;
    for entry in fs::read_dir(cache_dir.join("registry")).unwrap() {
        let p = entry.unwrap().path().join("pkg").join("src").join("lib.vt");
        if p.is_file() {
            fs::write(&p, "module tampered\n").unwrap();
            tampered = true;
            break;
        }
    }
    assert!(tampered, "expected cached lib.vt file");
    let check_tampered = Command::new(vitro_bin())
        .arg("check")
        .env("VITRO_CACHE_DIR", &cache_dir)
        .current_dir(&app_dir)
        .output()
        .expect("vitro check after cache tampering");
    assert_eq!(check_tampered.status.code(), Some(1));
    let tamper_out = format!(
        "{}\n{}",
        String::from_utf8_lossy(&check_tampered.stdout),
        String::from_utf8_lossy(&check_tampered.stderr)
    );
    assert!(
        tamper_out.contains("SHA-256 verification failed")
            || tamper_out.contains("integrity mismatch"),
        "{tamper_out}"
    );

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn cli_flagship_examples_mini_redis_and_k8s_reconciler_e2e() {
    let dir = unique_temp_dir("flagship_examples");
    let examples_dir = repo_root().join("examples");

    for name in ["mini_redis.vt", "k8s_reconciler.vt"] {
        let repo_file = examples_dir.join(name);
        let work_file = dir.join(name);
        fs::copy(&repo_file, &work_file).unwrap();

        let fmt_chk = Command::new(vitro_bin())
            .args(["fmt", "--check"])
            .arg(&repo_file)
            .output()
            .expect("fmt --check flagship example");
        assert!(
            fmt_chk.status.success(),
            "{name} fmt --check: {}",
            String::from_utf8_lossy(&fmt_chk.stdout)
        );

        let chk1 = Command::new(vitro_bin())
            .args(["check", "--cache", "--json"])
            .arg(&work_file)
            .output()
            .expect("check --cache 1");
        assert!(chk1.status.success());
        assert!(String::from_utf8_lossy(&chk1.stdout).contains("\"cached\": false"));

        let chk2 = Command::new(vitro_bin())
            .args(["check", "--cache", "--json"])
            .arg(&work_file)
            .output()
            .expect("check --cache 2");
        assert!(chk2.status.success());
        assert!(String::from_utf8_lossy(&chk2.stdout).contains("\"cached\": true"));

        let audit = Command::new(vitro_bin())
            .args(["audit", "--json"])
            .arg(&work_file)
            .output()
            .expect("audit --json");
        assert!(audit.status.success());
        let audit_out = String::from_utf8_lossy(&audit.stdout);
        assert!(audit_out.contains("\"privileged_effects\":"), "{audit_out}");

        let test = Command::new(vitro_bin())
            .args(["test", "--json"])
            .arg(&work_file)
            .output()
            .expect("test --json");
        assert!(
            test.status.success(),
            "{name} test stderr: {}\nstdout: {}",
            String::from_utf8_lossy(&test.stderr),
            String::from_utf8_lossy(&test.stdout)
        );
        assert!(String::from_utf8_lossy(&test.stdout).contains("\"failed\": 0"));

        let prof_json = Command::new(vitro_bin())
            .args(["profile", "--json"])
            .arg(&work_file)
            .output()
            .expect("profile --json");
        assert!(prof_json.status.success());
        assert!(String::from_utf8_lossy(&prof_json.stdout).contains("\"ok\": true"));

        let prof_fg = Command::new(vitro_bin())
            .args(["profile", "--flamegraph"])
            .arg(&work_file)
            .output()
            .expect("profile --flamegraph");
        assert!(prof_fg.status.success());
        assert!(!String::from_utf8_lossy(&prof_fg.stdout).trim().is_empty());

        let native_bin = dir.join(format!("{}_bin", name.trim_end_matches(".vt")));
        let b1 = Command::new(vitro_bin())
            .args(["build", "--backend", "native", "-o"])
            .arg(&native_bin)
            .arg(&work_file)
            .current_dir(&dir)
            .output()
            .expect("native build 1");
        assert!(
            b1.status.success(),
            "{name} build1 stderr: {}",
            String::from_utf8_lossy(&b1.stderr)
        );
        let b2 = Command::new(vitro_bin())
            .args(["build", "--backend", "native", "-o"])
            .arg(&native_bin)
            .arg(&work_file)
            .current_dir(&dir)
            .output()
            .expect("native build 2");
        assert!(b2.status.success());
        assert!(
            String::from_utf8_lossy(&b2.stdout).contains("cached)"),
            "{}",
            String::from_utf8_lossy(&b2.stdout)
        );

        let exec = Command::new(&native_bin).output().expect("exec native binary");
        assert!(
            exec.status.success(),
            "{name} native stderr: {}",
            String::from_utf8_lossy(&exec.stderr)
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_debug_dap_stdio_full_handshake_e2e() {
    use std::io::{BufRead, BufReader};
    use std::process::Stdio;
    use vitro_vm::json::{JsonValue, parse_json};

    fn frame(body: &str) -> String {
        format!("Content-Length: {}\r\n\r\n{body}", body.len())
    }

    fn read_msg(reader: &mut BufReader<std::process::ChildStdout>) -> JsonValue {
        let mut len: Option<usize> = None;
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).expect("read DAP header");
            assert!(n > 0, "unexpected EOF reading DAP header");
            let trimmed = line.trim_end_matches(['\r', '\n']);
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':')
                && k.trim().eq_ignore_ascii_case("content-length")
            {
                len = Some(v.trim().parse().expect("parse Content-Length"));
            }
        }
        let n = len.expect("Content-Length header present");
        let mut buf = vec![0u8; n];
        reader.read_exact(&mut buf).expect("read DAP body");
        let text = String::from_utf8(buf).expect("utf8 DAP body");
        parse_json(&text).expect("parse DAP JSON")
    }

    fn read_until_event(
        reader: &mut BufReader<std::process::ChildStdout>,
        event_name: &str,
    ) -> (Vec<JsonValue>, JsonValue) {
        let mut collected = Vec::new();
        for _ in 0..32 {
            let msg = read_msg(reader);
            let ev = msg.get("event").and_then(JsonValue::as_str);
            if msg.get("type").and_then(JsonValue::as_str) == Some("event") {
                if ev == Some(event_name) {
                    return (collected, msg);
                }
                if ev == Some("terminated") && event_name != "terminated" {
                    panic!(
                        "program terminated before DAP event `{event_name}`; saw: {collected:?}, terminated={msg:?}"
                    );
                }
            }
            collected.push(msg);
        }
        panic!("did not observe DAP event `{event_name}`; saw: {collected:?}");
    }

    let gateway = repo_root().join("examples").join("cloud_gateway.vt");
    let gateway_json = gateway
        .display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"");

    let mut child = Command::new(vitro_bin())
        .args(["debug", "--dap"])
        .arg(&gateway)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn vitro debug --dap");

    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    // 1. initialize -> response + initialized event
    stdin
        .write_all(
            frame(r#"{"seq":1,"type":"request","command":"initialize","arguments":{"adapterID":"vitro","linesStartAt1":true,"columnsStartAt1":true}}"#)
                .as_bytes(),
        )
        .unwrap();
    stdin.flush().unwrap();
    let init_resp = read_msg(&mut reader);
    assert_eq!(init_resp.get("command").and_then(JsonValue::as_str), Some("initialize"));
    assert_eq!(init_resp.get("success").and_then(JsonValue::as_bool), Some(true));
    assert_eq!(
        init_resp
            .get("body")
            .and_then(|b| b.get("supportsConfigurationDoneRequest"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );
    let init_evt = read_msg(&mut reader);
    assert_eq!(init_evt.get("event").and_then(JsonValue::as_str), Some("initialized"));

    // 2. launch (using default CLI path or explicit program)
    stdin
        .write_all(
            frame(&format!(
                r#"{{"seq":2,"type":"request","command":"launch","arguments":{{"program":"{gateway_json}","stopOnEntry":false}}}}"#
            ))
            .as_bytes(),
        )
        .unwrap();
    stdin.flush().unwrap();
    let launch_resp = read_msg(&mut reader);
    assert_eq!(
        launch_resp.get("success").and_then(JsonValue::as_bool),
        Some(true),
        "launch failed: {launch_resp:?}"
    );

    // 3. setBreakpoints on line 243 (`let tenant = "tenant-prod-01"`)
    stdin
        .write_all(
            frame(&format!(
                r#"{{"seq":3,"type":"request","command":"setBreakpoints","arguments":{{"source":{{"path":"{gateway_json}"}},"breakpoints":[{{"line":243}}]}}}}"#
            ))
            .as_bytes(),
        )
        .unwrap();
    stdin.flush().unwrap();
    let bp_resp = read_msg(&mut reader);
    assert_eq!(bp_resp.get("command").and_then(JsonValue::as_str), Some("setBreakpoints"));
    assert_eq!(
        bp_resp
            .get("body")
            .and_then(|b| b.get("breakpoints"))
            .and_then(JsonValue::as_array)
            .and_then(|a| a.first())
            .and_then(|bp| bp.get("verified"))
            .and_then(JsonValue::as_bool),
        Some(true)
    );

    // 4. configurationDone -> response + stopped event (breakpoint)
    stdin
        .write_all(frame(r#"{"seq":4,"type":"request","command":"configurationDone","arguments":{}}"#).as_bytes())
        .unwrap();
    stdin.flush().unwrap();
    let cfg_resp = read_msg(&mut reader);
    assert_eq!(cfg_resp.get("command").and_then(JsonValue::as_str), Some("configurationDone"));
    assert_eq!(cfg_resp.get("success").and_then(JsonValue::as_bool), Some(true));
    let (_pre_stop, stopped_evt) = read_until_event(&mut reader, "stopped");
    assert_eq!(
        stopped_evt
            .get("body")
            .and_then(|b| b.get("reason"))
            .and_then(JsonValue::as_str),
        Some("breakpoint")
    );

    // 5. threads -> stackTrace -> scopes -> variables
    stdin
        .write_all(frame(r#"{"seq":5,"type":"request","command":"threads","arguments":{}}"#).as_bytes())
        .unwrap();
    stdin
        .write_all(frame(r#"{"seq":6,"type":"request","command":"stackTrace","arguments":{"threadId":1}}"#).as_bytes())
        .unwrap();
    stdin
        .write_all(frame(r#"{"seq":7,"type":"request","command":"scopes","arguments":{"frameId":0}}"#).as_bytes())
        .unwrap();
    stdin
        .write_all(frame(r#"{"seq":8,"type":"request","command":"variables","arguments":{"variablesReference":1}}"#).as_bytes())
        .unwrap();
    stdin.flush().unwrap();

    let threads_resp = read_msg(&mut reader);
    assert_eq!(threads_resp.get("command").and_then(JsonValue::as_str), Some("threads"));
    let stack_resp = read_msg(&mut reader);
    let top_frame = stack_resp
        .get("body")
        .and_then(|b| b.get("stackFrames"))
        .and_then(JsonValue::as_array)
        .and_then(|a| a.first())
        .expect("top stack frame");
    assert_eq!(top_frame.get("name").and_then(JsonValue::as_str), Some("main"));
    assert_eq!(top_frame.get("line").and_then(JsonValue::as_i64), Some(243));
    let scopes_resp = read_msg(&mut reader);
    assert!(
        scopes_resp
            .get("body")
            .and_then(|b| b.get("scopes"))
            .and_then(JsonValue::as_array)
            .is_some_and(|s| !s.is_empty())
    );
    let vars_resp = read_msg(&mut reader);
    let vars = vars_resp
        .get("body")
        .and_then(|b| b.get("variables"))
        .and_then(JsonValue::as_array)
        .expect("variables array");
    assert!(
        vars.iter().any(|v| {
            v.get("name").and_then(JsonValue::as_str) == Some("route")
                && v.get("value").and_then(JsonValue::as_str) == Some("\"/v2/ingest/otel-metrics\"")
        }),
        "expected `route` local in variables: {vars:?}"
    );

    // 6. next -> stopped (step) at line 231, inspect variables again (`tenant` now bound)
    stdin
        .write_all(frame(r#"{"seq":9,"type":"request","command":"next","arguments":{"threadId":1}}"#).as_bytes())
        .unwrap();
    stdin.flush().unwrap();
    let next_resp = read_msg(&mut reader);
    assert_eq!(next_resp.get("command").and_then(JsonValue::as_str), Some("next"));
    assert_eq!(next_resp.get("success").and_then(JsonValue::as_bool), Some(true));
    let (_pre_step, step_evt) = read_until_event(&mut reader, "stopped");
    assert_eq!(
        step_evt
            .get("body")
            .and_then(|b| b.get("reason"))
            .and_then(JsonValue::as_str),
        Some("step")
    );

    stdin
        .write_all(frame(r#"{"seq":10,"type":"request","command":"variables","arguments":{"variablesReference":1}}"#).as_bytes())
        .unwrap();
    stdin.flush().unwrap();
    let vars2 = read_msg(&mut reader);
    let vars2_arr = vars2
        .get("body")
        .and_then(|b| b.get("variables"))
        .and_then(JsonValue::as_array)
        .expect("variables2 array");
    assert!(
        vars2_arr.iter().any(|v| {
            v.get("name").and_then(JsonValue::as_str) == Some("tenant")
                && v.get("value").and_then(JsonValue::as_str) == Some("\"tenant-prod-01\"")
        }),
        "expected `tenant` local after step: {vars2_arr:?}"
    );

    // 7. continue -> output + terminated -> disconnect
    stdin
        .write_all(frame(r#"{"seq":11,"type":"request","command":"continue","arguments":{"threadId":1}}"#).as_bytes())
        .unwrap();
    stdin.flush().unwrap();
    let cont_resp = read_msg(&mut reader);
    assert_eq!(cont_resp.get("command").and_then(JsonValue::as_str), Some("continue"));
    assert_eq!(cont_resp.get("success").and_then(JsonValue::as_bool), Some(true));
    let (pre_term, term_evt) = read_until_event(&mut reader, "terminated");
    assert_eq!(term_evt.get("event").and_then(JsonValue::as_str), Some("terminated"));
    assert!(
        pre_term.iter().any(|m| {
            m.get("event").and_then(JsonValue::as_str) == Some("output")
                && m.get("body")
                    .and_then(|b| b.get("output"))
                    .and_then(JsonValue::as_str)
                    .is_some_and(|s| s.contains("cloud_gateway addr="))
        }),
        "expected stdout output event before terminated: {pre_term:?}"
    );

    stdin
        .write_all(frame(r#"{"seq":12,"type":"request","command":"disconnect","arguments":{}}"#).as_bytes())
        .unwrap();
    stdin.flush().unwrap();
    let disc_resp = read_msg(&mut reader);
    assert_eq!(disc_resp.get("command").and_then(JsonValue::as_str), Some("disconnect"));
    assert_eq!(disc_resp.get("success").and_then(JsonValue::as_bool), Some(true));
    drop(stdin);

    let status = child.wait().expect("wait vitro debug --dap");
    assert!(status.success(), "vitro debug --dap exit status: {status}");
}

#[test]
fn cli_cloud_gateway_e2e_and_prelude_cached_native_rebuild() {
    let dir = unique_temp_dir("cloud_gateway_e2e");
    let src_gateway = repo_root().join("examples").join("cloud_gateway.vt");
    let work_gateway = dir.join("cloud_gateway.vt");
    fs::copy(&src_gateway, &work_gateway).unwrap();

    // 1. check --cache (miss -> hit)
    let chk1 = Command::new(vitro_bin())
        .args(["check", "--cache"])
        .arg(&work_gateway)
        .output()
        .expect("check --cache 1");
    assert!(chk1.status.success(), "{}", String::from_utf8_lossy(&chk1.stderr));
    assert!(
        String::from_utf8_lossy(&chk1.stdout).contains("(cache: miss)"),
        "{}",
        String::from_utf8_lossy(&chk1.stdout)
    );

    let chk2 = Command::new(vitro_bin())
        .args(["check", "--cache"])
        .arg(&work_gateway)
        .output()
        .expect("check --cache 2");
    assert!(chk2.status.success());
    assert!(
        String::from_utf8_lossy(&chk2.stdout).contains("(cache: hit)"),
        "{}",
        String::from_utf8_lossy(&chk2.stdout)
    );

    // 2. test --json
    let tst = Command::new(vitro_bin())
        .args(["test", "--json"])
        .arg(&work_gateway)
        .output()
        .expect("test --json");
    assert!(tst.status.success(), "{}", String::from_utf8_lossy(&tst.stderr));
    let tst_out = String::from_utf8_lossy(&tst.stdout);
    assert!(tst_out.contains("\"passed\": 4"), "{tst_out}");
    assert!(tst_out.contains("\"failed\": 0"), "{tst_out}");

    // 3. audit --json
    let aud = Command::new(vitro_bin())
        .args(["audit", "--json"])
        .arg(&work_gateway)
        .output()
        .expect("audit --json");
    assert!(aud.status.success());
    let aud_out = String::from_utf8_lossy(&aud.stdout);
    assert!(aud_out.contains("\"privileged_count\": 3"), "{aud_out}");
    assert!(aud_out.contains("\"net.tcp\""), "{aud_out}");
    assert!(aud_out.contains("\"obs.trace\""), "{aud_out}");
    assert!(aud_out.contains("\"sys.random\""), "{aud_out}");

    // 4. profile --json
    let prof = Command::new(vitro_bin())
        .args(["profile", "--json"])
        .arg(&work_gateway)
        .output()
        .expect("profile --json");
    assert!(prof.status.success(), "{}", String::from_utf8_lossy(&prof.stderr));
    let prof_out = String::from_utf8_lossy(&prof.stdout);
    assert!(prof_out.contains("\"ok\": true"), "{prof_out}");

    // 5. build --backend native (cold prelude) + execute native binary
    let gw_bin = dir.join("cloud_gateway_native");
    let b1 = Command::new(vitro_bin())
        .args(["build", "--backend", "native", "-o"])
        .arg(&gw_bin)
        .arg(&work_gateway)
        .current_dir(&dir)
        .output()
        .expect("native build 1");
    assert!(b1.status.success(), "{}", String::from_utf8_lossy(&b1.stderr));
    let b1_out = String::from_utf8_lossy(&b1.stdout);
    assert!(b1_out.contains("native)"), "unexpected b1 output: {b1_out}");

    let gw_exec = Command::new(&gw_bin).output().expect("exec cloud_gateway_native");
    assert!(
        gw_exec.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&gw_exec.stderr)
    );
    let gw_stdout = String::from_utf8_lossy(&gw_exec.stdout);
    assert!(gw_stdout.contains("cloud_gateway addr="), "{gw_stdout}");
    assert!(gw_stdout.contains("jwt_ok=true aead_ok=true"), "{gw_stdout}");
    assert!(gw_stdout.contains("otel_ok=true"), "{gw_stdout}");

    // 6. Build a DIFFERENT .vt file in the same working dir -> `prelude cached` hit!
    let other_vt = dir.join("second_app.vt");
    fs::write(
        &other_vt,
        "module demo::second\n\nfn main() -> Unit effects [io.write] {\n  io.println(\"prelude-hit=\" + to_string(compress.crc32(Bytes::from_string(\"vitro\"))))\n}\n",
    )
    .unwrap();
    let other_bin = dir.join("second_app_native");
    let b_other = Command::new(vitro_bin())
        .args(["build", "--backend", "native", "-o"])
        .arg(&other_bin)
        .arg(&other_vt)
        .current_dir(&dir)
        .output()
        .expect("native build second_app");
    assert!(
        b_other.status.success(),
        "{}",
        String::from_utf8_lossy(&b_other.stderr)
    );
    let b_other_out = String::from_utf8_lossy(&b_other.stdout);
    assert!(
        b_other_out.contains("native, prelude cached)"),
        "expected `, prelude cached)` for distinct program in same workspace: {b_other_out}"
    );
    let other_exec = Command::new(&other_bin).output().expect("exec second_app");
    assert!(other_exec.status.success());
    assert!(String::from_utf8_lossy(&other_exec.stdout).contains("prelude-hit="));

    // 7. Rebuild cloud_gateway.vt -> full binary `cached` hit!
    let b2 = Command::new(vitro_bin())
        .args(["build", "--backend", "native", "-o"])
        .arg(&gw_bin)
        .arg(&work_gateway)
        .current_dir(&dir)
        .output()
        .expect("native build 2");
    assert!(b2.status.success());
    let b2_out = String::from_utf8_lossy(&b2.stdout);
    assert!(b2_out.contains("native, cached)"), "expected cached build2: {b2_out}");

    let _ = fs::remove_dir_all(&dir);
}
