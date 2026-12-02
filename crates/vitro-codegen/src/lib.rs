mod emit;
mod prelude;

use std::env;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub use vitro_check;
pub use vitro_syntax;

pub use emit::{emit_program_rust, emit_rust};
use vitro_check::LoadedProgram;
use vitro_syntax::Module;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodegenError {
    pub message: String,
}

impl fmt::Display for CodegenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl Error for CodegenError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildReport {
    pub output_path: PathBuf,
    pub emitted_rust_bytes: usize,
}

struct TempFileGuard {
    path: PathBuf,
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

pub fn build_native_binary(
    module: &Module,
    output_path: &Path,
) -> Result<BuildReport, CodegenError> {
    let rust_src = emit_rust(module)?;
    compile_rust_to_binary(&rust_src, output_path)
}

pub fn build_program_binary(
    program: &LoadedProgram,
    output_path: &Path,
) -> Result<BuildReport, CodegenError> {
    let rust_src = emit_program_rust(program)?;
    compile_rust_to_binary(&rust_src, output_path)
}

fn compile_rust_to_binary(rust_src: &str, output_path: &Path) -> Result<BuildReport, CodegenError> {
    let emitted_rust_bytes = rust_src.len();

    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| CodegenError {
            message: format!(
                "failed to create output directory `{}`: {e}",
                parent.display()
            ),
        })?;
    }

    let tmp_path = unique_temp_rs_path();
    fs::write(&tmp_path, rust_src).map_err(|e| CodegenError {
        message: format!(
            "failed to write temporary Rust source `{}`: {e}",
            tmp_path.display()
        ),
    })?;
    let _guard = TempFileGuard {
        path: tmp_path.clone(),
    };

    let rustc_bin = resolve_rustc()?;
    let output = Command::new(&rustc_bin)
        .arg("--edition")
        .arg("2024")
        .arg("-O")
        .arg(&tmp_path)
        .arg("-o")
        .arg(output_path)
        .output()
        .map_err(|e| CodegenError {
            message: format!("failed to invoke `{}`: {e}", rustc_bin.display()),
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(CodegenError {
            message: format!(
                "rustc compilation failed ({}): {}",
                output.status,
                stderr.trim()
            ),
        });
    }

    Ok(BuildReport {
        output_path: output_path.to_path_buf(),
        emitted_rust_bytes,
    })
}

fn unique_temp_rs_path() -> PathBuf {
    let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    env::temp_dir().join(format!(
        "vitro_codegen_{}_{}_{}.rs",
        std::process::id(),
        seq,
        nanos
    ))
}

fn resolve_rustc() -> Result<PathBuf, CodegenError> {
    match Command::new("rustc").arg("--version").output() {
        Ok(out) if out.status.success() => return Ok(PathBuf::from("rustc")),
        Ok(_) => {}
        Err(err) if err.kind() != io::ErrorKind::NotFound => {}
        Err(_) => {}
    }

    if let Some(home) = env::var_os("HOME") {
        let cargo_rustc = PathBuf::from(home).join(".cargo/bin/rustc");
        if cargo_rustc.is_file() {
            return Ok(cargo_rustc);
        }
    }

    Err(CodegenError {
        message: "could not find `rustc` on PATH or in `$HOME/.cargo/bin/rustc`".to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Output;
    use vitro_check::check_source;
    use vitro_syntax::parse_module;

    fn unique_test_path(name: &str) -> PathBuf {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        env::temp_dir().join(format!(
            "vitro_codegen_test_{name}_{}_{}_{}",
            std::process::id(),
            seq,
            nanos
        ))
    }

    fn compile_and_run(src: &str, name: &str) -> Output {
        let diags = check_source("test.vt", src);
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == vitro_check::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "vitro-check errors: {errors:?}");

        let module = parse_module(src).expect("parse should succeed");
        let rust = emit_rust(&module).expect("emit_rust should succeed");

        let bin_path = unique_test_path(name);
        let _bin_guard = TempFileGuard {
            path: bin_path.clone(),
        };
        let report =
            build_native_binary(&module, &bin_path).unwrap_or_else(|e| panic!("{e}\n\n{rust}"));
        assert_eq!(report.output_path, bin_path);
        assert_eq!(report.emitted_rust_bytes, rust.len());
        assert!(bin_path.exists());

        Command::new(&bin_path)
            .output()
            .expect("compiled binary should execute")
    }

    fn compile_rlib_no_warnings(src: &str, name: &str) {
        let module = parse_module(src).expect("parse should succeed");
        let rust = emit_rust(&module).expect("emit_rust should succeed");

        let rs_path = unique_test_path(&format!("{name}.rs"));
        let rlib_path = unique_test_path(&format!("lib{name}.rlib"));
        let _rs_guard = TempFileGuard {
            path: rs_path.clone(),
        };
        let _rlib_guard = TempFileGuard {
            path: rlib_path.clone(),
        };

        fs::write(&rs_path, &rust).expect("write temp rs");
        let rustc = resolve_rustc().expect("resolve rustc");
        let out = Command::new(rustc)
            .args([
                "--edition",
                "2024",
                "--crate-type",
                "lib",
                "-D",
                "warnings",
                "-O",
            ])
            .arg(&rs_path)
            .arg("-o")
            .arg(&rlib_path)
            .output()
            .expect("invoke rustc");

        assert!(
            out.status.success(),
            "rustc failed for {name}:\nstderr: {}\n\nemitted:\n{rust}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn golden_examples_compile_warning_free_as_rust_libs() {
        compile_rlib_no_warnings(include_str!("../../../examples/ledger.vt"), "ledger");
        compile_rlib_no_warnings(include_str!("../../../examples/rate_limit.vt"), "rate_limit");
        compile_rlib_no_warnings(include_str!("../../../examples/kv_store.vt"), "kv_store");
    }

    #[test]
    fn compiles_and_runs_hello_json_and_structs() {
        let src = r#"
module demo::app

struct User {
  name: String,
  score: Int,
}

enum Status {
  Active,
  Banned(String),
  Limited { retry_ms: Int, reason: String },
}

fn describe(s: Status) -> String {
  match s {
    Status::Active => "active",
    Status::Banned(why) => "banned:" + why,
    Status::Limited { retry_ms, .. } => "limited:" + to_string(retry_ms),
  }
}

fn main() -> Unit effects [io.write] {
  let u = User { name: "alice", score: 42 }
  let payload = json.object([
    json.pair("name", json.stringify_str(u.name)),
    json.pair("score", json.stringify_int(u.score)),
    json.pair("status", json.stringify_str(describe(Status::Limited { retry_ms: 500, reason: "burst" }))),
  ])
  io.println(payload)
}
"#;
        let out = compile_and_run(src, "hello_json");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(
            stdout.trim(),
            r#"{"name":"alice","score":42,"status":"limited:500"}"#
        );
    }

    #[test]
    fn compiles_and_runs_loops_collections_and_string_methods() {
        let src = r#"
module demo::loops

fn main() -> Unit effects [io.write] {
  let mut sum = 0
  for i in 1..=5 {
    if i == 3 {
      continue
    }
    sum = sum + i
  }

  let mut xs = [10, 20]
  xs = xs.push(30)
  let mut list_sum = 0
  for x in xs {
    list_sum = list_sum + x
  }

  let mut k = 0
  while k < 10 {
    k = k + 1
    if k == 4 {
      break
    }
  }

  let mut m: Map<String, Int> = Map::new()
  m = m.set("a", 7)
  m = m.set("b", 9)
  m = m.remove("b")
  let has_a = m.contains_key("a")
  let val_a = match m["a"] {
    Some(v) => v,
    None => 0,
  }
  let s = "  Vitro Lang  ".trim().to_upper()
  let ok_str = s.starts_with("VITRO") && s.contains("LANG")

  assert(sum == 12, "for range with continue")
  assert(list_sum == 60, "list push and iterate")
  assert(xs[1] == 20 && xs.len() == 3 && !xs.is_empty(), "list index and len")
  assert(k == 4, "while break")
  assert(has_a && val_a == 7 && m.len() == 1, "map ops")
  assert(ok_str && s.len() == 10, "string methods")
  assert(min(3, 9) == 3 && max(3, 9) == 9, "min max")
  io.println("all_ok:" + to_string(sum + list_sum + val_a))
}
"#;
        let out = compile_and_run(src, "loops_collections");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "all_ok:79");
    }

    #[test]
    fn enforces_refinements_requires_and_ensures_on_early_return_and_try() {
        let src = r#"
module demo::contracts

type PosInt = Int(1..=1000)
type Tag = String(len >= 2)

fn safe_div(a: PosInt, b: Int, tag: Tag) -> Result<Int, String>
  requires a > 0
  ensures |res| match res {
    Ok(v) => v >= 0,
    Err(e) => e.len() > 0,
  }
{
  if b == 0 {
    return Err("div by zero: " + tag)
  }
  Ok(a / b)
}

fn caller(x: PosInt, y: Int) -> Result<Int, String>
  ensures |res| match res {
    Ok(v) => v >= 1,
    Err(_) => true,
  }
{
  let q = safe_div(x, y, "ok")?
  Ok(q + 1)
}

fn main() -> Unit effects [io.write] {
  let r1 = caller(10, 2)
  let r2 = caller(10, 0)
  let s1 = match r1 {
    Ok(v) => to_string(v),
    Err(e) => e,
  }
  let s2 = match r2 {
    Ok(v) => to_string(v),
    Err(e) => e,
  }
  io.println(s1 + "|" + s2)
}
"#;
        let out = compile_and_run(src, "contracts_ok");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "6|div by zero: ok"
        );
    }

    #[test]
    fn contract_violation_panics_with_non_zero_exit() {
        let src = r#"
module demo::fail_contract

fn broken(x: Int) -> Int
  requires x > 0
  ensures |res| res > 100
{
  if x == 1 {
    return 5
  }
  200
}

fn main() -> Unit {
  let _ = broken(1)
}
"#;
        let out = compile_and_run(src, "contract_panic");
        assert!(!out.status.success(), "ensures violation must panic");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("ensures contract failed"),
            "unexpected stderr: {stderr}"
        );
    }

    #[test]
    fn refinement_violation_panics_with_non_zero_exit() {
        let src = r#"
module demo::fail_refine

type AccountId = String(len == 4)

fn accept(id: AccountId) -> Unit effects [io.write] {
  io.println(id)
}

fn main() -> Unit effects [io.write] {
  accept("too_long")
}
"#;
        let out = compile_and_run(src, "refine_panic");
        assert!(!out.status.success(), "refinement violation must panic");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("refinement failed"),
            "unexpected stderr: {stderr}"
        );
    }

    #[test]
    fn compiles_and_runs_result_main_string_match_and_fs() {
        let tmp_file = unique_test_path("fs_test.txt");
        let tmp_path_escaped = tmp_file.to_string_lossy().replace('\\', "\\\\");
        let _guard = TempFileGuard {
            path: tmp_file.clone(),
        };

        let src = format!(
            r#"
module demo::fs_and_match

fn classify(cmd: String) -> String {{
  match cmd {{
    "ping" => "pong",
    "greet" => "hello",
    other => "unknown:" + other,
  }}
}}

fn main() -> Result<Unit, String> effects [fs.write, fs.read, io.write] {{
  let path = "{tmp_path_escaped}"
  fs.write_text(path, classify("ping") + "," + classify("other"))?
  let ok = fs.exists(path)
  assert(ok, "file should exist")
  let content = fs.read_text(path)?
  io.println(content)
  Ok(())
}}
"#
        );

        let out = compile_and_run(&src, "result_main");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "pong,unknown:other");
    }

    #[test]
    fn compiles_nested_string_variant_patterns_and_stdlib_caps() {
        let src = r#"
module demo::patterns_caps

enum Msg {
  Text(String),
  Num(Int),
}

fn eval_msg(m: Msg) -> Int {
  match m {
    Msg::Text("quit") => 0,
    Msg::Text(s) => s.len(),
    Msg::Num(n) => n * 2,
  }
}

fn main() -> Unit effects [io.write, clock.now, log.write] {
  let b = eval_msg(Msg::Text("quit"))
  let c = eval_msg(Msg::Text("hello"))
  let d = eval_msg(Msg::Num(7))
  let now = sys_clock.now_ms()
  assert(now > 0, "clock must be positive")
  log.info("boot", "started")
  log.warn("check", "lower=" + "ABC".to_lower())
  let xs = [10, 20, 30]
  let second = match xs.get(1) {
    Some(v) => v,
    None => 0,
  }
  io.println(to_string(b + c + d + second))
}
"#;
        let out = compile_and_run(src, "patterns_caps");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "39");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("[INFO] boot: started"));
        assert!(stderr.contains("[WARN] check: lower=abc"));
    }

    #[test]
    fn compiles_and_runs_closures_when_parsed() {
        let src = r#"
module demo::closures

fn main() -> Unit {
  let add_one = |x| x + 1
  let a = add_one(10)
  io.println(to_string(a))
}
"#;
        let module = parse_module(src).expect("parse should succeed");
        let bin_path = unique_test_path("closures");
        let _bin_guard = TempFileGuard {
            path: bin_path.clone(),
        };
        build_native_binary(&module, &bin_path).expect("build closure binary");
        let out = Command::new(&bin_path).output().expect("run binary");
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "11");
    }

    #[test]
    fn compiles_and_runs_http_respond_once_binary() {
        use std::io::{Read, Write};
        use std::net::{TcpListener, TcpStream};
        use std::thread;

        let probe = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = probe.local_addr().expect("local addr").port();
        drop(probe);

        let src = format!(
            r#"
module demo::http_srv

fn main() -> Result<Unit, String> effects [net.http, io.write] {{
  let req = http.respond_once({port}, 200, "hello_http")?
  io.println(req)
  Ok(())
}}
"#
        );
        let diags = check_source("http.vt", &src);
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == vitro_check::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "errors: {errors:?}");

        let module = parse_module(&src).expect("parse");
        let bin_path = unique_test_path("http_srv");
        let _bin_guard = TempFileGuard {
            path: bin_path.clone(),
        };
        build_native_binary(&module, &bin_path).expect("build http binary");

        let child = Command::new(&bin_path)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn server binary");

        let handle = thread::spawn(move || {
            for _ in 0..250 {
                if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
                    stream
                        .write_all(b"GET /ping HTTP/1.1\r\nHost: localhost\r\n\r\n")
                        .expect("write req");
                    let mut buf = String::new();
                    stream.read_to_string(&mut buf).expect("read resp");
                    return buf;
                }
                thread::sleep(std::time::Duration::from_millis(20));
            }
            panic!("failed to connect to http server binary");
        });

        let resp = handle.join().expect("client thread");
        let out = child.wait_with_output().expect("wait server");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(resp.contains("200 OK") && resp.ends_with("hello_http"), "resp: {resp}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "GET /ping HTTP/1.1"
        );
    }

    #[test]
    fn result_main_error_exits_nonzero() {
        let src = r#"
module demo::err_main

fn main() -> Result<Unit, String> {
  Err("boom")
}
"#;
        let out = compile_and_run(src, "err_main");
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("boom"));
    }

    #[test]
    fn compiles_and_runs_http_get_chained_alias_and_skips_test_mock() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::thread;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind port");
        let port = listener.local_addr().expect("local addr").port();

        let server_thread = thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let resp = "HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nvitro!";
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
        });

        let src = format!(
            r#"
module demo::misc

type NonNeg = Int(0..)
type SmallNonNeg = NonNeg(v <= 10)

struct Flag {{
  ok: Bool,
}}

capability ext {{
  fn ping() -> String effects [ext.ping]
}}

mock ext {{
  fn ping() -> String {{
    "mocked"
  }}
}}

fn check_small(n: SmallNonNeg) -> Bool {{
  (Flag {{ ok: n >= 0 }}).ok
}}

test "ignored in AOT" {{
  assert(check_small(5), "ok")
}}

fn main() -> Result<Unit, String> effects [net.http, io.write] {{
  assert(check_small(5), "small")
  let body = http.get("http://127.0.0.1:{port}/hello")?
  io.println(body)
  Ok(())
}}
"#
        );

        let out = compile_and_run(&src, "http_get_misc");
        server_thread.join().expect("server thread");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "vitro!");
    }

    #[test]
    fn build_native_binary_reports_rustc_error_when_missing_main() {
        let src = r#"
module demo::lib_only

fn add(a: Int, b: Int) -> Int {
  a + b
}
"#;
        let module = parse_module(src).expect("parse");
        let bin_path = unique_test_path("no_main");
        let err = build_native_binary(&module, &bin_path).expect_err("missing main must fail");
        assert!(err.message.contains("rustc compilation failed"));
    }

    struct TempDirGuard {
        path: PathBuf,
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn compiles_and_runs_generics_closures_and_list_string_builtins() {
        let src = r#"
module demo::v2_generics_closures

struct Page<T> {
  items: List<T>,
  total: Int,
}

enum Either<L, R> {
  Left(L),
  Right(R),
}

type PairList<A, B> = List<Either<A, B>>

fn identity<T>(x: T) -> T {
  x
}

fn same<T>(a: T, b: T) -> Bool {
  a == b
}

fn first_or<T>(xs: List<T>, fallback: T) -> T {
  match xs.get(0) {
    Some(v) => v,
    None => fallback,
  }
}

fn double(n: Int) -> Int {
  n * 2
}

fn apply_twice(x: Int, f: Fn(Int) -> Int) -> Int {
  f(f(x))
}

fn main() -> Result<Unit, String> effects [io.write] {
  let a = identity(21)
  assert(same(a, 21), "same generic eq")
  let p = Page { items: [a, 5], total: 2 }
  let empty_p: Page<Int> = Page { items: [], total: 0 }
  let e1: Either<Int, String> = Either::Left(p.total + empty_p.total)
  let e2: Either<Int, String> = Either::Right("ok")
  let _pairs: PairList<Int, String> = [e1, e2]
  let first = first_or(p.items, 0)

  let prefix = "tag:"
  let tagger: Fn(String) -> String = |s| prefix + s
  let f_id = identity(tagger)
  let tagged = f_id("hi")

  let xs = [1, 2, 3, 4]
  let mapped = xs.map(|n: Int| n + 1).map(double)
  let filtered = mapped.filter(|n| n >= 6)
  let sum = filtered.fold(0, |acc, item| acc + item)
  let zero: Fn() -> Int = || 1
  let applied = apply_twice(zero(), |v| v + 3)

  let words = "a;b;c".replace(";", ",").split(",")
  let joined = words.join("|")
  let parsed = parse_int("42")?

  io.println(
    prefix + to_string(first) + ":" + tagged + ":" + to_string(sum) + ":" + to_string(applied)
      + ":" + joined + ":" + to_string(parsed)
  )
  Ok(())
}
"#;
        let out = compile_and_run(src, "v2_generics_closures");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "tag:21:tag:hi:24:7:a|b|c:42"
        );
    }

    #[test]
    fn compiles_and_runs_json_hash_env_and_task_builtins() {
        let src = r#"
module demo::v2_stdlib

fn main() -> Result<Unit, String> effects [io.write, env.read, clock.sleep] {
  let digest_abc = hash.sha256("abc")
  assert(
    digest_abc == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    "sha256 abc vector"
  )
  let digest_empty = hash.sha256("")
  assert(
    digest_empty == "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "sha256 empty vector"
  )

  let raw = "{\"name\":\"alice\\n\",\"count\":42,\"ok\":true}"
  let obj = json.parse_object(raw)?
  let name_val = match json.get_str(raw, "name") {
    Some(s) => s.trim(),
    None => "missing",
  }
  let count_val = match json.get_int(raw, "count") {
    Some(n) => n,
    None => -1,
  }
  let missing_int = json.get_int(raw, "name")
  assert(
    match missing_int {
      Some(_) => false,
      None => true,
    },
    "get_int on string field returns None"
  )
  let ok_str = match obj["ok"] {
    Some(v) => v,
    None => "no",
  }

  task.sleep_ms(5)
  let args = env.args()
  assert(args.len() >= 1, "argv[0] exists")
  let env_val = match env.get("VITRO_TEST_ENV_VAR") {
    Some(v) => v,
    None => "unset",
  }

  io.println(name_val + "|" + to_string(count_val) + "|" + ok_str + "|" + env_val)
  Ok(())
}
"#;
        let diags = check_source("v2_stdlib.vt", src);
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == vitro_check::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "vitro-check errors: {errors:?}");

        let module = parse_module(src).expect("parse should succeed");
        let bin_path = unique_test_path("v2_stdlib");
        let _bin_guard = TempFileGuard {
            path: bin_path.clone(),
        };
        build_native_binary(&module, &bin_path).expect("build stdlib binary");

        let out = Command::new(&bin_path)
            .env("VITRO_TEST_ENV_VAR", "hello_env")
            .arg("--flag")
            .output()
            .expect("run stdlib binary");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "alice|42|true|hello_env"
        );
    }

    #[test]
    fn compiles_and_runs_http_serve_binary() {
        use std::io::{Read, Write};
        use std::net::{TcpListener, TcpStream};
        use std::thread;

        let probe = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = probe.local_addr().expect("local addr").port();
        drop(probe);

        let src = format!(
            r#"
module demo::http_serve

fn main() -> Result<Unit, String> effects [net.http, io.write] {{
  let prefix = "served:"
  let count = http.serve({port}, 2, |method, path| prefix + method + " " + path)?
  io.println("handled=" + to_string(count))
  Ok(())
}}
"#
        );
        let diags = check_source("http_serve.vt", &src);
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == vitro_check::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "errors: {errors:?}");

        let module = parse_module(&src).expect("parse");
        let bin_path = unique_test_path("http_serve");
        let _bin_guard = TempFileGuard {
            path: bin_path.clone(),
        };
        build_native_binary(&module, &bin_path).expect("build http.serve binary");

        let child = Command::new(&bin_path)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn server binary");

        let handle = thread::spawn(move || {
            let mut responses = Vec::new();
            for path in ["/alpha", "/beta"] {
                let mut got = None;
                for _ in 0..250 {
                    if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
                        let req = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
                        stream.write_all(req.as_bytes()).expect("write req");
                        let mut buf = String::new();
                        stream.read_to_string(&mut buf).expect("read resp");
                        got = Some(buf);
                        break;
                    }
                    thread::sleep(std::time::Duration::from_millis(20));
                }
                responses.push(got.expect("failed to connect to http.serve binary"));
            }
            responses
        });

        let resps = handle.join().expect("client thread");
        let out = child.wait_with_output().expect("wait server");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(resps[0].ends_with("served:GET /alpha"), "resp0: {}", resps[0]);
        assert!(resps[1].ends_with("served:GET /beta"), "resp1: {}", resps[1]);
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "handled=2");
    }

    #[test]
    fn compiles_and_runs_multi_file_loaded_program() {
        let proj_dir = unique_test_path("multi_proj");
        fs::create_dir_all(proj_dir.join("src")).expect("create src dir");
        let _dir_guard = TempDirGuard {
            path: proj_dir.clone(),
        };

        fs::write(
            proj_dir.join("vitro.toml"),
            "[package]\nname = \"multi_demo\"\nversion = \"0.1.0\"\n",
        )
        .expect("write manifest");

        fs::write(
            proj_dir.join("src/models.vt"),
            r#"module models

pub type NonEmpty = String(len >= 1)

pub struct Item<T> {
  name: NonEmpty,
  value: T,
}

pub enum Outcome<T> {
  Ready(T),
  Pending,
}

pub fn format_name(s: NonEmpty) -> String {
  "[" + s + "]"
}
"#,
        )
        .expect("write models.vt");

        fs::write(
            proj_dir.join("src/ops.vt"),
            r#"module ops

import models::{Item, Outcome}

pub fn wrap_ready<T>(name: String, value: T) -> Outcome<Item<T>> {
  Outcome::Ready(Item { name: name, value: value })
}

pub fn bonus(n: Int) -> Int {
  n + 10
}
"#,
        )
        .expect("write ops.vt");

        fs::write(
            proj_dir.join("src/main.vt"),
            r#"module main

import models
import ops::*

fn main() -> Result<Unit, String> effects [io.write] {
  let out: models::Outcome<models::Item<Int>> = wrap_ready("widget", 5)
  let val = match out {
    models::Outcome::Ready(it) => models::format_name(it.name) + ":" + to_string(it.value),
    models::Outcome::Pending => "pending",
  }
  let nums = [1, 2].map(bonus)
  let total = nums.fold(0, |a, b| a + b)
  io.println(val + ":" + to_string(total))
  Ok(())
}
"#,
        )
        .expect("write main.vt");

        let program = vitro_check::load_program(&proj_dir).expect("load_program should succeed");
        let check_report = vitro_check::check_program(&program);
        assert!(
            check_report.is_ok() && check_report.diagnostics.is_empty(),
            "check_program failed:\n{}",
            check_report.to_human()
        );

        let rust_src = emit_program_rust(&program).expect("emit_program_rust should succeed");
        let bin_path = unique_test_path("multi_proj_bin");
        let _bin_guard = TempFileGuard {
            path: bin_path.clone(),
        };
        let build_report = build_program_binary(&program, &bin_path)
            .unwrap_or_else(|e| panic!("{e}\n\n{rust_src}"));
        assert_eq!(build_report.output_path, bin_path);
        assert_eq!(build_report.emitted_rust_bytes, rust_src.len());

        let out = Command::new(&bin_path).output().expect("run multi binary");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "[widget]:5:23"
        );
    }

    #[test]
    fn compiles_and_runs_task_spawn_channel_producer_consumer_and_join() {
        let src = r#"
module demo::concurrency_spawn_channel

struct HandlePair {
  worker: Task<Int>,
  ch: Channel<Int>,
}

fn main() -> Result<Unit, String> effects [task.spawn, clock.sleep, io.write] {
  let ch: Channel<Int> = Channel::new()
  let empty_peek = ch.try_recv()
  assert(
    match empty_peek {
      Some(_) => false,
      None => true,
    },
    "empty channel try_recv should be None"
  )

  let ch_inferred = Channel::new()
  ch_inferred.send("ready")?
  let peeked = match ch_inferred.try_recv() {
    Some(s) => s,
    None => "missing",
  }
  assert(peeked == "ready", "inferred channel try_recv")
  ch_inferred.close()
  let send_closed = ch_inferred.send("late")
  assert(
    match send_closed {
      Ok(_) => false,
      Err(_) => true,
    },
    "send on closed channel must error"
  )

  let p1 = task.spawn(|| {
    let mut i = 1
    while i <= 5 {
      let _ = ch.send(i)
      i = i + 1
    }
    5
  })
  let p2 = task.spawn(|| {
    task.sleep_ms(5)
    let mut i = 6
    while i <= 10 {
      let _ = ch.send(i)
      i = i + 1
    }
    5
  })

  let consumer = task.spawn(|| {
    let mut sum = 0
    let mut running = true
    while running {
      match ch.recv() {
        Some(v) => {
          sum = sum + v
        },
        None => {
          running = false
        },
      }
    }
    sum
  })

  let c1 = p1.join()?
  let c2 = p2.join()?
  ch.close()
  let total = consumer.join()?
  assert(c1 == 5 && c2 == 5, "producer counts")
  assert(total == 55, "consumer received all 1..=10")

  let double_join = match p1.join() {
    Ok(_) => "unexpected_ok",
    Err(msg) => msg,
  }
  assert(double_join == "task already joined", "double join message")

  let panic_task = task.spawn(|| {
    assert(false, "worker_boom")
    1
  })
  let panic_err = match panic_task.join() {
    Ok(_) => "no_err",
    Err(e) => e,
  }
  assert(panic_err.contains("worker_boom"), "panic converted to Err")

  let dummy_t = task.spawn(|| 99)
  let pair1 = HandlePair { worker: dummy_t, ch: ch }
  let pair2 = pair1
  assert(pair1 == pair2, "struct with Task and Channel supports PartialEq")
  let dummy_val = pair1.worker.join()?

  io.println("spawn_ok:" + to_string(total) + ":" + to_string(dummy_val) + ":" + peeked)
  Ok(())
}
"#;
        let out = compile_and_run(src, "conc_spawn_channel");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "spawn_ok:55:99:ready"
        );
    }

    #[test]
    fn compiles_and_runs_task_parallel_map_ordering_and_generics() {
        let src = r#"
module demo::concurrency_pmap

fn par_apply<T, R>(xs: List<T>, f: Fn(T) -> R) -> List<R> effects [task.spawn] {
  task.parallel_map(xs, f)
}

fn square(n: Int) -> Int {
  n * n
}

fn main() -> Result<Unit, String> effects [task.spawn, clock.sleep, io.write] {
  let empty: List<Int> = []
  let empty_out = task.parallel_map(empty, square)
  assert(empty_out.len() == 0, "empty parallel_map")

  let single = task.parallel_map([7], square)
  assert(single.len() == 1 && single[0] == 49, "single parallel_map")

  let mut inputs: List<Int> = []
  for i in 0..16 {
    inputs = inputs.push(i)
  }

  let scale = 10
  let ordered = task.parallel_map(inputs, |idx| {
    task.sleep_ms((16 - idx) * 2)
    idx * scale + 1
  })
  assert(ordered.len() == 16, "ordered len")
  for i in 0..16 {
    assert(ordered[i] == i * 10 + 1, "exact original index order")
  }

  let generic_mapped = par_apply([2, 3, 4], square)
  let joined = generic_mapped.map(|v| to_string(v)).join(",")
  io.println(joined + "|" + to_string(ordered[15]))
  Ok(())
}
"#;
        let out = compile_and_run(src, "conc_pmap");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "4,9,16|151");
    }

    #[test]
    fn compiles_and_runs_concurrent_http_serve_simultaneous_requests() {
        use std::io::{Read, Write};
        use std::net::{TcpListener, TcpStream};
        use std::thread;

        let probe = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = probe.local_addr().expect("local addr").port();
        drop(probe);

        let src = format!(
            r#"
module demo::http_serve_concurrent

fn main() -> Result<Unit, String> effects [net.http, io.write] {{
  let req_ch: Channel<String> = Channel::new()
  let ack_ch: Channel<String> = Channel::new()
  let count = http.serve({port}, 4, |method, path| {{
    match path {{
      "/first" => {{
        let _ = req_ch.send("ping")
        let ack = match ack_ch.recv() {{
          Some(v) => v,
          None => "closed",
        }}
        method + ":" + path + ":" + ack
      }},
      "/second" => {{
        let msg = match req_ch.recv() {{
          Some(v) => v,
          None => "closed",
        }}
        let _ = ack_ch.send("pong")
        method + ":" + path + ":" + msg
      }},
      other => method + ":" + other,
    }}
  }})?
  io.println("handled=" + to_string(count))
  Ok(())
}}
"#
        );
        let diags = check_source("http_serve_concurrent.vt", &src);
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == vitro_check::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "errors: {errors:?}");

        let module = parse_module(&src).expect("parse");
        let bin_path = unique_test_path("http_serve_concurrent");
        let _bin_guard = TempFileGuard {
            path: bin_path.clone(),
        };
        build_native_binary(&module, &bin_path).expect("build concurrent http.serve binary");

        let child = Command::new(&bin_path)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn server binary");

        let send_request = |path: &'static str| {
            thread::spawn(move || {
                for _ in 0..250 {
                    if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) {
                        let req = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
                        stream.write_all(req.as_bytes()).expect("write req");
                        let mut buf = String::new();
                        stream.read_to_string(&mut buf).expect("read resp");
                        return buf;
                    }
                    thread::sleep(std::time::Duration::from_millis(20));
                }
                panic!("failed to connect for {path}");
            })
        };

        let h1 = send_request("/first");
        let h2 = send_request("/second");
        let h3 = send_request("/third");
        let h4 = send_request("/fourth");

        let r1 = h1.join().expect("client 1");
        let r2 = h2.join().expect("client 2");
        let r3 = h3.join().expect("client 3");
        let r4 = h4.join().expect("client 4");

        let out = child.wait_with_output().expect("wait server");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(r1.ends_with("GET:/first:pong"), "r1: {r1}");
        assert!(r2.ends_with("GET:/second:ping"), "r2: {r2}");
        assert!(r3.ends_with("GET:/third"), "r3: {r3}");
        assert!(r4.ends_with("GET:/fourth"), "r4: {r4}");
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "handled=4");
    }

    #[test]
    fn concurrency_module_and_shadowed_task_compile_warning_free() {
        let conc_src = r#"
module demo::conc_warn_free

pub fn run(xs: List<Int>) -> Result<Int, String> effects [task.spawn] {
  let ch: Channel<Int> = Channel::new()
  let t = task.spawn(|| {
    let _ = ch.send(42)
    ch.close()
    1
  })
  let mapped = task.parallel_map(xs, |x| x + 1)
  let first = match ch.recv() {
    Some(v) => v,
    None => 0,
  }
  let j = t.join()?
  Ok(first + j + mapped.len())
}
"#;
        compile_rlib_no_warnings(conc_src, "conc_warn_free");

        let shadowed_src = r#"
module demo::shadowed_task

pub struct Task {
  id: Int,
  label: String,
}

pub fn make_task(id: Int) -> Task {
  Task { id: id, label: "ok" }
}
"#;
        compile_rlib_no_warnings(shadowed_src, "shadowed_task");
    }

    #[test]
    fn compiles_and_runs_traits_bounded_generics_and_multimodule_impls() {
        let dir = unique_test_path("cg_traits");
        let _dir_guard = TempDirGuard { path: dir.clone() };
        fs::create_dir_all(&dir).unwrap();

        fs::write(
            dir.join("models.vt"),
            r##"module app::models

pub trait Showable {
  fn show(self) -> String
}

pub trait HasLen {
  fn get(self, idx: Int) -> Option<String>
}

pub struct Order {
  id: Int,
  note: String,
}

impl Showable for Order {
  fn show(self) -> String {
    self.note + ":" + to_string(self.id)
  }
}

impl HasLen for Order {
  fn get(self, idx: Int) -> Option<String> {
    if idx == 0 {
      Some(self.note)
    } else {
      None
    }
  }
}

impl Showable for Int {
  fn show(self) -> String {
    "#" + to_string(self)
  }
}

impl Order {
  pub fn double_id(self) -> Int {
    self.id * 2
  }
}
"##,
        )
        .unwrap();

        fs::write(
            dir.join("main.vt"),
            r#"module app::main

import app::models::{Showable, Order}

fn wrap_show<T: Showable>(x: T) -> String {
  "[" + x.show() + "]"
}

fn main() -> Result<Unit, String> effects [io.write] {
  let ord = Order { id: 7, note: "pay" }
  let g = match ord.get(0) {
    Some(s) => s,
    None => "none",
  }
  io.println(wrap_show(ord) + "|" + wrap_show(9) + "|" + to_string(ord.double_id()) + "|" + g)
  Ok(())
}
"#,
        )
        .unwrap();

        let loaded = vitro_check::load_program(&dir.join("main.vt")).expect("load trait program");
        let rep = vitro_check::check_program(&loaded);
        assert!(rep.is_ok(), "check errors:\n{}", rep.to_human());

        let bin_path = unique_test_path("cg_traits_bin");
        let _bin_guard = TempFileGuard {
            path: bin_path.clone(),
        };
        build_program_binary(&loaded, &bin_path).expect("build traits binary");
        let out = Command::new(&bin_path).output().expect("run traits binary");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "[pay:7]|[#9]|14|pay"
        );
    }

    #[test]
    fn compiles_and_runs_async_await_and_async_io_binary() {
        use std::net::TcpListener;

        let dir = unique_test_path("cg_async");
        let _dir_guard = TempDirGuard { path: dir.clone() };
        fs::create_dir_all(&dir).unwrap();
        let txt_path = dir.join("native_async.txt");
        let path_str = txt_path.to_string_lossy().replace('\\', "/");

        let probe = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        let port = probe.local_addr().expect("local addr").port();
        drop(probe);

        let src = format!(
            r#"
module demo::async_native

trait AsyncWorker {{
  async fn run(self, name: String) -> String effects [async.io]
}}

struct DelayWorker {{
  ms: Int,
}}

impl AsyncWorker for DelayWorker {{
  async fn run(self, name: String) -> String effects [async.io] {{
    async_io.sleep_ms(self.ms).await
    "ok:" + name
  }}
}}

async fn main() -> Result<Unit, String> effects [async.io, io.write] {{
  let _ = async_io.write_text("{path_str}", "native-io").await?
  let content = async_io.read_text("{path_str}").await?

  let fast = DelayWorker {{ ms: 5 }}.run("fast")
  let slow = DelayWorker {{ ms: 800 }}.run("slow")
  let winner = async_io.race([slow, fast]).await?

  let pair = async_io.join_all([
    DelayWorker {{ ms: 5 }}.run("a"),
    DelayWorker {{ ms: 5 }}.run("b"),
  ]).await

  let srv = async_io.http_serve({port}, 2, |m, p| m + ":" + p)
  let r1 = async_io.http_get("http://127.0.0.1:{port}/alpha").await?
  let r2 = async_io.http_get("http://127.0.0.1:{port}/beta").await?
  let served = srv.await?
  assert(served == 2, "served 2")

  io.println(content + "|" + winner + "|" + pair.join("+") + "|" + r1 + "," + r2)
  Ok(())
}}
"#
        );

        let diags = check_source("async_native.vt", &src);
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == vitro_check::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "errors: {errors:?}");

        let t0 = std::time::Instant::now();
        let out = compile_and_run(&src, "async_native");
        let elapsed = t0.elapsed();
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "native-io|ok:fast|ok:a+ok:b|GET:/alpha,GET:/beta"
        );
        let _ = elapsed;
    }

    #[test]
    fn compiles_and_runs_p0_json_codec_sqlite_and_postgres() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::thread;

        let dir = std::env::temp_dir().join(format!("vitro_p0_native_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let db_path = dir.join("native.db");
        let db_str = db_path.to_string_lossy().replace('\\', "/");

        let pg_listener = TcpListener::bind("127.0.0.1:0").expect("bind pg");
        let pg_port = pg_listener.local_addr().unwrap().port();
        let pg_srv = thread::spawn(move || {
            for _ in 0..2 {
                let (mut s, _) = pg_listener.accept().unwrap();
                let mut hdr = [0u8; 4];
                s.read_exact(&mut hdr).unwrap();
                let slen = i32::from_be_bytes(hdr) as usize;
                let mut sbody = vec![0u8; slen - 4];
                s.read_exact(&mut sbody).unwrap();

                s.write_all(&[b'R', 0, 0, 0, 8, 0, 0, 0, 0, b'Z', 0, 0, 0, 5, b'I'])
                    .unwrap();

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
                            let sql = String::from_utf8_lossy(
                                mbody.strip_suffix(&[0]).unwrap_or(&mbody),
                            )
                            .into_owned();
                            if sql.to_uppercase().starts_with("SELECT") {
                                let mut td = Vec::new();
                                td.extend_from_slice(&1_i16.to_be_bytes());
                                td.extend_from_slice(b"msg\0");
                                td.extend_from_slice(&[0u8; 18]);
                                let mut tpkt = vec![b'T'];
                                tpkt.extend_from_slice(&((td.len() + 4) as i32).to_be_bytes());
                                tpkt.extend_from_slice(&td);
                                s.write_all(&tpkt).unwrap();

                                let mut dr = Vec::new();
                                dr.extend_from_slice(&1_i16.to_be_bytes());
                                dr.extend_from_slice(&5_i32.to_be_bytes());
                                dr.extend_from_slice(b"pg-ok");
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
                        b'X' => break,
                        _ => {}
                    }
                }
            }
        });

        let src = format!(
            r#"
module demo::p0_native

enum Status {{
  Ok,
  Code(Int),
}}

struct Payload {{
  id: Int,
  note: Option<String>,
  status: Status,
}}

fn main() -> Result<Unit, String> effects [db.write, db.read, io.write] {{
  let p = Payload {{ id: 9, note: None, status: Status::Code(201) }}
  let raw = json.encode(p)
  let back = json.decode::<Payload>(raw)?
  assert(back.id == 9, "native json decode id")

  let _ = sqlite.exec("{db_str}", "CREATE TABLE items(id INT, label TEXT)")?
  let n = sqlite.exec_params("{db_str}", "INSERT INTO items VALUES(?, ?)", ["9", "hi'native"])?
  let rows = sqlite.query_params("{db_str}", "SELECT label FROM items WHERE id = ?", ["9"])?

  let pg_url = "postgres://postgres@127.0.0.1:{pg_port}/db"
  let pn = pg.exec(pg_url, "INSERT INTO t VALUES (1)")?
  let prows = pg.query(pg_url, "SELECT msg FROM t")?

  let lbl = match rows[0]["label"] {{
    Some(v) => v,
    None => "",
  }}
  let pg_msg = match prows[0]["msg"] {{
    Some(v) => v,
    None => "",
  }}
  io.println(to_string(n) + "|" + lbl + "|" + to_string(pn) + "|" + pg_msg)
  Ok(())
}}
"#
        );

        let diags = check_source("p0_native.vt", &src);
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == vitro_check::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "errors: {errors:?}");

        let out = compile_and_run(&src, "p0_native");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "1|hi'native|1|pg-ok"
        );
        pg_srv.join().unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn compiles_and_runs_cow_aliasing_and_linear_scale() {
        let src = r#"
module cow_native_test

fn main() -> Int effects [io.write] {
  let mut a = [1, 2, 3]
  let b = a
  a = a.push(99)
  assert(a.len() == 4 && a[3] == 99, "list push mutated a")
  assert(b.len() == 3 && b[2] == 3, "list alias b unchanged")

  let mut m1: Map<String, Int> = Map::new().set("x", 1).set("y", 2)
  let m2 = m1
  m1 = m1.set("z", 3).remove("x")
  assert(m1.len() == 2 && !m1.contains_key("x") && m1["z"] == Some(3), "map updated m1")
  assert(m2.len() == 2 && m2["x"] == Some(1) && !m2.contains_key("z"), "map alias m2 unchanged")

  let mut big_list: List<Int> = []
  for i in 0..10000 {
    big_list = big_list.push(i)
  }
  assert(big_list.len() == 10000 && big_list[9999] == 9999, "10k list pushes")

  let mut big_map: Map<String, Int> = Map::new()
  for k in 0..5000 {
    big_map = big_map.set("k" + to_string(k), k)
  }
  assert(big_map.len() == 5000 && big_map["k4999"] == Some(4999), "5k map sets")

  io.println(to_string(big_list.len()) + "|" + to_string(big_map.len()))
  0
}
"#;
        let diags = check_source("cow_native_test.vt", src);
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == vitro_check::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "errors: {errors:?}");

        let out = compile_and_run(src, "cow_native_test");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "10000|5000");
    }

    #[test]
    fn compiles_and_runs_p2_default_trait_methods_assoc_types_and_dyn_trait() {
        let src = r#"
module p2_traits_native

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

fn main() -> Int effects [io.write] {
  let r = Rect { w: 3, h: 4 }
  let c = Circle { r: 2 }
  let d_single: dyn Drawable = r
  let mut shapes: List<dyn Drawable> = [r, c]
  shapes = shapes.push(Rect { w: 2, h: 5 })
  shapes = shapes.push(d_single)

  let mut labels: List<String> = []
  for item in shapes {
    labels = labels.push(item.label())
  }

  let b = Boxed { val: 7 }
  let v: Int = first_item(b)
  io.println(to_string(sum_areas(shapes)) + "|" + labels.join(",") + "|" + to_string(v) + "|" + b.kind())
  0
}
"#;
        let diags = check_source("p2_traits_native.vt", src);
        let errors: Vec<_> = diags
            .iter()
            .filter(|d| d.severity == vitro_check::Severity::Error)
            .collect();
        assert!(errors.is_empty(), "errors: {errors:?}");

        let out = compile_and_run(src, "p2_traits_native");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "46|area=12,circle:12,area=10,area=12|7|container"
        );
    }
}
