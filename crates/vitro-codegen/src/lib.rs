mod emit;
mod prelude;

use std::env;
use std::error::Error;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

pub use vitro_check;
pub use vitro_syntax;

pub use emit::{
    EmittedProgramFiles, emit_module_files, emit_prelude_rust, emit_program_files,
    emit_program_rust, emit_rust,
};
use vitro_check::{LoadedModule, LoadedProgram};
use vitro_syntax::Module;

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
    pub cached: bool,
    pub prelude_cached: bool,
    pub cache_dir: Option<PathBuf>,
}

pub fn build_native_binary(
    module: &Module,
    output_path: &Path,
) -> Result<BuildReport, CodegenError> {
    let synthetic = LoadedProgram {
        manifest: None,
        root_dir: PathBuf::new(),
        entry_module: module.path.clone(),
        modules: vec![LoadedModule {
            path: module.path.clone(),
            file: String::new(),
            source: String::new(),
            module: module.clone(),
        }],
        dependencies: Vec::new(),
        import_edges: vec![Default::default()],
    };
    build_program_binary(&synthetic, output_path)
}

pub fn build_program_binary(
    program: &LoadedProgram,
    output_path: &Path,
) -> Result<BuildReport, CodegenError> {
    if program.modules.is_empty() {
        return Err(CodegenError {
            message: "cannot build native binary for empty LoadedProgram".to_string(),
        });
    }

    let (rustc_bin, rustc_version) = resolve_rustc_with_version()?;
    let prelude_rs = emit_prelude_rust();
    let prelude_digest = compute_prelude_digest(&prelude_rs, &rustc_version);
    let prelude_hash = &prelude_digest[..24];

    let input_digest = compute_program_digest(program, &prelude_digest);
    let output_hash = compute_output_path_hash(output_path);
    let dir_hash_full = sha256_hex(format!("{input_digest}:{output_hash}").as_bytes());
    let dir_hash = &dir_hash_full[..24];

    let base_target = if program.manifest.is_some() && !program.root_dir.as_os_str().is_empty() {
        program.root_dir.join("target").join("vitro-native")
    } else {
        PathBuf::from("target").join("vitro-native")
    };
    let raw_prelude_dir = base_target.join(format!("prelude-{prelude_hash}"));
    let prelude_dir = std::path::absolute(&raw_prelude_dir).unwrap_or(raw_prelude_dir);
    let prelude_rlib_path = prelude_dir.join("libvitro_prelude.rlib");
    let prelude_stamp_path = prelude_dir.join(".prelude_stamp");

    let raw_cache_dir = base_target.join(dir_hash);
    let cache_dir = std::path::absolute(&raw_cache_dir).unwrap_or(raw_cache_dir);
    let stamp_path = cache_dir.join(".build_stamp");

    if output_path.is_file()
        && cache_dir.join("main.rs").is_file()
        && let Some(emitted_rust_bytes) = read_matching_stamp(&stamp_path, &input_digest, &output_hash)
    {
        let prelude_ready = prelude_rlib_path.is_file()
            && read_matching_prelude_stamp(&prelude_stamp_path, &prelude_digest);
        return Ok(BuildReport {
            output_path: output_path.to_path_buf(),
            emitted_rust_bytes,
            cached: true,
            prelude_cached: prelude_ready,
            cache_dir: Some(cache_dir),
        });
    }

    let emitted = emit_program_files(program)?;
    let emitted_rust_bytes = emitted.total_bytes();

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

    let (_, prelude_cached) = ensure_prelude_rlib(
        &prelude_dir,
        &prelude_rs,
        &prelude_digest,
        &rustc_bin,
    )?;

    let incremental_dir = cache_dir.join("incremental");
    fs::create_dir_all(&incremental_dir).map_err(|e| CodegenError {
        message: format!(
            "failed to create native build cache directory `{}`: {e}",
            incremental_dir.display()
        ),
    })?;

    let _ = fs::remove_file(&stamp_path);

    for (mod_file, mod_src) in &emitted.modules {
        write_if_changed(&cache_dir.join(mod_file), mod_src)?;
    }
    let main_rs_path = cache_dir.join("main.rs");
    write_if_changed(&main_rs_path, &emitted.main_rs)?;

    let output = Command::new(&rustc_bin)
        .arg("--edition")
        .arg("2024")
        .arg("-O")
        .arg("-C")
        .arg(format!("incremental={}", incremental_dir.display()))
        .arg("--extern")
        .arg(format!("vitro_prelude={}", prelude_rlib_path.display()))
        .arg(&main_rs_path)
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

    let stamp_body = format!("{input_digest}\n{output_hash}\n{emitted_rust_bytes}\n");
    fs::write(&stamp_path, stamp_body).map_err(|e| CodegenError {
        message: format!(
            "failed to write native build stamp `{}`: {e}",
            stamp_path.display()
        ),
    })?;

    Ok(BuildReport {
        output_path: output_path.to_path_buf(),
        emitted_rust_bytes,
        cached: false,
        prelude_cached,
        cache_dir: Some(cache_dir),
    })
}

fn ensure_prelude_rlib(
    prelude_dir: &Path,
    prelude_rs: &str,
    prelude_digest: &str,
    rustc_bin: &Path,
) -> Result<(PathBuf, bool), CodegenError> {
    static PRELUDE_BUILD_LOCK: Mutex<()> = Mutex::new(());
    let _guard = PRELUDE_BUILD_LOCK
        .lock()
        .unwrap_or_else(|p| p.into_inner());

    let prelude_rs_path = prelude_dir.join("prelude.rs");
    let prelude_rlib_path = prelude_dir.join("libvitro_prelude.rlib");
    let prelude_stamp_path = prelude_dir.join(".prelude_stamp");

    if prelude_rlib_path.is_file()
        && prelude_rs_path.is_file()
        && read_matching_prelude_stamp(&prelude_stamp_path, prelude_digest)
    {
        return Ok((prelude_rlib_path, true));
    }

    fs::create_dir_all(prelude_dir).map_err(|e| CodegenError {
        message: format!(
            "failed to create prelude cache directory `{}`: {e}",
            prelude_dir.display()
        ),
    })?;
    let _ = fs::remove_file(&prelude_stamp_path);
    write_if_changed(&prelude_rs_path, prelude_rs)?;

    let tmp_rlib = prelude_dir.join(format!(
        "libvitro_prelude.rlib.tmp.{}",
        std::process::id()
    ));
    let output = Command::new(rustc_bin)
        .arg("--edition")
        .arg("2024")
        .arg("--crate-type=rlib")
        .arg("--crate-name=vitro_prelude")
        .arg("-O")
        .arg(&prelude_rs_path)
        .arg("-o")
        .arg(&tmp_rlib)
        .output()
        .map_err(|e| CodegenError {
            message: format!("failed to invoke `{}` for prelude rlib: {e}", rustc_bin.display()),
        })?;

    if !output.status.success() {
        let _ = fs::remove_file(&tmp_rlib);
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(CodegenError {
            message: format!(
                "rustc prelude compilation failed ({}): {}",
                output.status,
                stderr.trim()
            ),
        });
    }

    fs::rename(&tmp_rlib, &prelude_rlib_path).map_err(|e| CodegenError {
        message: format!(
            "failed to finalize prelude rlib `{}`: {e}",
            prelude_rlib_path.display()
        ),
    })?;
    fs::write(&prelude_stamp_path, format!("{prelude_digest}\n")).map_err(|e| CodegenError {
        message: format!(
            "failed to write prelude stamp `{}`: {e}",
            prelude_stamp_path.display()
        ),
    })?;

    Ok((prelude_rlib_path, false))
}

fn read_matching_prelude_stamp(stamp_path: &Path, prelude_digest: &str) -> bool {
    fs::read_to_string(stamp_path)
        .map(|s| s.trim() == prelude_digest)
        .unwrap_or(false)
}

fn compute_prelude_digest(prelude_rs: &str, rustc_version: &str) -> String {
    let mut buf = String::with_capacity(prelude_rs.len() + rustc_version.len() + 32);
    buf.push_str("vitro-prelude-rlib-v1\0");
    buf.push_str(rustc_version);
    buf.push('\0');
    buf.push_str(prelude_rs);
    sha256_hex(buf.as_bytes())
}

fn write_if_changed(path: &Path, content: &str) -> Result<(), CodegenError> {
    if let Ok(existing) = fs::read_to_string(path)
        && existing == content
    {
        return Ok(());
    }
    fs::write(path, content).map_err(|e| CodegenError {
        message: format!("failed to write Rust source `{}`: {e}", path.display()),
    })
}

fn read_matching_stamp(stamp_path: &Path, input_digest: &str, output_hash: &str) -> Option<usize> {
    let raw = fs::read_to_string(stamp_path).ok()?;
    let mut lines = raw.lines();
    let recorded_input = lines.next()?;
    let recorded_output = lines.next()?;
    let recorded_bytes: usize = lines.next()?.parse().ok()?;
    if recorded_input == input_digest && recorded_output == output_hash {
        Some(recorded_bytes)
    } else {
        None
    }
}

fn compute_output_path_hash(output_path: &Path) -> String {
    let abs = std::path::absolute(output_path).unwrap_or_else(|_| output_path.to_path_buf());
    sha256_hex(abs.to_string_lossy().as_bytes())
}

fn compute_program_digest(program: &LoadedProgram, prelude_digest: &str) -> String {
    let mut buf = String::new();
    buf.push_str("vitro-native-v2\0");
    buf.push_str(prelude_digest);
    buf.push('\0');
    buf.push_str(&program.entry_module.join("::"));
    buf.push('\0');
    if let Some(m) = &program.manifest {
        buf.push_str(&format!("manifest:{}:{}:{}\0", m.name, m.version, m.entry));
    }
    for lm in &program.modules {
        buf.push_str("mod:");
        buf.push_str(&lm.path.join("::"));
        buf.push('\0');
        if !lm.source.is_empty() {
            buf.push_str(&lm.source);
        } else {
            buf.push_str(&format!("{:?}", lm.module));
        }
        buf.push('\0');
    }
    sha256_hex(buf.as_bytes())
}

fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let mut data = input.to_vec();
    let bit_len = (data.len() as u64) * 8;
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&bit_len.to_be_bytes());
    let (chunks, _) = data.as_chunks::<64>();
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
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    format!(
        "{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}{:08x}",
        h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7]
    )
}

#[cfg(test)]
fn resolve_rustc() -> Result<PathBuf, CodegenError> {
    resolve_rustc_with_version().map(|(p, _)| p)
}

fn resolve_rustc_with_version() -> Result<(PathBuf, String), CodegenError> {
    static CACHED: OnceLock<(PathBuf, String)> = OnceLock::new();
    if let Some(pair) = CACHED.get() {
        return Ok(pair.clone());
    }

    let mut candidates = vec![PathBuf::from("rustc")];
    if let Some(home) = env::var_os("HOME") {
        let cargo_rustc = PathBuf::from(home).join(".cargo/bin/rustc");
        if cargo_rustc.is_file() {
            candidates.push(cargo_rustc);
        }
    }

    for candidate in candidates {
        match Command::new(&candidate).arg("--version").output() {
            Ok(out) if out.status.success() => {
                let ver = String::from_utf8_lossy(&out.stdout).trim().to_string();
                let pair = (candidate, ver);
                let _ = CACHED.set(pair.clone());
                return Ok(pair);
            }
            Ok(_) => {}
            Err(err) if err.kind() != io::ErrorKind::NotFound => {}
            Err(_) => {}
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
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};
    use vitro_check::check_source;
    use vitro_syntax::parse_module;

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempFileGuard {
        path: PathBuf,
    }

    impl Drop for TempFileGuard {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
        }
    }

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
        let _cache_guard = report.cache_dir.clone().map(|path| TempDirGuard { path });
        assert_eq!(report.output_path, bin_path);
        assert!(!report.cached);
        assert!(report.emitted_rust_bytes > 0);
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

  let mixed = json.get_str("{\"名\":\"文🍀\\n\\uD83C\\uDF40\"}", "名")
  assert(mixed == Some("文🍀\n🍀"), "mixed unicode and escapes")
  let invalid = json.get_str("{\"name\":\"abc\ndef\"}", "name")
  assert(invalid == None, "unescaped newline is invalid")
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
        assert!(!build_report.cached);
        assert!(build_report.emitted_rust_bytes > 0);
        let cache_dir = build_report.cache_dir.expect("cache_dir should be set");
        assert!(cache_dir.join("main.rs").is_file());
        assert!(cache_dir.join("incremental").is_dir());
        let base_vitro_native = cache_dir.parent().expect("base target dir");
        let has_prelude_rlib = fs::read_dir(base_vitro_native)
            .expect("read target/vitro-native")
            .filter_map(|e| e.ok())
            .any(|e| {
                e.file_name().to_string_lossy().starts_with("prelude-")
                    && e.path().join("libvitro_prelude.rlib").is_file()
            });
        assert!(has_prelude_rlib, "expected precompiled libvitro_prelude.rlib");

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

    #[test]
    fn multi_module_incremental_native_build_caches_and_invalidates_on_edit() {
        let proj_dir = unique_test_path("inc_cache_proj");
        fs::create_dir_all(proj_dir.join("src")).expect("create src");
        let _dir_guard = TempDirGuard {
            path: proj_dir.clone(),
        };

        fs::write(
            proj_dir.join("vitro.toml"),
            "[package]\nname = \"inc_demo\"\nversion = \"0.1.0\"\n",
        )
        .expect("write manifest");

        fs::write(
            proj_dir.join("src/util.vt"),
            r#"module util

pub fn tag(s: String) -> String {
  "v1:" + s
}
"#,
        )
        .expect("write util.vt");

        fs::write(
            proj_dir.join("src/main.vt"),
            r#"module main

import util

fn main() -> Unit effects [io.write] {
  io.println(util::tag("ok"))
}
"#,
        )
        .expect("write main.vt");

        let program1 = vitro_check::load_program(&proj_dir).expect("load_program 1");
        let rep1_check = vitro_check::check_program(&program1);
        assert!(rep1_check.is_ok(), "check 1 failed: {}", rep1_check.to_human());

        let bin_path = proj_dir.join("target/inc_demo_bin");
        let report1 = build_program_binary(&program1, &bin_path).expect("build 1");
        assert!(!report1.cached, "first build must not be cached");
        assert!(!report1.prelude_cached, "first build compiles prelude rlib");
        assert!(report1.emitted_rust_bytes > 0);
        let cache_dir1 = report1.cache_dir.clone().expect("cache_dir1");
        assert!(cache_dir1.starts_with(proj_dir.join("target/vitro-native")));
        assert!(cache_dir1.join("main.rs").is_file());
        assert!(cache_dir1.join("incremental").is_dir());
        let prelude_dirs: Vec<_> = fs::read_dir(proj_dir.join("target/vitro-native"))
            .expect("read target/vitro-native")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("prelude-"))
            .collect();
        assert_eq!(prelude_dirs.len(), 1, "expected 1 prelude-<hash> dir");
        assert!(prelude_dirs[0].path().join("prelude.rs").is_file());
        assert!(prelude_dirs[0].path().join("libvitro_prelude.rlib").is_file());
        let main_rs = fs::read_to_string(cache_dir1.join("main.rs")).expect("read main.rs");
        assert!(main_rs.contains("extern crate vitro_prelude;"), "main.rs: {main_rs}");
        assert!(main_rs.contains("mod m_0_"), "main.rs: {main_rs}");
        assert!(main_rs.contains("mod m_1_"), "main.rs: {main_rs}");
        let mod_files: Vec<_> = fs::read_dir(&cache_dir1)
            .expect("read cache_dir1")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("m_") && n.ends_with(".rs"))
            .collect();
        assert_eq!(mod_files.len(), 2, "expected 2 per-module .rs files: {mod_files:?}");

        let out1 = Command::new(&bin_path).output().expect("run bin 1");
        assert!(out1.status.success());
        assert_eq!(String::from_utf8_lossy(&out1.stdout).trim(), "v1:ok");

        // Second build with unchanged inputs & existing output binary must hit cache.
        let report2 = build_program_binary(&program1, &bin_path).expect("build 2");
        assert!(report2.cached, "second build must hit cache");
        assert!(report2.prelude_cached, "second build must hit prelude rlib cache");
        assert_eq!(report2.cache_dir, report1.cache_dir);
        assert_eq!(report2.emitted_rust_bytes, report1.emitted_rust_bytes);

        // Editing a module invalidates the digest and produces a fresh binary while reusing prelude rlib.
        fs::write(
            proj_dir.join("src/util.vt"),
            r#"module util

pub fn tag(s: String) -> String {
  "v2:" + s
}
"#,
        )
        .expect("update util.vt");

        let program2 = vitro_check::load_program(&proj_dir).expect("load_program 2");
        let report3 = build_program_binary(&program2, &bin_path).expect("build 3");
        assert!(!report3.cached, "edited module must trigger rebuild");
        assert!(
            report3.prelude_cached,
            "edited module rebuild must reuse cached libvitro_prelude.rlib"
        );
        assert_ne!(report3.cache_dir, report1.cache_dir);

        let out3 = Command::new(&bin_path).output().expect("run bin 3");
        assert!(out3.status.success());
        assert_eq!(String::from_utf8_lossy(&out3.stdout).trim(), "v2:ok");
    }

    #[test]
    fn compiles_and_runs_bytes_and_bits_cow_parity() {
        let src = r#"
module demo::bytes_bits

fn main() -> Result<Unit, String> effects [io.write] {
  let empty = Bytes::new()
  assert(empty.is_empty() && empty.len() == 0, "empty")

  let b1 = Bytes::from_string("hello")
  let b2 = b1.push(33)
  assert(b1.len() == 5 && b2.len() == 6, "cow push")
  assert(b1.to_string()? == "hello", "b1 unchanged")
  assert(b2.to_string()? == "hello!", "b2 pushed")

  let b3 = Bytes::from_list([65, 66, 67])
  assert(b3.to_hex() == "414243", "to_hex")
  let b4 = Bytes::from_hex("41424344")?
  assert(b4.starts_with(b3), "starts_with")
  assert(b4.get(3) == Some(68) && b4.get(99) == None, "get")
  let sl = b4.slice(1, 3)
  assert(sl.to_string()? == "BC", "slice")
  let cat = b1.concat(sl)
  assert(cat.find(Bytes::from_string("loB")) == Some(3), "find")
  assert(cat.find(Bytes::from_string("zzz")) == None, "find missing")
  assert(b4.to_list().len() == 4, "to_list")

  match Bytes::from_hex("abc") {
    Ok(_) => assert(false, "odd hex must fail"),
    Err(_) => {}
  }

  let masked = bits.and(bits.or(12, 3), 10)
  let xored = bits.xor(masked, 3)
  let shifted = bits.shr(bits.shl(1, 8), 4)
  assert(masked == 10 && xored == 9 && shifted == 16, "bits ops")
  assert(bits.not(0) == -1, "bits not")

  let be = bits.put_u32_be(16909060)
  assert(be.to_hex() == "01020304", "put_u32_be")
  let decoded = bits.u32_be(be, 0)?
  assert(decoded == 16909060, "u32_be")

  io.println(cat.to_string()? + "|" + to_string(decoded))
  Ok(())
}
"#;
        let out = compile_and_run(src, "bytes_bits");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "helloBC|16909060");
    }

    #[test]
    fn compiles_and_runs_tcp_unix_sockets_and_fs_binary_ops() {
        let tmp_dir = unique_test_path("tcp_fs_dir");
        fs::create_dir_all(&tmp_dir).expect("create tmp_dir");
        let _dir_guard = TempDirGuard {
            path: tmp_dir.clone(),
        };
        let file_path = tmp_dir.join("wal.bin");
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let sock_path = PathBuf::from(format!("/tmp/vt_u_{}_{}.sock", std::process::id(), seq));
        let _sock_guard = TempFileGuard {
            path: sock_path.clone(),
        };

        let file_lit = file_path.display();
        let sock_lit = sock_path.display();
        let src = format!(
            r#"
module demo::tcp_fs

fn main() -> Result<Unit, String> effects [net.tcp, task.spawn, fs.write, fs.read, io.write] {{
  let p = "{file_lit}"
  fs.write_bytes(p, Bytes::from_string("ABCD"))?
  fs.append_bytes(p, Bytes::from_string("EFGH"))?
  fs.sync(p)?
  let full = fs.read_bytes(p)?
  let part = fs.read_range(p, 2, 4)?
  assert(full.to_string()? == "ABCDEFGH", "full bytes")
  assert(part.to_string()? == "CDEF", "range bytes")

  let lid = tcp.listen("127.0.0.1:0")?
  let addr = tcp.local_addr(lid)?
  let srv = task.spawn(|| {{
    let conn = tcp.accept(lid, 3000)
    match conn {{
      Ok(cid) => {{
        let req = tcp.read(cid, 64)
        let _ = match req {{
          Ok(b) => {{
            let _ = tcp.write(cid, b.concat(Bytes::from_string("!")))
            0
          }}
          Err(_) => 1
        }}
        let _ = tcp.close(cid)
        "ok"
      }}
      Err(e) => "err:" + e
    }}
  }})

  let cid = tcp.connect(addr, 3000)?
  let _ = tcp.write(cid, Bytes::from_string("ping"))?
  let resp = tcp.read(cid, 64)?
  tcp.close(cid)?
  tcp.close(lid)?
  let srv_res = srv.join()?
  assert(srv_res == "ok", "srv ok")
  assert(resp.to_string()? == "ping!", "tcp echo")

  let ulid = tcp.listen_unix("{sock_lit}")?
  let usrv = task.spawn(|| {{
    match tcp.accept(ulid, 3000) {{
      Ok(uc) => {{
        let _ = match tcp.read(uc, 64) {{
          Ok(b) => tcp.write(uc, b.concat(Bytes::from_string("-unix"))),
          Err(e) => Err(e),
        }}
        let _ = tcp.close(uc)
        "unix-ok"
      }}
      Err(e) => "unix-err:" + e
    }}
  }})
  let uc = tcp.connect_unix("{sock_lit}", 3000)?
  let _ = tcp.write(uc, Bytes::from_string("hi"))?
  let uresp = tcp.read(uc, 64)?
  tcp.close(uc)?
  tcp.close(ulid)?
  assert(usrv.join()? == "unix-ok", "unix srv ok")
  assert(uresp.to_string()? == "hi-unix", "unix echo")

  io.println(part.to_string()? + "|" + resp.to_string()? + "|" + uresp.to_string()?)
  Ok(())
}}
"#
        );

        let out = compile_and_run(&src, "tcp_fs");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "CDEF|ping!|hi-unix"
        );
    }

    #[test]
    fn compiles_and_runs_systems_concurrency_primitives() {
        let src = r#"
module demo::sys_conc

struct CounterState {
  count: Int,
  label: String,
}

async fn main() -> Result<Unit, String> effects [task.spawn, async.io, io.write] {
  let root = CancelToken::new()
  let child = root.child()
  let grand = child.child()
  let independent = root.child()
  assert(!root.is_cancelled() && !child.is_cancelled() && !grand.is_cancelled(), "init false")
  grand.cancel()
  assert(grand.is_cancelled() && !child.is_cancelled() && !root.is_cancelled(), "child does not cancel parent")
  root.cancel()
  assert(root.is_cancelled() && child.is_cancelled() && independent.is_cancelled(), "parent cancels descendants")
  let late_child = root.child()
  assert(late_child.is_cancelled(), "post-cancel child starts cancelled")

  let atom = AtomicInt::new(10)
  assert(atom.load() == 10, "load")
  let prev = atom.fetch_add(5)
  assert(prev == 10 && atom.load() == 15, "fetch_add")
  assert(atom.compare_exchange(15, 20) && !atom.compare_exchange(15, 30), "cas")
  atom.store(42)
  assert(atom.load() == 42, "store")

  let cell = RwCell::new(CounterState { count: 1, label: "init" })
  let updated = cell.update(|s| CounterState { count: s.count + 9, label: s.label + "+upd" })
  assert(updated.count == 10 && cell.read().label == "init+upd", "rwcell update")
  cell.write(CounterState { count: 99, label: "done" })
  assert(cell.read().count == 99, "rwcell write")

  let ch: Channel<Int> = Channel::new()
  assert(ch.recv_timeout(15) == None, "recv_timeout empty")
  ch.send(77)?
  assert(ch.recv_timeout(200) == Some(77), "recv_timeout item")

  let slow = async_io.sleep_ms(200)
  let timed = await async_io.with_timeout(slow, 15)
  let timed_err = match timed {
    Ok(_) => false,
    Err(_) => true,
  }
  assert(timed_err, "with_timeout expires")

  let fast = async_io.sleep_ms(5)
  let ok_res = await async_io.with_timeout(fast, 1000)
  let ok_flag = match ok_res {
    Ok(_) => true,
    Err(_) => false,
  }
  assert(ok_flag, "with_timeout succeeds")

  let s0 = async_io.sleep_ms(250)
  let s1 = async_io.sleep_ms(5)
  let winner = await async_io.select_index([s0, s1])
  assert(winner == 1, "select_index picks ready future")

  io.println(to_string(atom.load()) + "|" + to_string(cell.read().count) + "|" + to_string(winner))
  Ok(())
}
"#;
        let out = compile_and_run(src, "sys_conc");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "42|99|1");
    }

    #[test]
    fn compiles_and_runs_sys_and_ffi_capabilities() {
        #[cfg(target_os = "macos")]
        let libc_path = "/usr/lib/libSystem.B.dylib";
        #[cfg(target_os = "linux")]
        let libc_path = "libc.so.6";
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let libc_path = "";

        let src = format!(
            r#"
module demo::sys_ffi

fn main() -> Result<Unit, String> effects [sys.info, sys.signal, ffi.unsafe, io.write] {{
  let p = sys.pid()
  assert(p > 0, "pid > 0")
  sys.install_signal_trap("SIGUSR1")?
  assert(!sys.signal_triggered("SIGUSR1"), "not triggered yet")

  let abs_val = ffi.call_c("{libc_path}", "labs", [-123])?
  assert(abs_val == 123, "ffi.call_c labs")

  let plugin_out = ffi.exec_plugin("/bin/cat", Bytes::from_string("vitro-ffi"), 2000)?
  assert(plugin_out.to_string()? == "vitro-ffi", "exec_plugin cat")

  let timed = ffi.exec_plugin("/bin/sh", Bytes::from_string("sleep 2\n"), 30)
  let timed_err = match timed {{
    Ok(_) => false,
    Err(e) => e.contains("timed out"),
  }}
  assert(timed_err, "exec_plugin timeout")

  io.println(to_string(abs_val) + "|" + plugin_out.to_string()?)
  Ok(())
}}

test "mock tcp and ffi skipped cleanly in AOT build" {{
  mock tcp {{
    fn listen(addr: String) -> Result<Int, String> {{ Ok(1) }}
  }}
  mock ffi {{
    fn call_c(lib_path: String, symbol: String, args: List<Int>) -> Result<Int, String> {{ Ok(99) }}
  }}
  assert(tcp.listen("x") == Ok(1), "mock tcp")
}}
"#
        );
        let out = compile_and_run(&src, "sys_ffi");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "123|vitro-ffi"
        );
    }

    #[test]
    fn compiles_and_runs_bytebuf_and_async_tcp_reactor() {
        let src = r#"
module demo::bytebuf_async_tcp

async fn main() -> Result<Unit, String> effects [net.tcp, async.io, task.spawn, io.write] {
  let buf = ByteBuf::with_capacity(32)
  buf.write_u8(65)
  buf.write_u32_be(16909060)
  buf.write_string("hi")
  buf.write_bytes(Bytes::from_list([33]))
  assert(buf.len() == 8, "bytebuf len")
  let frozen = buf.freeze()
  assert(frozen.to_hex() == "4101020304686921", "bytebuf freeze hex")
  buf.clear()
  assert(buf.len() == 0, "bytebuf clear")

  let b2 = ByteBuf::new()
  b2.write_string("ok")
  assert(b2.freeze().to_string()? == "ok", "bytebuf new")

  let lid = tcp.listen("127.0.0.1:0")?
  let addr = tcp.local_addr(lid)?
  let srv = async_io.sleep_ms(1)
  let _ = await srv

  let accept_fut = tcp.accept_async(lid)
  let cli = task.spawn(|| {
    let cid = tcp.connect(addr, 3000)
    match cid {
      Ok(c) => {
        let _ = tcp.write(c, Bytes::from_string("async-ping"))
        let resp = tcp.read(c, 64)
        let _ = tcp.close(c)
        match resp {
          Ok(b) => b.to_string(),
          Err(e) => Err(e),
        }
      }
      Err(e) => Err(e),
    }
  })

  let srv_conn = (await accept_fut)?
  let req = (await tcp.read_async(srv_conn, 64))?
  assert(req.to_string()? == "async-ping", "read_async payload")
  let n = (await tcp.write_async(srv_conn, req.concat(Bytes::from_string("!"))))?
  assert(n == 11, "write_async len")
  tcp.close(srv_conn)?
  tcp.close(lid)?

  let cli_out = cli.join()??
  assert(cli_out == "async-ping!", "cli roundtrip")
  io.println(frozen.to_hex() + "|" + cli_out)
  Ok(())
}
"#;
        let out = compile_and_run(src, "bytebuf_async_tcp");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "4101020304686921|async-ping!"
        );
    }

    #[test]
    fn compiles_and_runs_crypto_aead_jwt_hmac_base64_random() {
        let src = r#"
module demo::crypto_suite

fn main() -> Result<Unit, String> effects [sys.random, io.write] {
  // RFC 4231 Test Case 2: Key = "Jefe", Data = "what do ya want for nothing?"
  let key = Bytes::from_string("Jefe")
  let msg = Bytes::from_string("what do ya want for nothing?")
  let mac_hex = crypto.hmac_sha256_hex(key, msg)
  assert(mac_hex == "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843", "rfc4231 hmac")
  let mac = crypto.hmac_sha256(key, msg)
  assert(crypto.constant_time_eq(mac, Bytes::from_hex(mac_hex)?), "constant_time_eq match")
  assert(!crypto.constant_time_eq(mac, Bytes::from_string("wrong")), "constant_time_eq diff")

  let b64 = crypto.base64_encode(Bytes::from_string("hello?"))
  assert(b64 == "aGVsbG8/", "base64_encode")
  assert(crypto.base64_decode(b64)?.to_string()? == "hello?", "base64_decode")
  let b64u = crypto.base64url_encode(Bytes::from_string("hello?"))
  assert(b64u == "aGVsbG8_", "base64url_encode")
  assert(crypto.base64url_decode(b64u)?.to_string()? == "hello?", "base64url_decode")

  let tok = crypto.jwt_sign_hs256("{\"sub\":\"agent-1\",\"role\":\"admin\"}", "top-secret")?
  let verified = crypto.jwt_verify_hs256(tok, "top-secret")?
  assert(verified.contains("agent-1"), "jwt verified")
  let bad_jwt = match crypto.jwt_verify_hs256(tok, "wrong-secret") {
    Ok(_) => false,
    Err(_) => true,
  }
  assert(bad_jwt, "jwt wrong secret must fail")

  // RFC 8439 Section 2.8.2 AEAD ChaCha20-Poly1305 test vector
  let aead_key = Bytes::from_hex("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f")?
  let aead_nonce = Bytes::from_hex("070000004041424344454647")?
  let aead_aad = Bytes::from_hex("50515253c0c1c2c3c4c5c6c7")?
  let aead_pt = Bytes::from_string("Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.")
  let sealed = crypto.aead_encrypt(aead_key, aead_nonce, aead_aad, aead_pt)?
  let expected_sealed = "d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d63dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b3692ddbd7f2d778b8c9803aee328091b58fab324e4fad675945585808b4831d7bc3ff4def08e4b7a9de576d26586cec64b61161ae10b594f09e26a7e902ecbd0600691"
  assert(sealed.to_hex() == expected_sealed, "rfc8439 aead_encrypt exact vector")
  let opened = crypto.aead_decrypt(aead_key, aead_nonce, aead_aad, sealed)?
  assert(opened.to_string()? == aead_pt.to_string()?, "rfc8439 aead_decrypt")
  let bad_aad = match crypto.aead_decrypt(aead_key, aead_nonce, Bytes::from_string("tamper"), sealed) {
    Ok(_) => false,
    Err(_) => true,
  }
  assert(bad_aad, "tampered aad must fail")

  let rnd = crypto.random_bytes(16)?
  assert(rnd.len() == 16, "random_bytes len")
  io.println(mac_hex)
  Ok(())
}
"#;
        let out = compile_and_run(src, "crypto_suite");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test]
    fn compiles_and_runs_proto_compress_regex_time_otel_tls() {
        let src = r#"
module demo::cloud_stdlib

fn main() -> Result<Unit, String> effects [obs.trace, net.tcp, io.write] {
  // Protobuf + gRPC + WebSocket
  let v = proto.encode_varint(300)
  assert(v.to_hex() == "ac02", "varint 300")
  let dv = proto.decode_varint(v, 0)?
  assert(dv[0] == 300 && dv[1] == 2, "decode_varint")
  let msg = proto.encode_field_varint(1, 42).concat(proto.encode_field_string(2, "vitro"))
  let fields = proto.decode_fields(msg)?
  let f1 = match fields.get("1") { Some(xs) => xs, None => [] }
  let f2 = match fields.get("2") { Some(xs) => xs, None => [] }
  assert(proto.decode_varint(f1[0], 0)?[0] == 42, "field 1 varint")
  assert(f2[0].to_string()? == "vitro", "field 2 string")
  let gf = proto.grpc_frame(msg)
  assert(proto.grpc_unframe(gf)?.to_hex() == msg.to_hex(), "grpc frame roundtrip")
  let ws = proto.ws_encode_frame(1, Bytes::from_string("ws-hi"), true)
  let ws_dec = proto.ws_decode_frame(ws)?
  assert(ws_dec["fin"] == Some("true") && ws_dec["opcode"] == Some("1") && ws_dec["payload_text"] == Some("ws-hi"), "ws frame")

  // Compress (LZ4 + CRC32)
  let raw = Bytes::from_string("hello-vitro-hello-vitro-hello-vitro-hello-vitro-hello-vitro!")
  let z = compress.lz4_compress(raw)
  let uz = compress.lz4_decompress(z, 1024)?
  assert(uz.to_string()? == raw.to_string()?, "lz4 roundtrip")
  let bomb = match compress.lz4_decompress(z, 8) {
    Ok(_) => false,
    Err(_) => true,
  }
  assert(bomb, "lz4 max_size guard")
  assert(compress.crc32(Bytes::from_string("123456789")) == 3421780262, "crc32 vector")

  // Linear-time Thompson NFA regex (including pathological a?^28 a^28)
  assert(regex.is_match("^v[0-9]+\\.[a-z]+$", "v2.alpha")?, "regex match")
  assert(!regex.is_match("^(foo|bar)+$", "baz")?, "regex non-match")
  assert(regex.find("\\d+", "port=8080,id=9")? == Some("8080"), "regex find")
  assert(regex.find_all("\\w+", "a-b_1 c")? == ["a", "b_1", "c"], "regex find_all")
  assert(regex.replace_all("[0-9]+", "v1-v22", "X")? == "vX-vX", "regex replace_all")
  let patho_pat = "a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?a?aaaaaaaaaaaaaaaaaaaaaaaaaaaa"
  let patho_txt = "aaaaaaaaaaaaaaaaaaaaaaaaaaaa"
  assert(regex.is_match(patho_pat, patho_txt)?, "thompson nfa pathological linear time")

  // Time RFC 3339
  let iso = time.format_rfc3339(1700000000123)
  assert(iso == "2023-11-14T22:13:20.123Z", "format_rfc3339 ms")
  assert(time.parse_rfc3339(iso)? == 1700000000123, "parse_rfc3339 ms")
  assert(time.format_rfc3339(0) == "1970-01-01T00:00:00Z", "epoch zero")
  assert(time.add_ms(1000, 250) == 1250 && time.diff_ms(1250, 1000) == 250, "time math")

  // OTel
  let sp = otel.span_start("gateway.handle", Map::new().set("route", "/grpc"))
  otel.metric_inc("req.count", 1, Map::new().set("code", "200"))
  otel.metric_gauge("mem.mb", 42.5, Map::new())
  otel.span_end(sp, "OK")
  let otel_json = otel.export_json()
  assert(otel_json.contains("gateway.handle") && otel_json.contains("req.count"), "otel json")

  // TLS invalid port fails cleanly
  let tls_bad = match tls.connect("127.0.0.1", 0, "") {
    Ok(_) => false,
    Err(_) => true,
  }
  assert(tls_bad, "tls invalid port fails")

  io.println("stdlib-ok")
  Ok(())
}

test "mock tls and otel skipped cleanly in AOT" {
  mock tls {
    fn connect(host: String, port: Int, ca_cert_path: String) -> Result<Int, String> { Ok(1) }
  }
  mock otel {
    fn span_start(name: String, attrs: Map<String, String>) -> Int { 7 }
  }
  assert(true, "ok")
}
"#;
        let out = compile_and_run(src, "cloud_stdlib");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "stdlib-ok");
    }

    #[test]
    fn builds_and_caches_prelude_rlib_across_distinct_programs() {
        let root_dir = unique_test_path("prelude_cache_proj");
        let src_dir = root_dir.join("src");
        fs::create_dir_all(&src_dir).expect("create src_dir");
        let _dir_guard = TempDirGuard {
            path: root_dir.clone(),
        };

        fs::write(
            root_dir.join("vitro.toml"),
            "[package]\nname = \"prelude_bench\"\nversion = \"0.1.0\"\n",
        )
        .expect("write vitro.toml");

        fs::write(
            src_dir.join("main.vt"),
            r#"module main

fn main() -> Unit effects [io.write] {
  let b = ByteBuf::new()
  b.write_string("first")
  io.println(crypto.hmac_sha256_hex(Bytes::from_string("k"), b.freeze()))
}
"#,
        )
        .expect("write main.vt 1");

        let prog1 = vitro_check::load_program(&root_dir).expect("load prog1");
        assert!(vitro_check::check_program(&prog1).is_ok());
        let bin1 = root_dir.join("target/bin1");
        let t1 = std::time::Instant::now();
        let rep1 = build_program_binary(&prog1, &bin1).expect("build prog1");
        let cold_elapsed = t1.elapsed();
        assert!(!rep1.cached);
        assert!(!rep1.prelude_cached, "first build must compile prelude rlib");

        // Now build a completely different source file under the same target/vitro-native root
        fs::write(
            src_dir.join("main.vt"),
            r#"module main

fn main() -> Unit effects [io.write] {
  io.println(time.format_rfc3339(1700000000000))
}
"#,
        )
        .expect("write main.vt 2");

        let prog2 = vitro_check::load_program(&root_dir).expect("load prog2");
        assert!(vitro_check::check_program(&prog2).is_ok());
        let bin2 = root_dir.join("target/bin2");
        let t2 = std::time::Instant::now();
        let rep2 = build_program_binary(&prog2, &bin2).expect("build prog2");
        let warm_prelude_elapsed = t2.elapsed();
        assert!(!rep2.cached, "different source file must rebuild user binary");
        assert!(
            rep2.prelude_cached,
            "different source file must reuse precompiled libvitro_prelude.rlib"
        );

        let out2 = Command::new(&bin2).output().expect("run bin2");
        assert!(out2.status.success());
        assert_eq!(
            String::from_utf8_lossy(&out2.stdout).trim(),
            "2023-11-14T22:13:20Z"
        );
        eprintln!(
            "prelude cold build: {:?}, warm prelude rebuild (different source): {:?}",
            cold_elapsed, warm_prelude_elapsed
        );
    }

    #[test]
    fn compiles_and_runs_ffi_call_c_bytes_with_real_shared_lib() {
        let tmp_dir = unique_test_path("ffi_c_bytes");
        fs::create_dir_all(&tmp_dir).expect("create tmp_dir");
        let _dir_guard = TempDirGuard {
            path: tmp_dir.clone(),
        };

        let c_src = tmp_dir.join("xor_plugin.c");
        #[cfg(target_os = "macos")]
        let so_path = tmp_dir.join("libxor_plugin.dylib");
        #[cfg(not(target_os = "macos"))]
        let so_path = tmp_dir.join("libxor_plugin.so");

        fs::write(
            &c_src,
            r#"#include <stddef.h>
#include <stdint.h>
#include <sys/types.h>
ssize_t vt_xor(const uint8_t* inp, size_t in_len, uint8_t* out, size_t out_cap) {
    if (in_len > out_cap) return -1;
    for (size_t i = 0; i < in_len; ++i) {
        out[i] = inp[i] ^ 0x5A;
    }
    return (ssize_t)in_len;
}
"#,
        )
        .expect("write C plugin");

        let cc_out = Command::new("cc")
            .arg("-shared")
            .arg("-fPIC")
            .arg(&c_src)
            .arg("-o")
            .arg(&so_path)
            .output();

        let Ok(cc_res) = cc_out else {
            return;
        };
        if !cc_res.status.success() {
            return;
        }

        let so_lit = so_path.display();
        let src = format!(
            r#"
module demo::ffi_bytes

fn main() -> Result<Unit, String> effects [ffi.unsafe, io.write] {{
  let inp = Bytes::from_string("ABC")
  let res = ffi.call_c_bytes("{so_lit}", "vt_xor", inp, 64)?
  let back = ffi.call_c_bytes("{so_lit}", "vt_xor", res, 64)?
  assert(back.to_string()? == "ABC", "double xor roundtrip")
  io.println(res.to_hex() + "|" + back.to_string()?)
  Ok(())
}}
"#
        );
        let out = compile_and_run(&src, "ffi_bytes");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "1b1819|ABC"
        );
    }
}
