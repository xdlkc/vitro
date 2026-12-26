# Changelog

All notable user- and caller-observable changes to Vitro are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added

- Added systems-grade types and concurrency primitives across the checker, VM, and native AOT backend: CoW `Bytes` (`Bytes::{new, from_string, from_list, from_hex}` and 11 methods), mutable `ByteBuf` frame builder (`ByteBuf::{new, with_capacity}`, `.write_bytes`, `.write_string`, `.write_u8`, `.write_u32_be`, `.len`, `.clear`, `.freeze`), pure `bits` bitwise/`u32_be`/`put_u32_be` helpers, tree-linked `CancelToken`, `AtomicInt`, `RwCell<T>` (including `.update(f)`), `Channel<T>.recv_timeout`, and `async_io.{with_timeout, select_index}`.
- Added OS-native `kqueue` (macOS/BSD) / `epoll` (Linux) / `poll` fallback non-blocking I/O reactor and bounded M:N worker pool powering `tcp.{accept_async, read_async, write_async}` (`effects [net.tcp, async.io]`, mockable via `mock tcp`) across both the bytecode VM and `--backend native`.
- Added cloud-native production stdlib capabilities across `vitro-check`, `vitro-vm`, and `vitro-codegen`:
  - `crypto` (pure HMAC-SHA256, `constant_time_eq`, Base64/Base64URL, HS256 JWT sign/verify, RFC 8439 ChaCha20-Poly1305 AEAD, plus `random_bytes` under `effects [sys.random]`; mockable via `mock crypto`).
  - `tls` (`connect`, `connect_mtls`, `read`, `write`, `close` under `effects [net.tcp]`; mockable via `mock tls`).
  - `proto` (pure Protobuf v3 varint/field codecs, gRPC length-prefixed framing, and RFC 6455 WebSocket framing).
  - `compress` (pure LZ4 block `lz4_compress`/`lz4_decompress` and IEEE 802.3 `crc32`).
  - `regex` (pure linear-time Thompson NFA `is_match`, `find`, `find_all`, `replace_all`).
  - `time` (pure UTC RFC 3339 `format_rfc3339`, `parse_rfc3339`, `add_ms`, `diff_ms`).
  - `otel` (`span_start`, `span_end`, `metric_inc`, `metric_gauge`, `export_json` under `effects [obs.trace]`; mockable via `mock otel`).
- Added systems I/O, signal, and explicit FFI capabilities (all mockable via `mock`): `tcp` (`net.tcp` TCP & Unix domain sockets), binary/durable `fs` operations (`read_bytes`, `read_range`, `write_bytes`, `append_bytes`, `sync`), `sys` (`sys.pid` under `sys.info`; `install_signal_trap` / `signal_triggered` under `sys.signal`), and `ffi` (`ffi.call_c` and byte-buffer `ffi.call_c_bytes` via POSIX `dlopen`/`dlsym`/`dlclose`, plus `ffi.exec_plugin` timed subprocesses under `ffi.unsafe`).
- Added `vitro debug --dap [path]` (22nd CLI subcommand), implementing a pure-`std` Content-Length framed Debug Adapter Protocol (DAP) server backed by `vitro_vm::DebugSession` (`initialize`, `launch`, `setBreakpoints`, `configurationDone`, `threads`, `stackTrace`, `scopes`, `variables`, `evaluate`, `continue`, `next`, `terminate`, and `disconnect`).
- Added `vitro audit [--json] [path]` to report functions directly or transitively touching privileged effects (`ffi.unsafe`, `net.tcp`, `net.http`, `fs.write`, `db.write`, `sys.signal`), while recording non-privileged effects such as `sys.random` and `obs.trace` in `direct_effects`/`transitive_effects`.
- Added `vitro profile [--json] [--flamegraph] [path] [-- <args...>]` for VM call/self/total timing tables, JSON profiles, and folded flamegraph stacks.
- Added `--cache` and `--cache-dir <dir>` flags to `vitro check` for SHA-256 incremental check caching (default `.vitro-cache/`).
- Added `--url`, `--registry`, `--version`, and `--sha256` support to `vitro add` (plus `vitro.toml` / `vitro.lock` resolution across `file://`, `http://`, and `https://`) backed by a SHA-256-verified cache under `$HOME/.vitro/cache/registry/` (overridable via `VITRO_CACHE_DIR`).
- Added runnable systems examples [examples/mini_redis.vt](./examples/mini_redis.vt), [examples/k8s_reconciler.vt](./examples/k8s_reconciler.vt), and [examples/cloud_gateway.vt](./examples/cloud_gateway.vt).
- Added `vitro edit batch` (`--ops`, `--ops-file`, or stdin) for atomic multi-step AST semantic edits in a single CLI call.
- Added `--include-source` and `--strict-exit` flags to `vitro edit`.
- Added `CHANGELOG.md` following Keep a Changelog and SemVer conventions.
- Organized repository documentation into a 4-layer `docs/` structure covering `docs/roadmap/` (requirements and iteration milestones), `docs/architecture/` (system architecture and language specs), [docs/cookbook/](./docs/cookbook/README.md) (13-chapter thematic practical guide), and `docs/guide/` (installation, CLI reference, stdlib, and agent workflows).

### Changed

- JSON decoding in the VM, LSP, DAP and native runtime now scans string literals in linear time and rejects unescaped control characters.
- The language server now accepts batched incremental edits. Diagnostics, navigation, completions, formatting and quick fixes use UTF-16 positions for multilingual source.
- Upgraded `vitro build --backend native` to precompile and cache the shared runtime once as `target/vitro-native/prelude-<hash>/libvitro_prelude.rlib` (`BuildReport.prelude_cached`, printing `, prelude cached` across distinct programs), and emit per-module Rust sources (`m_<idx>_<slug>.rs`, `main.rs`) into content-hashed `target/vitro-native/<hash>/` directories with `rustc -C incremental=...` and `--extern vitro_prelude=...`, appending `, cached` to the build summary on full cache hits.
- Updated [docs/architecture/spec-v2.md](./docs/architecture/spec-v2.md), [docs/guide/cli-reference.md](./docs/guide/cli-reference.md), [docs/guide/agent-integration.md](./docs/guide/agent-integration.md), [docs/guide/stdlib-and-types.md](./docs/guide/stdlib-and-types.md), [skills/vitro/SKILL.md](./skills/vitro/SKILL.md), [README.md](./README.md), and [README.zh-CN.md](./README.zh-CN.md) to match the cloud-native systems stack, 22 CLI subcommands (including `vitro debug --dap`), precompiled `libvitro_prelude.rlib` linking, and package cache behavior.
- **Breaking**: `vitro edit --json` now omits `formatted_source` by default to reduce AI agent context bloat; pass `--include-source` when the full formatted source is needed in the JSON payload.
- **Breaking**: `vitro edit` now exits with status `0` whenever AST edits apply cleanly (`applied: true`), even if follow-up static check diagnostics remain (`ok: false`); pass `--strict-exit` to exit `1` when check errors remain.
- Compressed [skills/vitro/SKILL.md](./skills/vitro/SKILL.md) to reduce cold-start token usage and guide coding agents to batch edits and chain commands.
- Overhauled [README.md](./README.md) and [README.zh-CN.md](./README.zh-CN.md) into a manifesto-style bilingual introduction presenting Vitro's agent-first design philosophy, language positioning, and navigation into the 4-layer documentation tree.
- Reorganized [docs/cookbook/](./docs/cookbook/README.md) into a thematic 13-chapter curriculum (covering generics/traits/closures in Ch 4, modules/packages/data I/O in Ch 8, concurrency & async reactor in Ch 9, cloud-native systems stdlib & FFI in Ch 10, toolchain/DAP/audit/profile/agent workflow in Ch 12, and capstone systems services in Ch 13) and synchronized [docs/README.md](./docs/README.md), [docs/roadmap/](./docs/roadmap/README.md), [docs/architecture/README.md](./docs/architecture/README.md), [docs/guide/](./docs/guide/README.md), [training/README.md](./training/README.md), [README.md](./README.md), and [README.zh-CN.md](./README.zh-CN.md).

## [0.0.1] - 2026-12-03

### Added

- **Language core & type system**:
  - Added explicit function effect declarations (`effects [...]` covering `io`, `fs`, `http`, `db`, `clock`, `task`), `capability` boundary declarations (`E2001`/`W3001`), and module-level or inline `mock` blocks for deterministic *in vitro* sandboxing.
  - Added value-semantics immutable bindings (`let`, `E2004` on reassignment) with opt-in local mutability (`let mut`), zero `null`, algebraic `struct` and `enum` definitions, exhaustive `match` checking (`E2002`), and `Option<T>` / `Result<T, E>` with `?` propagation.
  - Added refinement type aliases (such as `Int(1..)` and `String(len >= 1)`) and runtime-checked `requires` / `ensures` pre/post-conditions.
  - Added parametric generics (`<T>`), first-class `Fn(...) -> ...` function types and closures, and Control-Flow Analysis (CFA) enforcing definite returns (`E2003`) and unreachable-statement warnings (`W3002`).
  - Added the trait system (`trait` / `impl` including primitive type extensions, default trait methods, associated types with `Self::Item` / `T::Assoc`, bounded generics `<T: TraitA + TraitB>`, and object-safe `dyn Trait` dynamic dispatch with `E2003` object-safety checks).
- **Multi-file modules & package management**:
  - Added `vitro.toml` project manifests (`version = "0.0.1"`, `entry`, and local `[dependencies]` path dependencies) alongside deterministic `vitro.lock` lockfile generation.
  - Added cross-module `import` resolution and `pub` visibility enforcement, detecting cyclic imports (`E1003`) and private symbol access (`E1004`).
- **Concurrency & async I/O**:
  - Added structured multi-threaded concurrency with `Task<T>` (`task.spawn`, `.join()`), `Channel<T>` (`Channel::new()`, `.send()`, `.recv()`, `.try_recv()`, `.close()`), order-preserving `task.parallel_map`, `task.sleep_ms`, and concurrent multi-threaded `http.serve`.
  - Added `async fn` / `.await` / `Future<T>` support and `async_io` primitives (`sleep_ms`, `yield_now`, `read_text`, `write_text`, `http_get`, `http_post`, `http_request`, `http_serve`, `join_all`, `race`, `block_on`) with deterministic `mock async_io` support.
- **Production I/O & execution backends**:
  - Added structured JSON codecs (`json.encode`, `json.encode_pretty`, `json.decode::<T>`) alongside low-level `json.*` helpers.
  - Added outbound HTTP/HTTPS client capabilities (`http.request`, `http.get`, `http.post`), embedded SQLite bindings (`sqlite.exec`, `sqlite.exec_params`, `sqlite.query`, `sqlite.query_params`), and a pure-`std` PostgreSQL v3 wire-protocol client (`pg.exec`, `pg.exec_params`, `pg.query`, `pg.query_params`).
  - Added the zero-`rustc` default `--backend bundle` target executing on a stack bytecode VM with `Arc::make_mut` copy-on-write (CoW) `List` and `Map` collections (writing outputs to `target/debug/` or `target/release/`), alongside `--backend native` AOT executable builds and `--emit-rust`.
- **Agent-ready Cargo-parity CLI & tooling**:
  - Added 19 user-facing CLI subcommands: `new`, `init`, `add`, `remove`, `check`, `build`, `run`, `test`, `replay`, `fmt`, `query`, `edit`, `doc`, `tree`, `metadata`, `clean`, `install`, `uninstall`, and `lsp` (`vitro lsp --stdio`).
  - Added machine-readable `--json` diagnostics across `check`, `run`, `test`, `replay`, `query` (including `--impact`), `edit` (`add-effect`, `replace-fn`, `add-variant` with `--dry-run`), `tree`, and `metadata`.
  - Added comment-preserving canonical formatting (`vitro fmt`), Markdown API doc generation (`vitro doc`), deterministic trace recording and offline replay (`vitro test --trace-dir` and `vitro replay`), and `vitro test` with a 24-iteration `SplitMix64` seeded property contract fuzzer.
  - Added a portable Agent Skill at [skills/vitro/SKILL.md](./skills/vitro/SKILL.md), runnable programs under `examples/` (including multi-file `examples/task_hub` and `examples/p0_p2_showcase.vt`), and the 14-chapter [Vitro Cookbook](./docs/cookbook/README.md).
