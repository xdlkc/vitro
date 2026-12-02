use std::fs;
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use vitro_check::{check_program, load_program};
use vitro_syntax::parse_module;
use vitro_vm::json::parse_json;
use vitro_vm::{
    BUNDLE_MARKER, RuntimeErrorKind, TestKind, Value, build_bundle_executable, exec_bundle_file,
    replay_program_trace, replay_trace, run_function, run_main, run_program_main,
    run_program_main_with_args, run_program_tests, run_tests,
};

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "vitro_vm_test_{label}_{}_{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn executes_main_loops_match_closures_and_builtins() {
    let src = r#"
module app::comprehensive

struct Pair {
  a: Int,
  b: Int,
}

enum Action {
  Noop,
  Add(Int),
  Scale { factor: Int, offset: Int },
}

fn apply_action(x: Int, act: Action) -> Int {
  match act {
    Action::Noop => x,
    Action::Add(delta) => x + delta,
    Action::Scale { factor, .. } => x * factor,
  }
}

fn main() -> Int {
  let mut acc = 0
  for i in 0..5 {
    if i == 2 {
      continue
    }
    acc = acc + i
  }
  let mut k = 0
  while k < 10 {
    k = k + 1
    if k == 3 {
      break
    }
  }
  let xs = [10, 20].push(30)
  let m = Map::new().set("k", 7).set("drop", 99).remove("drop")
  let mv = match m["k"] {
    Some(v) => v,
    None => 0,
  }
  let double = |n| n * 2
  let p = Pair { a: apply_action(5, Action::Scale { factor: 4, offset: 99 }), b: xs[2] }
  let total = acc + k + p.a + p.b + mv + double(3) + min(4, 9) + max(1, 2)
  let s = "  hello vitro  ".trim().to_upper()
  assert(s.starts_with("HELLO") && s.contains("VITRO"), "string methods work")
  assert(xs.len() == 3 && !xs.is_empty() && m.contains_key("k") && m.len() == 1, "collections work")
  io.println("total=" + to_string(total))
  log.info("done", "computed")
  total
}
"#;
    let module = parse_module(src).expect("should parse");
    let report = run_main("comprehensive.vt", &module).expect("main should run");
    // acc: 0+1+3+4=8, k: 3, p.a: 20, p.b: 30, mv: 7, double(3): 6, min: 4, max: 2 => 80
    assert_eq!(report.return_value, Value::Int(80));
    assert_eq!(report.stdout, vec!["total=80".to_string()]);
    assert_eq!(report.logs.len(), 1);
    assert_eq!(report.logs[0].level, "info");
    assert_eq!(report.logs[0].event, "done");
    assert!(parse_json(&report.to_json()).is_ok());
    assert!(report.to_human().contains("total=80"));
}

#[test]
fn executes_golden_examples_with_mocks_and_contracts() {
    let ledger = format!(
        "{}\n{}",
        include_str!("../../../examples/ledger.vt"),
        r#"
mock db {
  fn load_account(id: AccountId) -> Result<Account, TransferErr> {
    if id == "acct_frozen_0001" {
      Ok(Account { id: id, balance: 1000, frozen: true })
    } else {
      Ok(Account { id: id, balance: 500, frozen: false })
    }
  }
  fn commit_transfer(from: AccountId, to: AccountId, amount: Money, at: Timestamp) -> Result<Receipt, TransferErr> {
    Ok(Receipt { id: "rcpt-1", from: from, to: to, amount: amount, settled_at: at })
  }
}

mock clock {
  fn now() -> Timestamp {
    1700000000
  }
}

mock audit {
  fn log(event: String, detail: String) -> Unit {
    ()
  }
}

test "ledger transfer ok and err" {
  let ok_res = transfer("acct_alice_00001", "acct_bob_0000001", 250)
  match ok_res {
    Ok(r) => assert(r.amount == 250 && r.settled_at == 1700000000, "receipt valid"),
    Err(_) => assert(false, "expected ok"),
  }
  let frozen_res = transfer("acct_frozen_0001", "acct_bob_0000001", 100)
  match frozen_res {
    Ok(_) => assert(false, "expected frozen error"),
    Err(e) => assert(format_err(e) == "acct_frozen_0001", "format_err returns id"),
  }
  let ins_res = transfer("acct_alice_00001", "acct_bob_0000001", 900)
  match ins_res {
    Ok(_) => assert(false, "expected insufficient funds"),
    Err(e) => assert(format_err(e) == "insufficient funds", "format_err returns msg"),
  }
}
"#
    );
    let m1 = parse_module(&ledger).expect("ledger + tests parse");
    let rep1 = run_tests("ledger_test.vt", &ledger, &m1, None);
    assert!(rep1.all_passed(), "{}", rep1.to_human());

    let rate_limit = format!(
        "{}\n{}",
        include_str!("../../../examples/rate_limit.vt"),
        r#"
mock clock {
  fn now_ms() -> TimestampMs {
    5000
  }
}

mock kv {
  fn get_bucket(key: ClientKey) -> Result<Option<Bucket>, LimitErr> {
    Ok(Some(Bucket { window_start_ms: 4500, count: 2 }))
  }
  fn put_bucket(key: ClientKey, bucket: Bucket) -> Result<Unit, LimitErr> {
    Ok(())
  }
}

test "rate limit allows then denies" {
  let d1 = check_limit("client-a", 5, 1000)
  match d1 {
    Ok(Decision::Allow { remaining }) => assert(remaining == 2, "remaining should be 2"),
    _ => assert(false, "expected allow"),
  }
  let d2 = check_limit("client-a", 2, 1000)
  match d2 {
    Ok(Decision::Deny { retry_after_ms }) => assert(retry_after_ms == 500, "retry_after should be 500"),
    _ => assert(false, "expected deny"),
  }
}
"#
    );
    let m2 = parse_module(&rate_limit).expect("rate_limit + tests parse");
    let rep2 = run_tests("rate_limit_test.vt", &rate_limit, &m2, None);
    assert!(rep2.all_passed(), "{}", rep2.to_human());

    let kv_store = format!(
        "{}\n{}",
        include_str!("../../../examples/kv_store.vt"),
        r#"
mock wal {
  fn append(op: String, key: Key) -> Result<Int, KvErr> {
    Ok(1)
  }
}

mock mem {
  fn get(key: Key) -> Option<Value> { Some("val") }
  fn set(key: Key, value: Value) -> Unit { () }
  fn remove(key: Key) -> Bool { true }
}

test "kv_store commands" {
  match apply_command(Command::Put { key: "k1", value: "v1" }) {
    Ok(KvResult::Stored) => assert(true, "stored"),
    _ => assert(false, "expected stored"),
  }
  match apply_command(Command::Delete("k1")) {
    Ok(KvResult::Deleted(b)) => assert(b, "deleted"),
    _ => assert(false, "expected deleted"),
  }
  match apply_command(Command::Get("k1")) {
    Ok(KvResult::Found(Some(v))) => assert(v == "val", "found"),
    _ => assert(false, "expected found"),
  }
}
"#
    );
    let m3 = parse_module(&kv_store).expect("kv_store + tests parse");
    let rep3 = run_tests("kv_store_test.vt", &kv_store, &m3, None);
    assert!(rep3.all_passed(), "{}", rep3.to_human());
}

#[test]
fn inline_mock_overrides_module_mock_and_last_wins() {
    let src = r#"
module test::mocks

capability svc {
  fn value() -> Int effects [svc.read]
}

mock svc {
  fn value() -> Int { 1 }
}

mock svc {
  fn value() -> Int { 2 }
}

fn read_svc() -> Int effects [svc.read] {
  svc.value()
}

test "module last mock wins then inline overrides" {
  assert(read_svc() == 2, "second module mock wins")
  mock svc {
    fn value() -> Int { 42 }
  }
  assert(read_svc() == 42, "inline mock overrides module mock")
  mock svc {
    fn value() -> Int { 99 }
  }
  assert(read_svc() == 99, "second inline mock overrides first")
}

test "module mock restored in next test" {
  assert(read_svc() == 2, "inline mock must not leak across tests")
}
"#;
    let module = parse_module(src).unwrap();
    let report = run_tests("mocks.vt", src, &module, None);
    assert!(report.all_passed(), "{}", report.to_human());
    assert_eq!(report.passed_count(), 2);
}

#[test]
fn enforces_refinement_types_and_contracts_at_runtime() {
    let src = r#"
module app::contracts

type Percent = Int(0..=100)
type ShortCode = String(len == 4)
type NonNeg = Int(value >= 0)

fn apply_discount(price: NonNeg, pct: Percent, code: ShortCode) -> NonNeg
  requires price >= 10
  ensures |res| res <= price
{
  price - (price * pct) / 100
}
"#;
    let module = parse_module(src).unwrap();

    // Valid call passes
    let ok = run_function(
        "contracts.vt",
        &module,
        "apply_discount",
        vec![Value::Int(200), Value::Int(25), Value::String("SAVE".into())],
    )
    .expect("valid call succeeds");
    assert_eq!(ok.return_value, Value::Int(150));

    // Refinement violation on Percent
    let err_pct = run_function(
        "contracts.vt",
        &module,
        "apply_discount",
        vec![Value::Int(200), Value::Int(120), Value::String("SAVE".into())],
    )
    .unwrap_err();
    assert_eq!(err_pct.kind, RuntimeErrorKind::RefinementViolation);

    // Refinement violation on ShortCode len
    let err_code = run_function(
        "contracts.vt",
        &module,
        "apply_discount",
        vec![Value::Int(200), Value::Int(10), Value::String("BAD".into())],
    )
    .unwrap_err();
    assert_eq!(err_code.kind, RuntimeErrorKind::RefinementViolation);

    // Precondition violation (`requires price >= 10`)
    let err_req = run_function(
        "contracts.vt",
        &module,
        "apply_discount",
        vec![Value::Int(5), Value::Int(10), Value::String("SAVE".into())],
    )
    .unwrap_err();
    assert_eq!(err_req.kind, RuntimeErrorKind::ContractViolation);
}

#[test]
fn fuzzer_passes_valid_contracts_and_detects_counterexample() {
    let src = r#"
module app::fuzz

type PosInt = Int(1..=100)
type Tag = String(len == 4)

fn safe_add(a: PosInt, b: PosInt, tag: Tag) -> Int
  requires a >= b
  ensures |res| res >= 2 && tag.len() == 4
{
  a + b
}

fn buggy_abs(x: Int) -> Int
  ensures |res| res >= 0
{
  if x > 0 { x } else { x }
}
"#;
    let dir = unique_temp_dir("fuzz");
    let module = parse_module(src).unwrap();
    let report = run_tests("fuzz.vt", src, &module, Some(&dir));

    assert!(!report.all_passed());
    assert_eq!(report.results.len(), 2);

    let safe_res = report
        .results
        .iter()
        .find(|r| r.name == "contract_fuzz::safe_add")
        .unwrap();
    assert_eq!(safe_res.kind, TestKind::PropertyTest);
    assert!(safe_res.passed);
    assert_eq!(safe_res.iterations, 24);

    let buggy_res = report
        .results
        .iter()
        .find(|r| r.name == "contract_fuzz::buggy_abs")
        .unwrap();
    assert_eq!(buggy_res.kind, TestKind::PropertyTest);
    assert!(!buggy_res.passed);
    assert!(buggy_res.counterexample.is_some());
    assert!(buggy_res.trace_json.is_some());
    assert!(buggy_res.trace_file.is_some());

    // Deterministic check: running again produces the exact same counterexample
    let report2 = run_tests("fuzz.vt", src, &module, None);
    let buggy_res2 = report2
        .results
        .iter()
        .find(|r| r.name == "contract_fuzz::buggy_abs")
        .unwrap();
    assert_eq!(buggy_res.counterexample, buggy_res2.counterexample);

    // Replay the counterexample trace
    let replay = replay_trace(buggy_res.trace_json.as_ref().unwrap(), src).unwrap();
    assert!(replay.matched);
    assert!(!replay.recorded_passed);
    assert!(!replay.replayed_passed);

    let json_str = report.to_json();
    assert!(parse_json(&json_str).is_ok());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn trace_recording_and_deterministic_replay_without_real_io() {
    let dir = unique_temp_dir("replay");
    let data_file = dir.join("input.txt");
    fs::write(&data_file, "secret-payload").unwrap();
    let data_path = data_file.to_string_lossy().replace('\\', "/");

    let src = format!(
        r#"
module app::io_trace

fn build_payload(msg: String, t: Int) -> String {{
  json.object([
    json.pair("msg", json.stringify_str(msg)),
    json.pair("ts", json.stringify_int(t))
  ])
}}

test "clock and fs trace" {{
  assert(fs.exists("{data_path}"), "file should exist")
  let content = match fs.read_text("{data_path}") {{
    Ok(s) => s,
    Err(_) => "missing",
  }}
  let now = sys_clock.now_ms()
  let out = build_payload(content, now)
  io.println(out)
  log.warn("trace.done", out)
  assert(out.contains("secret-payload"), "payload contains file content")
}}
"#
    );

    let module = parse_module(&src).unwrap();
    let report = run_tests("io_trace.vt", &src, &module, Some(&dir));
    assert!(report.all_passed(), "{}", report.to_human());

    let trace_path = dir.join("trace_clock_and_fs_trace.json");
    assert!(trace_path.exists(), "trace file should be written");
    let trace_json = fs::read_to_string(&trace_path).unwrap();

    // Delete the real file on disk! Replay must NOT touch fs or sys_clock.
    fs::remove_file(&data_file).unwrap();
    assert!(!data_file.exists());

    let replay = replay_trace(&trace_json, &src).expect("replay should succeed");
    assert!(replay.matched, "{}", replay.to_human());
    assert!(replay.recorded_passed);
    assert!(replay.replayed_passed);
    assert!(replay.events_replayed >= 4);
    assert_eq!(replay.stdout.len(), 1);
    assert!(replay.stdout[0].contains("secret-payload"));
    assert!(parse_json(&replay.to_json()).is_ok());

    // Now test divergence detection when source changes
    let modified_src = src.replace("log.warn(\"trace.done\", out)", "log.info(\"trace.changed\", out)");
    let replay_diff = replay_trace(&trace_json, &modified_src).unwrap();
    assert!(!replay_diff.matched);
    assert!(replay_diff.mismatch_reason.is_some());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn builtin_http_respond_once_and_http_get_work_together() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let server_src = format!(
        r#"
module app::srv
fn main() -> Result<String, String> effects [net.http] {{
  http.respond_once({port}, 200, "hello-from-vitro")
}}
"#
    );
    let client_src = format!(
        r#"
module app::cli
fn main() -> Result<String, String> effects [net.http] {{
  http.get("http://127.0.0.1:{port}/ping")
}}
"#
    );

    let srv_mod = parse_module(&server_src).unwrap();
    let cli_mod = parse_module(&client_src).unwrap();

    let handle = thread::spawn(move || run_main("srv.vt", &srv_mod));
    // Give the server thread a moment to bind the socket before connecting.
    thread::sleep(Duration::from_millis(40));
    let cli_rep = run_main("cli.vt", &cli_mod).expect("http.get should run");
    let srv_rep = handle.join().unwrap().expect("http.respond_once should run");

    assert_eq!(
        cli_rep.return_value,
        Value::Result(Ok(Box::new(Value::String("hello-from-vitro".into()))))
    );
    match srv_rep.return_value {
        Value::Result(Ok(inner)) => match *inner {
            Value::String(line) => assert!(line.contains("GET /ping")),
            other => panic!("unexpected inner value: {other}"),
        },
        other => panic!("unexpected server return value: {other}"),
    }
}

#[test]
fn failed_test_stores_trace_json_even_without_trace_dir() {
    let src = r#"
module app::fail_trace

capability kv {
  fn get(k: String) -> Option<String> effects [kv.read]
}

mock kv {
  fn get(k: String) -> Option<String> {
    Some("unexpected")
  }
}

test "failing test captures trace" {
  let v = kv.get("alpha")
  assert(v == None, "expected None")
}
"#;
    let module = parse_module(src).unwrap();
    let report = run_tests("fail_trace.vt", src, &module, None);
    assert!(!report.all_passed());
    assert_eq!(report.results.len(), 1);
    let case = &report.results[0];
    assert!(!case.passed);
    assert!(case.trace_file.is_none());
    let tj = case.trace_json.as_ref().expect("failed test stores trace_json");
    let replay = replay_trace(tj, src).expect("failed trace replays cleanly");
    assert!(replay.matched);
    assert!(!replay.recorded_passed);
    assert!(!replay.replayed_passed);
}

#[test]
fn fs_read_write_roundtrip() {
    let dir = unique_temp_dir("fs_rw");
    let target = dir.join("note.txt").to_string_lossy().replace('\\', "/");
    let src = format!(
        r#"
module app::fs_rw
fn main() -> Result<String, String> effects [fs.write, fs.read] {{
  fs.write_text("{target}", "vitro-fs-ok")?
  fs.read_text("{target}")
}}
"#
    );
    let module = parse_module(&src).unwrap();
    let rep = run_main("fs_rw.vt", &module).unwrap();
    assert_eq!(
        rep.return_value,
        Value::Result(Ok(Box::new(Value::String("vitro-fs-ok".into()))))
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn handles_option_try_inclusive_range_and_runtime_errors() {
    let src = r#"
module app::edge_cases

capability unmocked {
  fn ping() -> Int effects [unmocked.ping]
}

fn sum_inclusive() -> Int {
  let mut s = 0
  for i in 1..=5 {
    s = s + i
  }
  s
}

fn opt_chain(flag: Bool) -> Option<Int> {
  let x = if flag { Some(21) } else { None }?
  Some(x * 2)
}

fn div_zero() -> Int {
  10 / 0
}

fn bad_index() -> Int {
  let xs = [1, 2]
  xs[5]
}

fn call_unmocked() -> Int effects [unmocked.ping] {
  unmocked.ping()
}
"#;
    let module = parse_module(src).unwrap();

    assert_eq!(
        run_main("edge.vt", &module).unwrap_err().kind,
        RuntimeErrorKind::MissingMain
    );
    assert_eq!(
        run_function("edge.vt", &module, "sum_inclusive", vec![])
            .unwrap()
            .return_value,
        Value::Int(15)
    );
    assert_eq!(
        run_function("edge.vt", &module, "opt_chain", vec![Value::Bool(true)])
            .unwrap()
            .return_value,
        Value::Option(Some(Box::new(Value::Int(42))))
    );
    assert_eq!(
        run_function("edge.vt", &module, "opt_chain", vec![Value::Bool(false)])
            .unwrap()
            .return_value,
        Value::Option(None)
    );
    assert_eq!(
        run_function("edge.vt", &module, "div_zero", vec![])
            .unwrap_err()
            .kind,
        RuntimeErrorKind::DivisionByZero
    );
    assert_eq!(
        run_function("edge.vt", &module, "bad_index", vec![])
            .unwrap_err()
            .kind,
        RuntimeErrorKind::IndexOutOfBounds
    );
    assert_eq!(
        run_function("edge.vt", &module, "call_unmocked", vec![])
            .unwrap_err()
            .kind,
        RuntimeErrorKind::UnmockedCapability
    );
}

#[test]
fn v2_closures_generics_list_string_json_sha256_env_task_and_parse_int() {
    let src = r#"
module app::v2_features

struct Box<T> {
  value: T,
}

enum Either<L, R> {
  Left(L),
  Right(R),
}

fn identity<T>(x: T) -> T {
  x
}

fn double(n: Int) -> Int {
  n * 2
}

fn apply_twice(x: Int, f: Fn(Int) -> Int) -> Int {
  f(f(x))
}

fn make_adder(base: Int) -> Fn(Int) -> Int {
  |x| base + x
}

fn main() -> Result<Int, String> effects [env.read, clock.sleep] {
  let factor = 3
  let zero: Fn() -> Int = || 10
  let add_five = make_adder(5)
  let b = Box { value: identity(4) }
  let e: Either<Int, String> = Either::Left(b.value)
  let base_num = match e {
    Either::Left(n) => n,
    Either::Right(s) => s.len(),
  }

  let nums = [1, 2, 3, 4]
  let mapped = nums.map(|x: Int| x * factor).map(double)
  let filtered = mapped.filter(|x| x >= 12)
  let folded = filtered.fold(zero() + add_five(2), |acc, item| acc + item)

  let words = "alpha;beta;gamma".replace(";", ",").split(",")
  let joined = words.join("|")
  assert(joined == "alpha|beta|gamma", "split/replace/join work")

  let p_ok = parse_int("42")?
  let p_err = match parse_int("not_a_number") {
    Ok(_) => 0,
    Err(_) => 1,
  }

  let raw = "{\"name\":\"alice\",\"count\":7,\"flag\":true,\"nested\":{\"k\":9}}"
  let obj = json.parse_object(raw)?
  assert(obj["name"] == Some("alice"), "json parse_object string")
  assert(obj["count"] == Some("7"), "json parse_object int")
  assert(obj["flag"] == Some("true"), "json parse_object bool")
  assert(obj["nested"] == Some("{\"k\":9}"), "json parse_object nested")
  assert(json.get_str(raw, "name") == Some("alice"), "json get_str")
  assert(json.get_int(raw, "count") == Some(7), "json get_int")
  assert(json.get_str(raw, "missing") == None, "json get_str missing")

  let digest = hash.sha256("abc")
  assert(
    digest == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    "sha256 FIPS 180-4 vector"
  )

  let args = env.args()
  assert(args.len() >= 1, "env.args returns process args")
  let _maybe_missing = env.get("VITRO_UNLIKELY_MISSING_ENV_VAR_XYZ")
  task.sleep_ms(1)

  Ok(apply_twice(folded, |n| n + 1) + p_ok + p_err + base_num)
}
"#;
    let module = parse_module(src).expect("v2 features parse");
    let report = run_main("v2_features.vt", &module).expect("v2 features run");
    // mapped: [6, 12, 18, 24], filtered: [12, 18, 24] -> sum 54
    // zero() + add_five(2) = 10 + 7 = 17 => folded = 71
    // apply_twice(71, |n| n + 1) = 73; + p_ok(42) + p_err(1) + base_num(4) = 120
    assert_eq!(report.return_value, Value::Result(Ok(Box::new(Value::Int(120)))));
}

#[test]
fn http_serve_live_roundtrip() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let server_src = format!(
        r#"
module app::http_srv

fn main() -> Result<Int, String> effects [net.http] {{
  let prefix = "ok:"
  http.serve({port}, 2, |method, path| prefix + method + " " + path)
}}
"#
    );
    let client1_src = format!(
        r#"
module app::cli1
fn main() -> Result<String, String> effects [net.http] {{
  http.get("http://127.0.0.1:{port}/hello")
}}
"#
    );
    let client2_src = format!(
        r#"
module app::cli2
fn main() -> Result<String, String> effects [net.http] {{
  http.get("http://127.0.0.1:{port}/status?x=1")
}}
"#
    );

    let srv_mod = parse_module(&server_src).unwrap();
    let cli1_mod = parse_module(&client1_src).unwrap();
    let cli2_mod = parse_module(&client2_src).unwrap();

    let handle = thread::spawn(move || run_main("http_srv.vt", &srv_mod));
    thread::sleep(Duration::from_millis(50));

    let r1 = run_main("cli1.vt", &cli1_mod).expect("first http.get succeeds");
    let r2 = run_main("cli2.vt", &cli2_mod).expect("second http.get succeeds");
    let srv_rep = handle.join().unwrap().expect("http.serve finishes");

    assert_eq!(
        r1.return_value,
        Value::Result(Ok(Box::new(Value::String("ok:GET /hello".into()))))
    );
    assert_eq!(
        r2.return_value,
        Value::Result(Ok(Box::new(Value::String("ok:GET /status?x=1".into()))))
    );
    assert_eq!(
        srv_rep.return_value,
        Value::Result(Ok(Box::new(Value::Int(2))))
    );
}

#[test]
fn multi_module_program_run_tests_mocks_closures_and_replay() {
    let dir = unique_temp_dir("multi_mod");
    let src_dir = dir.join("src");
    let trace_dir = dir.join("traces");
    fs::create_dir_all(&src_dir).unwrap();

    let data_file = dir.join("payload.json");
    fs::write(&data_file, "{\"user\":\"ada\",\"score\":10}").unwrap();
    let data_path = data_file.to_string_lossy().replace('\\', "/");

    fs::write(
        dir.join("vitro.toml"),
        "[package]\nname = \"multi_app\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();

    fs::write(
        src_dir.join("models.vt"),
        r#"module models

pub type NonEmpty = String(len >= 1)

pub struct Task<T> {
  id: Int,
  title: NonEmpty,
  meta: T,
}

pub enum State {
  Todo,
  Done { points: Int },
  Failed(String),
}

pub fn apply_list(xs: List<Int>, f: Fn(Int) -> Int) -> List<Int> {
  xs.map(f)
}
"#,
    )
    .unwrap();

    fs::write(
        src_dir.join("store.vt"),
        r#"module store

import models::{Task, State}

pub capability repo {
  fn save(t: Task<String>) -> State effects [repo.write]
}

pub fn make_task(id: Int, title: String) -> Task<String> {
  Task { id: id, title: title, meta: "ready" }
}

pub fn save_via_cap(t: Task<String>) -> State effects [repo.write] {
  repo.save(t)
}
"#,
    )
    .unwrap();

    fs::write(
        src_dir.join("main.vt"),
        format!(
            r#"module main

import models
import models::{{apply_list}}
import store
import store::*

fn add_ten(n: Int) -> Int {{
  n + 10
}}

mock repo {{
  fn save(t: models::Task<String>) -> models::State {{
    models::State::Done {{ points: t.id + t.title.len() }}
  }}
}}

fn main() -> Int effects [repo.write, fs.read, env.read, io.write] {{
  let t: models::Task<String> = models::Task {{ id: 2, title: "ship", meta: "v2" }}
  let t2 = make_task(3, "ok")
  let pts = match save_via_cap(t) {{
    models::State::Todo => 0,
    models::State::Done {{ points }} => points,
    models::State::Failed(_) => -1,
  }}
  let direct = match store::repo.save(t2) {{
    models::State::Done {{ points }} => points,
    _ => 0,
  }}
  let bonus = apply_list([1, 2], add_ten).fold(0, |a, b| a + b)
  let raw = match fs.read_text("{data_path}") {{
    Ok(s) => s,
    Err(_) => "{{}}",
  }}
  let score = match json.get_int(raw, "score") {{
    Some(n) => n,
    None => 0,
  }}
  let _missing = env.get("VITRO_TEST_MISSING_KEY")
  io.println("pts=" + to_string(pts + direct + bonus + score))
  pts + direct + bonus + score
}}

test "cross module inline mock and replay" {{
  let raw = match fs.read_text("{data_path}") {{
    Ok(s) => s,
    Err(_) => "{{}}",
  }}
  let score = match json.get_int(raw, "score") {{
    Some(n) => n,
    None => 0,
  }}
  assert(score == 10, "read score from disk")
  mock repo {{
    fn save(t: models::Task<String>) -> models::State {{
      models::State::Done {{ points: 100 }}
    }}
  }}
  let t = make_task(1, "inline")
  match save_via_cap(t) {{
    models::State::Done {{ points }} => assert(points == 100, "inline mock overrides across modules"),
    _ => assert(false, "expected Done"),
  }}
  io.println("multi-test-ok")
}}
"#
        ),
    )
    .unwrap();

    let loaded = load_program(&dir).expect("multi-module program loads");
    let check_report = check_program(&loaded);
    assert!(
        check_report.is_ok() && check_report.diagnostics.is_empty(),
        "expected 0 diagnostics, got:\n{}",
        check_report.to_human()
    );

    // 1. run_program_main
    let main_rep = run_program_main(&loaded).expect("run_program_main succeeds");
    // pts: 2 + 4 = 6, direct: 3 + 2 = 5, bonus: (11 + 12) = 23, score: 10 => 44
    assert_eq!(main_rep.return_value, Value::Int(44));
    assert_eq!(main_rep.stdout, vec!["pts=44".to_string()]);

    // 2. run_program_tests with trace_dir (runs unit tests + cross-module contract fuzzing on save_via_cap)
    let test_rep = run_program_tests(&loaded, Some(&trace_dir));
    assert!(test_rep.all_passed(), "{}", test_rep.to_human());
    assert_eq!(test_rep.passed_count(), 2);
    let unit_case = test_rep
        .results
        .iter()
        .find(|r| r.name == "cross module inline mock and replay")
        .expect("unit test result present");
    assert!(test_rep
        .results
        .iter()
        .any(|r| r.name == "contract_fuzz::store::save_via_cap" && r.passed));
    let trace_json = unit_case
        .trace_json
        .as_ref()
        .expect("trace_json stored when trace_dir provided");

    // 3. Delete real file on disk and replay both test trace and main trace via replay_program_trace
    fs::remove_file(&data_file).unwrap();
    let replay_ok =
        replay_program_trace(trace_json, &loaded).expect("replay_program_trace succeeds");
    assert!(replay_ok.matched, "{}", replay_ok.to_human());
    assert!(replay_ok.recorded_passed);
    assert!(replay_ok.replayed_passed);
    assert!(replay_ok.events_replayed >= 3);
    assert_eq!(replay_ok.stdout, vec!["multi-test-ok".to_string()]);

    let main_replay =
        replay_program_trace(&main_rep.to_trace_json(), &loaded).expect("main trace replays");
    assert!(main_replay.matched, "{}", main_replay.to_human());
    assert_eq!(main_replay.replayed_outcome, "ok:44");

    // 4. Divergence detection when entry source changes
    let mut modified = loaded.clone();
    let main_src_updated = modified.modules[0]
        .source
        .replace("multi-test-ok", "multi-test-changed");
    modified.modules[0].module = parse_module(&main_src_updated).unwrap();
    modified.modules[0].source = main_src_updated;
    let replay_diff = replay_program_trace(trace_json, &modified).unwrap();
    assert!(!replay_diff.matched);
    assert!(replay_diff.mismatch_reason.is_some());

    // 5. Cross-module refinement enforcement check
    let mut bad_loaded = loaded.clone();
    let bad_main = r#"module main
import models
import store::*
fn main() -> Int {
  let _t = make_task(1, "")
  0
}
"#;
    bad_loaded.modules[0].module = parse_module(bad_main).unwrap();
    let err = run_program_main(&bad_loaded).unwrap_err();
    assert_eq!(err.kind, RuntimeErrorKind::RefinementViolation);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bundle_build_and_exec_supports_deps_and_prog_args() {
    let dir = unique_temp_dir("bundle");
    let dep_dir = dir.join("dep_math");
    let app_dir = dir.join("app");
    fs::create_dir_all(dep_dir.join("src")).unwrap();
    fs::create_dir_all(app_dir.join("src")).unwrap();

    fs::write(
        dep_dir.join("vitro.toml"),
        "[package]\nname = \"dep_math\"\nversion = \"0.0.1\"\nentry = \"src/lib.vt\"\n",
    )
    .unwrap();
    fs::write(
        dep_dir.join("src/lib.vt"),
        "module dep_math\npub fn add_bonus(x: Int) -> Int { x + 40 }\n",
    )
    .unwrap();

    fs::write(
        app_dir.join("vitro.toml"),
        "[package]\nname = \"bundle_app\"\n\n[dependencies]\ndep_math = { path = \"../dep_math\" }\n",
    )
    .unwrap();
    fs::write(
        app_dir.join("src/main.vt"),
        r#"module main

import dep_math

fn main() -> Int effects [env.read, io.write] {
  let args = env.args()
  io.println("argc=" + to_string(args.len()))
  if args.len() > 0 {
    io.println("arg0=" + args[0])
  }
  dep_math::add_bonus(args.len())
}
"#,
    )
    .unwrap();

    let loaded = load_program(&app_dir).expect("app with dep loads");
    let check_rep = check_program(&loaded);
    assert!(
        check_rep.is_ok() && check_rep.diagnostics.is_empty(),
        "expected 0 diagnostics, got:\n{}",
        check_rep.to_human()
    );

    // Direct run_program_main_with_args injects env.args()
    let direct = run_program_main_with_args(&loaded, Some(vec!["hello".into()]))
        .expect("run_program_main_with_args succeeds");
    assert_eq!(direct.return_value, Value::Int(41));
    assert_eq!(direct.stdout, vec!["argc=1".to_string(), "arg0=hello".to_string()]);

    let debug_bundle = dir.join("dist/bundle_debug");
    let release_bundle = dir.join("dist/bundle_release");
    let debug_rep = build_bundle_executable(&loaded, &debug_bundle, false).expect("debug bundle builds");
    let release_rep =
        build_bundle_executable(&loaded, &release_bundle, true).expect("release bundle builds");
    assert_eq!(debug_rep.modules_bundled, 2);
    assert_eq!(release_rep.modules_bundled, 2);
    assert!(release_rep.bundle_bytes <= debug_rep.bundle_bytes);

    let bundle_text = fs::read_to_string(&release_bundle).expect("read bundle file");
    assert!(bundle_text.starts_with("#!/bin/sh\n"));
    assert!(bundle_text.contains(BUNDLE_MARKER));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&release_bundle).unwrap().permissions().mode();
        assert_ne!(mode & 0o111, 0, "bundle should have executable bit set");
    }

    // Remove original sources before executing the bundle to confirm zero-disk-source self-containment
    fs::remove_dir_all(&app_dir).unwrap();
    fs::remove_dir_all(&dep_dir).unwrap();

    let exec_rep = exec_bundle_file(&release_bundle, &["alpha".into(), "beta".into()])
        .expect("exec_bundle_file succeeds");
    assert_eq!(exec_rep.return_value, Value::Int(42));
    assert_eq!(
        exec_rep.stdout,
        vec!["argc=2".to_string(), "arg0=alpha".to_string()]
    );

    let bad_bundle = dir.join("dist/not_a_bundle");
    fs::write(&bad_bundle, "#!/bin/sh\necho hi\n").unwrap();
    let bad_err = exec_bundle_file(&bad_bundle, &[]).expect_err("missing marker must error");
    assert_eq!(bad_err.kind, RuntimeErrorKind::ParseError);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn channel_producer_consumer_across_spawned_workers_and_close_drain() {
    let src = r#"
module app::conc_channel

fn main() -> Result<Int, String> effects [task.spawn, clock.sleep] {
  let ch: Channel<Int> = Channel::new()
  assert(ch.try_recv() == None, "empty channel try_recv returns None")

  let direct_send = ch.send(5)
  assert(direct_send == Ok(()), "direct send succeeds")
  assert(ch.try_recv() == Some(5), "try_recv drains buffered value")
  assert(ch.try_recv() == None, "channel empty again")

  let p1 = task.spawn(|| {
    let _ = ch.send(1)
    task.sleep_ms(5)
    let _ = ch.send(2)
    let _ = ch.send(3)
    3
  })

  let p2 = task.spawn(|| {
    let _ = ch.send(10)
    let _ = ch.send(20)
    task.sleep_ms(5)
    let _ = ch.send(30)
    3
  })

  let consumer = task.spawn(|| {
    let mut sum = 0
    while true {
      match ch.recv() {
        Some(v) => {
          sum = sum + v
        }
        None => break,
      }
    }
    sum
  })

  let c1 = p1.join()?
  let c2 = p2.join()?
  assert(c1 == 3 && c2 == 3, "producers sent expected counts")

  ch.close()
  let after_close = ch.send(999)
  assert(after_close == Err("channel closed"), "send on closed channel returns Err")

  let total = consumer.join()?
  assert(ch.recv() == None, "recv after close and drain returns None")
  assert(ch.try_recv() == None, "try_recv after drain returns None")
  Ok(total)
}
"#;

    let diags = vitro_check::check_source("conc_channel.vt", src);
    assert!(
        diags.is_empty(),
        "expected no check diagnostics, got: {diags:?}"
    );

    let module = parse_module(src).expect("should parse");
    let report = run_main("conc_channel.vt", &module).expect("channel test runs");
    assert_eq!(
        report.return_value,
        Value::Result(Ok(Box::new(Value::Int(66))))
    );
}

#[test]
fn task_spawn_join_success_error_and_double_join() {
    let src = r#"
module app::conc_task

fn compute_answer() -> Int {
  40 + 2
}

fn main() -> Result<Int, String> effects [task.spawn, io.write] {
  let ok_task = task.spawn(|| {
    io.println("from-worker")
    21 * 2
  })
  let fn_task = task.spawn(compute_answer)

  let v1 = ok_task.join()?
  let v2 = fn_task.join()?
  assert(v1 == 42 && v2 == 42, "both tasks returned 42")

  let second_join = ok_task.join()
  assert(second_join == Err("task already joined"), "double join returns Err")

  let failing = task.spawn(|| {
    assert(false, "worker-boom")
    1
  })
  let fail_msg = match failing.join() {
    Ok(_) => "unexpected-ok",
    Err(msg) => msg,
  }
  assert(fail_msg.contains("worker-boom"), "worker runtime error propagates via join")

  Ok(v1 + v2)
}
"#;

    let diags = vitro_check::check_source("conc_task.vt", src);
    assert!(
        diags.is_empty(),
        "expected no check diagnostics, got: {diags:?}"
    );

    let module = parse_module(src).expect("should parse");
    let report = run_main("conc_task.vt", &module).expect("task spawn/join test runs");
    assert_eq!(
        report.return_value,
        Value::Result(Ok(Box::new(Value::Int(84))))
    );
    assert_eq!(report.stdout, vec!["from-worker".to_string()]);
}

#[test]
fn task_parallel_map_preserves_exact_order_and_propagates_errors() {
    let src = r#"
module app::conc_par_map

fn transform(x: Int) -> Int effects [clock.sleep] {
  if x < 5 {
    task.sleep_ms(12)
  }
  x * 10 + 1
}

fn main() -> List<Int> effects [task.spawn, clock.sleep] {
  let empty: List<Int> = task.parallel_map([], |x: Int| x + 1)
  assert(empty.is_empty(), "empty parallel_map stays empty")

  let items = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]
  let factor = 2
  let mapped = task.parallel_map(items, |x| {
    if x % 3 == 0 {
      task.sleep_ms(8)
    }
    x * factor + 1
  })
  let via_fn = task.parallel_map([1, 2, 3, 4, 5, 6], transform)
  assert(
    via_fn == [11, 21, 31, 41, 51, 61],
    "parallel_map with fn ident preserves exact order"
  )
  mapped
}
"#;

    let diags = vitro_check::check_source("conc_par_map.vt", src);
    assert!(
        diags.is_empty(),
        "expected no check diagnostics, got: {diags:?}"
    );

    let module = parse_module(src).expect("should parse");
    let report = run_main("conc_par_map.vt", &module).expect("parallel_map runs");
    let expected: Vec<Value> = (1..=12).map(|x| Value::Int(x * 2 + 1)).collect();
    assert_eq!(report.return_value, Value::list(expected));

    let err_src = r#"
module app::conc_par_map_err

fn main() -> List<Int> effects [task.spawn] {
  task.parallel_map([1, 2, 3, 4], |x| {
    if x == 3 {
      10 / 0
    } else {
      x
    }
  })
}
"#;
    let err_diags = vitro_check::check_source("conc_par_map_err.vt", err_src);
    assert!(
        err_diags.is_empty(),
        "expected no check diagnostics, got: {err_diags:?}"
    );
    let err_mod = parse_module(err_src).expect("should parse");
    let err = run_main("conc_par_map_err.vt", &err_mod).unwrap_err();
    assert_eq!(err.kind, RuntimeErrorKind::DivisionByZero);
}

#[test]
fn concurrent_http_serve_handles_simultaneous_connections() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let src = format!(
        r#"
module app::conc_http

fn main() -> Result<String, String> effects [net.http, task.spawn, clock.sleep] {{
  let gate: Channel<Int> = Channel::new()
  let srv = task.spawn(|| {{
    http.serve({port}, 3, |method, path| {{
      if path == "/slow" {{
        let _ = gate.recv()
        "slow:" + method
      }} else if path == "/unblock" {{
        let _ = gate.send(1)
        "unblock:" + method
      }} else {{
        "fast:" + path
      }}
    }})
  }})

  task.sleep_ms(40)

  let slow_client = task.spawn(|| http.get("http://127.0.0.1:{port}/slow"))
  task.sleep_ms(25)

  let fast_resp = http.get("http://127.0.0.1:{port}/fast")?
  let unblock_resp = http.get("http://127.0.0.1:{port}/unblock")?
  let slow_inner = slow_client.join()?
  let slow_resp = slow_inner?
  let srv_inner = srv.join()?
  let served = srv_inner?

  assert(served == 3, "served 3 requests")
  Ok(fast_resp + "|" + unblock_resp + "|" + slow_resp)
}}
"#
    );

    let diags = vitro_check::check_source("conc_http.vt", &src);
    assert!(
        diags.is_empty(),
        "expected no check diagnostics, got: {diags:?}"
    );

    let module = parse_module(&src).expect("should parse");
    let report = run_main("conc_http.vt", &module).expect("concurrent http.serve runs");
    assert_eq!(
        report.return_value,
        Value::Result(Ok(Box::new(Value::String(
            "fast:/fast|unblock:GET|slow:GET".to_string()
        ))))
    );
}

#[test]
fn traits_bounded_generics_inherent_and_primitive_impls_execute_cleanly() {
    let dir = unique_temp_dir("traits_vm");
    fs::write(
        dir.join("models.vt"),
        r##"module app::models

pub trait Printable {
  fn show(self) -> String
}

pub struct Account {
  name: String,
  balance: Int,
}

impl Printable for Account {
  fn show(self) -> String {
    self.name + ":" + to_string(self.balance)
  }
}

impl Printable for Int {
  fn show(self) -> String {
    "#" + to_string(self)
  }
}

impl Account {
  pub fn bonus(self, delta: Int) -> Int {
    self.balance + delta
  }
}
"##,
    )
    .unwrap();
    fs::write(
        dir.join("main.vt"),
        r#"module app::main

import app::models::{Printable, Account}

fn format_any<T: Printable>(x: T) -> String {
  "[" + x.show() + "]"
}

fn main() -> String {
  let acc = Account { name: "alice", balance: 100 }
  format_any(acc) + "|" + format_any(42) + "|" + to_string(acc.bonus(25))
}
"#,
    )
    .unwrap();

    let loaded = load_program(&dir.join("main.vt")).expect("load trait program");
    let check_rep = check_program(&loaded);
    assert!(
        check_rep.is_ok() && check_rep.diagnostics.is_empty(),
        "expected 0 diagnostics, got:\n{}",
        check_rep.to_human()
    );

    let rep = run_program_main(&loaded).expect("trait program runs");
    assert_eq!(
        rep.return_value,
        Value::String("[alice:100]|[#42]|125".to_string())
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn async_await_timer_race_join_all_file_http_and_mocks_work_in_vm() {
    let dir = unique_temp_dir("async_io_vm");
    let test_file = dir.join("greeting.txt");
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);

    let path_str = test_file.to_string_lossy().replace('\\', "/");
    let src = format!(
        r#"module app::async_demo

trait AsyncLoader {{
  async fn load_step(self, tag: String) -> String effects [async.io]
}}

struct TagLoader {{
  delay_ms: Int,
}}

impl AsyncLoader for TagLoader {{
  async fn load_step(self, tag: String) -> String effects [async.io] {{
    async_io.sleep_ms(self.delay_ms).await
    "loaded:" + tag
  }}
}}

async fn load_pair(a: TagLoader, b: TagLoader) -> String effects [async.io] {{
  let f1 = a.load_step("alpha")
  let f2 = b.load_step("beta")
  let results = async_io.join_all([f1, f2]).await
  results.join("+")
}}

async fn main() -> Result<String, String> effects [async.io] {{
  let write_res = async_io.write_text("{path_str}", "hello-async").await
  let _ = write_res?
  let content = async_io.read_text("{path_str}").await?

  let fast = TagLoader {{ delay_ms: 5 }}.load_step("fast")
  let slow = TagLoader {{ delay_ms: 800 }}.load_step("slow")
  let winner = async_io.race([slow, fast]).await?

  let srv = async_io.http_serve({port}, 2, |method, path| method + ":" + path)
  let r1 = async_io.http_get("http://127.0.0.1:{port}/one").await?
  let r2 = async_io.http_get("http://127.0.0.1:{port}/two").await?
  let served = srv.await?
  assert(served == 2, "served 2 async HTTP requests")

  let pair = load_pair(TagLoader {{ delay_ms: 5 }}, TagLoader {{ delay_ms: 5 }}).await
  Ok(content + "|" + winner + "|" + r1 + "," + r2 + "|" + pair)
}}

test "mock async_io works cleanly" {{
  mock async_io {{
    async fn read_text(path: String) -> Result<String, String> {{
      Ok("mocked:" + path)
    }}
  }}
  let res = async_io.read_text("virtual.txt").await
  assert(res == Ok("mocked:virtual.txt"), "mocked async_io.read_text matches")
}}
"#
    );

    let diags = vitro_check::check_source("async_demo.vt", &src);
    assert!(
        diags.is_empty(),
        "expected 0 check diagnostics, got: {diags:?}"
    );

    let module = parse_module(&src).expect("should parse");
    let t0 = std::time::Instant::now();
    let rep = run_main("async_demo.vt", &module).expect("async main succeeds");
    let elapsed = t0.elapsed();
    assert!(
        elapsed.as_millis() < 500,
        "async_io.race should return fast branch without waiting 800ms for slow branch, took {elapsed:?}"
    );
    assert_eq!(
        rep.return_value,
        Value::Result(Ok(Box::new(Value::String(
            "hello-async|loaded:fast|GET:/one,GET:/two|loaded:alpha+loaded:beta".to_string()
        ))))
    );

    let test_rep = run_tests("async_demo.vt", &src, &module, None);
    assert!(test_rep.all_passed(), "{}", test_rep.to_human());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p0_json_codec_sqlite_postgres_v3_and_http_request_work() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    let dir = unique_temp_dir("p0_vm");
    let db_path = dir.join("app.db");
    let db_str = db_path.to_string_lossy().replace('\\', "/");

    // In-process pure-std PostgreSQL v3 mock server (MD5 auth + Simple Query + Extended Query).
    let pg_listener = TcpListener::bind("127.0.0.1:0").expect("bind pg mock");
    let pg_port = pg_listener.local_addr().unwrap().port();
    let pg_server = thread::spawn(move || {
        for _ in 0..4 {
            let (mut s, _) = pg_listener.accept().unwrap();
            let mut hdr = [0u8; 4];
            s.read_exact(&mut hdr).unwrap();
            let slen = i32::from_be_bytes(hdr) as usize;
            let mut sbody = vec![0u8; slen - 4];
            s.read_exact(&mut sbody).unwrap();

            // Send AuthenticationMD5Password (tag 'R', code 5, salt [1,2,3,4])
            let mut r = vec![b'R'];
            r.extend_from_slice(&12_i32.to_be_bytes());
            r.extend_from_slice(&5_i32.to_be_bytes());
            r.extend_from_slice(&[1, 2, 3, 4]);
            s.write_all(&r).unwrap();

            // Read password packet 'p'
            let mut ph = [0u8; 5];
            s.read_exact(&mut ph).unwrap();
            assert_eq!(ph[0], b'p');
            let plen = i32::from_be_bytes([ph[1], ph[2], ph[3], ph[4]]) as usize - 4;
            let mut pbody = vec![0u8; plen];
            s.read_exact(&mut pbody).unwrap();
            let pstr = String::from_utf8_lossy(&pbody);
            assert!(pstr.starts_with("md5"), "expected md5 auth hash, got {pstr}");

            // AuthOk + ReadyForQuery('I')
            s.write_all(&[b'R', 0, 0, 0, 8, 0, 0, 0, 0, b'Z', 0, 0, 0, 5, b'I'])
                .unwrap();

            let mut bound_params: Vec<String> = Vec::new();
            let mut last_sql = String::new();
            loop {
                let mut mh = [0u8; 5];
                if s.read_exact(&mut mh).is_err() {
                    break;
                }
                let tag = mh[0];
                let len = i32::from_be_bytes([mh[1], mh[2], mh[3], mh[4]]) as usize - 4;
                let mut mbody = vec![0u8; len];
                if len > 0 {
                    s.read_exact(&mut mbody).unwrap();
                }
                match tag {
                    b'Q' => {
                        last_sql = String::from_utf8_lossy(mbody.strip_suffix(&[0]).unwrap_or(&mbody)).into_owned();
                        if last_sql.to_uppercase().starts_with("SELECT") {
                            // RowDescription: 1 col "name"
                            let mut td = Vec::new();
                            td.extend_from_slice(&1_i16.to_be_bytes());
                            td.extend_from_slice(b"name\0");
                            td.extend_from_slice(&[0u8; 18]);
                            let mut tpkt = vec![b'T'];
                            tpkt.extend_from_slice(&((td.len() + 4) as i32).to_be_bytes());
                            tpkt.extend_from_slice(&td);
                            s.write_all(&tpkt).unwrap();

                            // DataRow: "alice"
                            let mut dr = Vec::new();
                            dr.extend_from_slice(&1_i16.to_be_bytes());
                            dr.extend_from_slice(&5_i32.to_be_bytes());
                            dr.extend_from_slice(b"alice");
                            let mut dpkt = vec![b'D'];
                            dpkt.extend_from_slice(&((dr.len() + 4) as i32).to_be_bytes());
                            dpkt.extend_from_slice(&dr);
                            s.write_all(&dpkt).unwrap();
                        }
                        let mut cpkt = vec![b'C'];
                        let cmsg = b"INSERT 0 1\0";
                        cpkt.extend_from_slice(&((cmsg.len() + 4) as i32).to_be_bytes());
                        cpkt.extend_from_slice(cmsg);
                        s.write_all(&cpkt).unwrap();
                        s.write_all(&[b'Z', 0, 0, 0, 5, b'I']).unwrap();
                    }
                    b'P' => {
                        let sql_end = mbody[1..].iter().position(|&b| b == 0).unwrap() + 1;
                        last_sql = String::from_utf8_lossy(&mbody[1..sql_end]).into_owned();
                    }
                    b'B' => {
                        bound_params.clear();
                        // skip portal\0 stmt\0 + fmt_count(2)
                        let p0 = mbody.iter().position(|&b| b == 0).unwrap() + 1;
                        let p1 = p0 + mbody[p0..].iter().position(|&b| b == 0).unwrap() + 1;
                        let fc = i16::from_be_bytes([mbody[p1], mbody[p1 + 1]]) as usize;
                        let mut off = p1 + 2 + fc * 2;
                        let pc = i16::from_be_bytes([mbody[off], mbody[off + 1]]) as usize;
                        off += 2;
                        for _ in 0..pc {
                            let plen = i32::from_be_bytes([mbody[off], mbody[off + 1], mbody[off + 2], mbody[off + 3]]) as usize;
                            off += 4;
                            bound_params.push(String::from_utf8_lossy(&mbody[off..off + plen]).into_owned());
                            off += plen;
                        }
                    }
                    b'E' => {
                        if last_sql.to_uppercase().starts_with("SELECT") {
                            let mut td = Vec::new();
                            td.extend_from_slice(&1_i16.to_be_bytes());
                            td.extend_from_slice(b"val\0");
                            td.extend_from_slice(&[0u8; 18]);
                            let mut tpkt = vec![b'T'];
                            tpkt.extend_from_slice(&((td.len() + 4) as i32).to_be_bytes());
                            tpkt.extend_from_slice(&td);
                            s.write_all(&tpkt).unwrap();

                            let val = bound_params.join("+");
                            let mut dr = Vec::new();
                            dr.extend_from_slice(&1_i16.to_be_bytes());
                            dr.extend_from_slice(&(val.len() as i32).to_be_bytes());
                            dr.extend_from_slice(val.as_bytes());
                            let mut dpkt = vec![b'D'];
                            dpkt.extend_from_slice(&((dr.len() + 4) as i32).to_be_bytes());
                            dpkt.extend_from_slice(&dr);
                            s.write_all(&dpkt).unwrap();
                        }
                        let mut cpkt = vec![b'C'];
                        let cmsg = b"UPDATE 2\0";
                        cpkt.extend_from_slice(&((cmsg.len() + 4) as i32).to_be_bytes());
                        cpkt.extend_from_slice(cmsg);
                        s.write_all(&cpkt).unwrap();
                    }
                    b'S' => {
                        s.write_all(&[b'Z', 0, 0, 0, 5, b'I']).unwrap();
                    }
                    b'X' => break,
                    _ => {}
                }
            }
        }
    });

    // Local HTTP test server for http.request / http.post
    let http_listener = TcpListener::bind("127.0.0.1:0").expect("bind http test");
    let http_port = http_listener.local_addr().unwrap().port();
    let http_server = thread::spawn(move || {
        let (mut s, _) = http_listener.accept().unwrap();
        let mut buf = [0u8; 1024];
        let _ = s.read(&mut buf);
        let resp = "HTTP/1.1 201 Created\r\nContent-Length: 7\r\nConnection: close\r\n\r\ncreated";
        s.write_all(resp.as_bytes()).unwrap();
    });

    let src = format!(
        r#"
module app::p0_e2e

enum Kind {{
  Auto,
  Manual(String),
}}

struct Record {{
  id: Int,
  note: Option<String>,
  tags: List<String>,
  kind: Kind,
}}

fn main() -> Result<String, String> effects [db.write, db.read, net.http] {{
  // 1. Structured JSON encode + decode::<T>
  let rec = Record {{
    id: 7,
    note: Some("ok"),
    tags: ["prod", "v1"],
    kind: Kind::Manual("cli"),
  }}
  let raw = json.encode(rec)
  let dec = json.decode::<Record>(raw)?
  assert(dec.id == 7 && dec.tags.len() == 2, "decoded record matches")
  assert(json.get_path("{{\"nested\":[{{\"k\":\"bingo\"}}]}}", "nested.0.k") == Some("bingo"), "get_path")
  assert(json.parse_list("[\"x\",1]")?.len() == 2, "parse_list")

  // 2. Real SQLite file + param escaping guard against single quotes
  let _ = sqlite.exec("{db_str}", "CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT)")?
  let ins = sqlite.exec_params(
    "{db_str}",
    "INSERT INTO users (id, name) VALUES (?, ?)",
    ["1", "O'Reilly; DROP TABLE users;--"],
  )?
  assert(ins == 1, "sqlite inserted 1 row")
  let rows = sqlite.query_params("{db_str}", "SELECT name FROM users WHERE id = ?", ["1"])?
  assert(rows.len() == 1 && rows[0]["name"] == Some("O'Reilly; DROP TABLE users;--"), "sqlite query_params")

  // 3. Postgres Wire Protocol v3.0 (MD5 auth + Simple + Extended Query)
  let pg_url = "postgres://alice:pgpass@127.0.0.1:{pg_port}/mydb"
  let p_ins = pg.exec(pg_url, "INSERT INTO items VALUES (1)")?
  let p_rows = pg.query(pg_url, "SELECT name FROM items")?
  let p_ext = pg.exec_params(pg_url, "UPDATE items SET name = ? WHERE id = ?", ["beta", "1"])?
  let p_qext = pg.query_params(pg_url, "SELECT ? || ?", ["k1", "k2"])?
  assert(p_ins == 1 && p_ext == 2, "pg affected counts")
  assert(p_rows[0]["name"] == Some("alice"), "pg simple query")
  assert(p_qext[0]["val"] == Some("k1+k2"), "pg extended query")

  // 4. http.request against live TCP server
  let hres = http.request("POST", "http://127.0.0.1:{http_port}/items", Map::new().set("X-App", "vitro"), "{{\"a\":1}}")?
  assert(hres["status"] == Some("201"), "http status")

  let p_val = match p_qext[0]["val"] {{
    Some(v) => v,
    None => "",
  }}
  let h_body = match hres["body"] {{
    Some(v) => v,
    None => "",
  }}
  Ok(dec.tags.join(",") + "|" + to_string(rows.len()) + "|" + p_val + "|" + h_body)
}}

test "mocked https request works offline" {{
  mock http {{
    fn request(method: String, url: String, headers: Map<String, String>, body: String) -> Result<Map<String, String>, String> {{
      Ok(Map::new().set("status", "200").set("body", method + ":" + url))
    }}
  }}
  let r = match http.request("GET", "https://example.com/api", Map::new(), "") {{
    Ok(m) => m,
    Err(_) => Map::new(),
  }}
  assert(r["status"] == Some("200") && r["body"] == Some("GET:https://example.com/api"), "mock https")
}}
"#
    );

    let diags = vitro_check::check_source("p0_e2e.vt", &src);
    assert!(diags.is_empty(), "diagnostics: {diags:?}");

    let module = parse_module(&src).expect("parse p0_e2e");
    let rep = run_main("p0_e2e.vt", &module).expect("run p0_e2e");
    assert_eq!(
        rep.return_value,
        Value::Result(Ok(Box::new(Value::String(
            "prod,v1|1|k1+k2|created".to_string()
        ))))
    );
    let trep = run_tests("p0_e2e.vt", &src, &module, None);
    assert!(trep.all_passed(), "{}", trep.to_human());

    pg_server.join().unwrap();
    http_server.join().unwrap();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cow_aliasing_isolation_and_linear_scale_work_in_vm() {
    let src = r#"
module cow_vm_test

fn main() -> Int {
  // List aliasing isolation
  let mut a = [1, 2, 3]
  let b = a
  a = a.push(99)
  assert(a.len() == 4 && a[3] == 99, "list push mutated a")
  assert(b.len() == 3 && b[2] == 3, "list alias b unchanged")

  // Map aliasing isolation
  let mut m1: Map<String, Int> = Map::new().set("x", 1).set("y", 2)
  let m2 = m1
  m1 = m1.set("z", 3).remove("x")
  assert(m1.len() == 2 && !m1.contains_key("x") && m1["z"] == Some(3), "map updated m1")
  assert(m2.len() == 2 && m2["x"] == Some(1) && !m2.contains_key("z"), "map alias m2 unchanged")

  // O(N) CoW scale: 10,000 list pushes + 5,000 map sets
  let mut big_list: List<Int> = []
  for i in 0..10000 {
    big_list = big_list.push(i)
  }
  assert(big_list.len() == 10000 && big_list[0] == 0 && big_list[9999] == 9999, "10k list pushes")

  let mut big_map: Map<String, Int> = Map::new()
  for k in 0..5000 {
    big_map = big_map.set("k" + to_string(k), k)
  }
  assert(big_map.len() == 5000 && big_map["k4999"] == Some(4999), "5k map sets")

  big_list.len() + big_map.len()
}
"#;

    let diags = vitro_check::check_source("cow_vm_test.vt", src);
    assert!(diags.is_empty(), "diagnostics: {diags:?}");
    let module = parse_module(src).expect("parse cow_vm_test");
    let rep = run_main("cow_vm_test.vt", &module).expect("run cow_vm_test");
    assert_eq!(rep.return_value, Value::Int(15_000));
}

#[test]
fn p2_default_methods_assoc_types_and_dyn_trait_dispatch_in_vm() {
    let src = r#"
module p2_traits_vm

pub trait Drawable {
  fn area(self) -> Int
  fn label(self) -> String {
    "area=" + to_string(self.area())
  }
}

pub trait Container {
  type Item
  fn get(self) -> Self::Item
  fn kind(self) -> String {
    "container"
  }
}

struct Rect { w: Int, h: Int }
struct Circle { r: Int }
struct Boxed { val: Int }

impl Drawable for Rect {
  fn area(self) -> Int { self.w * self.h }
}

impl Drawable for Circle {
  fn area(self) -> Int { 3 * self.r * self.r }
  fn label(self) -> String { "circle:" + to_string(self.area()) }
}

impl Container for Boxed {
  type Item = Int
  fn get(self) -> Self::Item { self.val }
}

fn first_item<T: Container>(c: T) -> T::Item {
  c.get()
}

fn sum_areas(items: List<dyn Drawable>) -> Int {
  let mut total = 0
  for item in items {
    total = total + item.area()
  }
  total
}

fn collect_labels(items: List<dyn Drawable>) -> String {
  let mut out: List<String> = []
  for item in items {
    out = out.push(item.label())
  }
  out.join("|")
}

fn main() -> String {
  let r = Rect { w: 3, h: 4 }
  let c = Circle { r: 2 }
  let shapes: List<dyn Drawable> = [r, c]
  let total = sum_areas(shapes)
  let labels = collect_labels(shapes)
  let b = Boxed { val: 7 }
  let v: Int = first_item(b)
  to_string(total) + "|" + labels + "|" + to_string(v) + "|" + b.kind()
}
"#;
    let diags = vitro_check::check_source("p2_traits_vm.vt", src);
    assert!(diags.is_empty(), "diagnostics: {diags:?}");
    let module = parse_module(src).expect("parse p2_traits_vm");
    let rep = run_main("p2_traits_vm.vt", &module).expect("run p2_traits_vm");
    assert_eq!(
        rep.return_value,
        Value::String("24|area=12|circle:12|7|container".to_string())
    );
}
