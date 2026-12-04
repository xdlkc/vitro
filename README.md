# Vitro

English | [简体中文](./README.zh-CN.md)

**Vitro (`0.0.1`)** is an open-source backend and systems programming language designed from the ground up for AI Coding Agents—optimizing for transparent local reasoning, explicit side effects, first-class contracts, millisecond verification, and deterministic offline replay.

The name comes from Latin *vitrum* (glass) and *in vitro* (controlled, observable execution inside glass): every external capability is visible at the function boundary, and every failure can be reproduced deterministically inside an isolated sandbox.

> **Scope & Non-Goals**
> - Vitro targets reliable backend services, storage and network tooling, CLI utilities, parsers, and system components.
> - Rust is **only the bootstrap host language** for the compiler and VM toolchain; once installed, `vitro` operates as a standalone toolchain whose default build (`--backend bundle`) requires **zero `rustc`** at build or runtime.
> - Vitro is **not** a dynamic scripting or glue language, **not** an LLM orchestration framework, and does **not** trade local reasoning for implicit syntactic sugar or metaprogramming magic.

---

## Why Build a New Language?

Mainstream programming languages were designed over decades for human ergonomics—maximizing terseness, relying on a developer's mental cache across large codebases, convention-driven wiring, or manual low-level ownership control. When AI Coding Agents read, edit, and verify software in tight automated loops, they collide with four structural friction walls:

1. **Invisible Side Effects**: File I/O, network requests, database writes, and clock reads are buried deep inside call chains. An agent cannot know whether editing or calling a function is safe without tracing transitive dependencies across dozens of files.
2. **Non-Local Reasoning**: Implicit type coercions, `null` pointers, hidden global mutable state, opaque macro expansions, manual lifetime/borrow puzzles, and annotation-based dependency injection break the ability to understand a module in isolation.
3. **Slow or Noisy Verification Loops**: Heavy native toolchains impose multi-second feedback penalties on every incremental edit, while dynamic languages push type and boundary failures all the way to runtime.
4. **Non-Deterministic External Dependencies**: Failures coupled to live clocks, networks, filesystems, or remote databases are expensive to reproduce, leaving agents with flaky logs instead of deterministic, offline-testable counterexamples.

Vitro exists because prompting alone cannot fix language-level ambiguity. Rather than wrapping legacy ecosystems in external linters, Vitro makes **machine-verifiable clarity** the foundation of the language itself.

---

## The Vitro Philosophy: Agent-First by Design

Vitro replaces hidden conventions with five interlocking architectural pillars:

1. **Transparent Local Reasoning**
   No implicit type coercions, no `null` (replaced by explicit `Option` and `Result`), no hidden global mutable state, and no opaque macro expansion. One function signature gives an agent everything required to reason locally without chasing hidden control flow.

2. **Explicit Effects & Capabilities**
   Side effects—covering `io`, `fs`, `tcp` (`net.tcp`), `tls` (`net.tcp`), `http`, `db`, `clock`, `env`, `task`, `sys` (`sys.info` / `sys.signal` / `sys.random`), `otel` (`obs.trace`), and `ffi` (`ffi.unsafe`)—are declared explicitly at function boundaries and enforced by the static checker, with `vitro audit` reporting direct and transitive privileged effect call chains.

3. **Contracts & Exhaustiveness as Verification Guardrails**
   Algebraic data types, exhaustive `match` checks, definite-return and reachability analysis, refinement types, and `requires`/`ensures` pre/post-conditions turn domain invariants into first-class guardrails—automatically fuzzed during testing and verified at runtime.

4. **Deterministic *In Vitro* Sandbox & Replay**
   Every boundary capability can be mocked inline or at module scope, recorded into structured JSON execution traces, and replayed deterministically offline. Production bugs and agent failures become reproducible test cases rather than flaky logs.

5. **Instant Verification, Dual Execution & Semantic Tooling**
   Millisecond static checks (plus content-hashed `vitro check --cache`), `vitro audit`, VM profiling (`vitro profile --json` / `--flamegraph`), and zero-`rustc` bundle execution power tight Agent edit-verify loops, while multi-module incremental `--backend native` builds (backed by a precompiled `libvitro_prelude.rlib` cache) deliver multi-core production throughput. Machine-readable JSON diagnostics, symbol impact queries, AST-safe semantic editing, a built-in LSP server, and a pure-`std` DAP debugger (`vitro debug --dap`) treat coding agents and developers as first-class toolchain users.

---

## How Vitro Compares to Other Languages

Every mainstream language optimizes for a real and valuable engineering tradeoff. Vitro occupies a distinct point in the design space: maximizing **agent-verifiable locality, explicit boundaries, and deterministic replay** for backend systems.

| Dimension | Vitro (`0.0.1`) | Rust | Go | Python | Java | TypeScript |
| --- | --- | --- | --- | --- | --- | --- |
| **Primary Optimization Target** | Agent-first local reasoning, explicit contracts & replay | Zero-cost abstractions & bare-metal systems control | Cloud-native service simplicity & fast builds | Rapid prototyping, scripting & AI ecosystem glue | Enterprise-scale JVM throughput & mature libraries | Full-stack web ergonomics & gradual typing |
| **Side-Effect Visibility** | Compiler-enforced boundary effect declarations | Not tracked in type signatures | Not tracked in type signatures | Untracked at language level | Partial via checked exceptions only | Untracked at language level |
| **Local Reasoning / Cognitive Load** | Very low: zero `null`, zero macros, no `'a` lifetimes | Moderate-high: lifetimes, borrow rules & macros | Low-moderate: explicit style, but pervasive `nil` | Low locally, high globally due to dynamic types | Moderate-high: `null`, annotations & DI magic | Moderate: sound-ish static layer over JS quirks |
| **Verification Speed vs. Runtime** | ~3 ms check/bundle VM; native AOT for production | Heavy compile checks; peak native runtime | Fast compilation; GC-managed native binary | Instant start; runtime-only type surprises | Slower cold start; strong warmed JIT throughput | Fast typecheck/transpile; V8 JIT with GC |
| **Deterministic Testing & Replay** | Built-in capability mocking & offline trace replay | External crates & manual trait seams | Interface mocks (`go/ast` / external tools) | Monkey-patching; easy to drift from reality | Mocking frameworks & container harnesses | Test doubles / module mocks via frameworks |
| **Concurrency Mental Model** | Value-isolated tasks, channels & `async`/`await` | Ownership + `Send`/`Sync` + `tokio`/threads | M:N `goroutine` scheduler + channels | GIL-bound threads or `asyncio` | OS threads + virtual threads | Single-threaded event loop + workers |

### Honest Positioning & Empirical Takeaways

- **Compared with Rust**: Rust remains unmatched when you need fine-grained memory layout, zero-copy raw pointers, or bare-metal kernels. Vitro intentionally omits manual `'a` lifetimes and procedural macros to keep local reasoning simple and static verification ~10× faster in local checks—while its `--backend native` mode still achieves parity with Rust on compute-bound prime counting and 12-core parallel workloads (see the [Backend Comparative Benchmark Report](./docs/cookbook/11-backend-benchmark-comparison.md)).
- **Compared with Go**: Go's preemptive M:N `goroutine` scheduler and netpoller excel at massive-fanout network gateways. Vitro pairs an OS-native `kqueue`/`epoll` non-blocking TCP reactor and bounded M:N worker pool with algebraic sum types, zero-`null` guarantees, compiler-checked effect boundaries, and built-in contracts for backend logic, though it does not yet match Go's preemptive green-thread runtime at tens of thousands of concurrent goroutines.
- **Compared with Python & TypeScript**: Python is the lingua franca of LLM pretraining data and AI scripting, and TypeScript dominates web full-stack development. Vitro does not compete for dynamic glue scripts or browser frontends; instead, it prevents runtime type drift, eliminates GIL bottlenecks on multi-core workloads, and locks down side-effect boundaries before code ships.
- **Compared with Java**: Java's HotSpot JIT and enterprise ecosystem make it a powerhouse for established corporate middleware. Vitro avoids reflection-heavy DI magic, runtime `null` pitfalls, and heavy JVM footprints in favor of transparent signatures and compact binaries.
- **What Benchmarks Actually Show (Including the Hard Truth)**: Local benchmarks on Apple Silicon confirm ~2–4 ms static checks and zero-`rustc` bundle packaging, plus native multi-core scaling matching Rust (`21.64 ms` vs. `21.19 ms` on 12 cores). At the same time, end-to-end AI Agent testing documented in [Chapter 11](./docs/cookbook/11-backend-benchmark-comparison.md) shows that while Vitro's toolchain automatically caught unauthorized effects and missing enum branches in `12.44 ms` of total tool time, low LLM pretraining exposure to a new language still cost more conversation turns and tokens than Rust or Python—making structured agent skills and concise JSON feedback essential. (Note: Go, Java, and TypeScript are compared conceptually above rather than via fabricated local timings.)

---

## Systems Capabilities & Flagship Examples

Vitro `0.0.1` pairs its pure-`std` VM and native AOT backend with a production cloud-native systems stack, interactive debugging, effect auditing, profiling, and verified caching:

- **Cloud-Native Protocol, Security & Observability Stack**: Mutable `ByteBuf` frame builders alongside CoW `Bytes` and pure `bits`; `crypto` (HMAC-SHA256, `constant_time_eq`, Base64/Base64URL, HS256 JWT, RFC 8439 ChaCha20-Poly1305 AEAD, `/dev/urandom` `random_bytes`); `tls` (`net.tcp` including mTLS); `proto` (Protobuf v3 varint/fields, gRPC framing, RFC 6455 WebSocket); `compress` (LZ4 block codec and CRC32); linear-time Thompson NFA `regex`; UTC RFC 3339 `time`; and `otel` (`obs.trace`) spans, metrics, and JSON export.
- **Reactor Async TCP, Process & FFI Primitives**: Non-blocking `kqueue` (macOS/BSD) / `epoll` (Linux) / `poll` fallback I/O reactor and bounded M:N worker pool powering `tcp.{accept_async, read_async, write_async}` (`net.tcp, async.io`) alongside blocking TCP and Unix domain sockets; durable binary `fs` operations (`read_bytes`, `read_range`, `write_bytes`, `append_bytes`, `sync`); `sys` process IDs (`sys.info`) and POSIX signal traps (`sys.signal`); `CancelToken` tree cancellation, `AtomicInt`, `RwCell<T>`, `Channel.recv_timeout`, and `async_io.{with_timeout, select_index}`; plus explicit `ffi` (`ffi.unsafe`) C symbol/buffer calls (`call_c`, `call_c_bytes`) and timed plugin subprocesses.
- **Incremental Tooling, Precompiled Prelude, DAP & Package Cache**: SHA-256 check caching (`vitro check --cache`), privileged-effect call-graph auditing (`vitro audit [--json]`), VM execution profiling (`vitro profile [--json | --flamegraph]`), pure-`std` DAP debugging (`vitro debug --dap [path]`), multi-module incremental `--backend native` builds linking a cached `libvitro_prelude.rlib` crate under `target/vitro-native/prelude-<hash>/` (with measured cold-vs-warm prelude rebuilds dropping from `1.32s` to `76ms` in crate benchmarks), and `vitro add` supporting `--path`, `--url`, and `--registry` with SHA-256 verification cached in `$HOME/.vitro/cache/registry/`.
- **Runnable Flagship Examples** (check, test, audit, profile, and run on both VM and `--backend native`):
  - [examples/mini_redis.vt](./examples/mini_redis.vt) — Mini Redis RESP2 protocol engine and server using `Bytes`, `bits`, binary AOF persistence (`fs.append_bytes`/`read_bytes`/`sync`), `RwCell<Map<String, KvEntry>>` with TTL expiry, `AtomicInt` metrics, loopback `tcp`, `CancelToken`, `sys.install_signal_trap`, and `mock` tests.
  - [examples/k8s_reconciler.vt](./examples/k8s_reconciler.vt) — Mini Kubernetes controller loop using `PodPhase`/`ReconcileAction` enums with `requires`/`ensures` contracts, `Channel.recv_timeout` workqueue, `CancelToken`, `async_io.select_index`/`with_timeout`, `AtomicInt` counters, and `http` + `json` API server/mock tests.
  - [examples/cloud_gateway.vt](./examples/cloud_gateway.vt) — Cloud-native zero-trust edge gateway combining `ByteBuf`, ChaCha20-Poly1305 AEAD, HS256 JWT + HMAC-SHA256, Protobuf/gRPC/WebSocket framing, LZ4 + CRC32, linear-time `regex` routing, RFC 3339 `time`, `otel` spans/metrics, `kqueue`/`epoll` async `tcp`, `CancelToken` shutdown, and `mock` + contract tests.

---

## Where to Start & Documentation Map

To install the standalone `vitro` toolchain, run your first project, or configure editor and Agent integrations, start with the **[User Guide](./docs/guide/README.md)**. To learn the language step by step through thematic backend & systems patterns—covering concurrency and the async reactor, the cloud-native systems stdlib, DAP/audit/profile tooling, benchmarks, and capstone systems services—read the **[13-Chapter Vitro Cookbook](./docs/cookbook/README.md)**, or browse the **[Documentation Hub](./docs/README.md)**.

### Repository Documentation

| Layer | Purpose |
| --- | --- |
| `README.md` / [README.zh-CN.md](./README.zh-CN.md) | Language manifesto, Agent-first philosophy, and ecosystem positioning |
| [CHANGELOG.md](./CHANGELOG.md) | Version-by-version user-visible changes and release notes |
| [docs/roadmap/](./docs/roadmap/README.md) | Requirements, iteration milestones, and future direction |
| [docs/architecture/](./docs/architecture/README.md) | Compiler/VM architecture design and formal language specifications |
| [docs/cookbook/](./docs/cookbook/README.md) | 13-chapter thematic textbook covering core language, concurrency & async reactor, systems stdlib, DAP/audit/profile, benchmarks, and capstone services |
| [docs/guide/](./docs/guide/README.md) | Installation, CLI reference, standard library, and Agent integration |
| [skills/vitro/SKILL.md](./skills/vitro/SKILL.md) | Portable Agent Skill equipping coding assistants to write and verify Vitro |

---

## Current Status & Honest Boundaries (`0.0.1`)

- **Standalone Pure-`std` Toolchain**: Bootstrapped from zero-dependency Rust (`edition = "2024"`), shipping 22 Cargo-aligned CLI subcommands (including `vitro audit`, `vitro profile`, `vitro lsp`, and `vitro debug --dap`), a built-in JSON-RPC LSP server, a pure-`std` DAP debugger, AST semantic editor, machine-readable JSON diagnostics, incremental `vitro check --cache`, and dual execution via a zero-`rustc` Copy-on-Write bytecode VM/bundle backend alongside multi-module incremental `--backend native` AOT builds linking a cached `libvitro_prelude.rlib`.
- **Backend & Systems Core Surface**: Supports multi-file packages (`vitro.toml` and `vitro.lock`), generics and traits (default methods, associated types, `dyn Trait`), first-class closures, structured multi-core concurrency (`Task<T>`, `Channel<T>` with `recv_timeout`, `CancelToken`, `AtomicInt`, `RwCell<T>`), `async`/`await` I/O (`with_timeout`, `select_index`) backed by a `kqueue`/`epoll` reactor and bounded M:N worker pool, CoW `Bytes`, `ByteBuf`, and `bits`, `tcp` (`net.tcp`) and Unix sockets, `crypto` (HMAC-SHA256, JWT HS256, ChaCha20-Poly1305 AEAD, `random_bytes`), `tls`, `proto` (Protobuf/gRPC/WebSocket), `compress` (LZ4/CRC32), Thompson NFA `regex`, RFC 3339 `time`, `otel`, binary/durable `fs`, `sys` signals, explicit `ffi` (`call_c`, `call_c_bytes`, `exec_plugin`), structured JSON codecs, HTTPS requests, embedded SQLite, and pure-`std` PostgreSQL Wire Protocol v3.
- **Dependency Resolution & Native Backend Limits**: `vitro add` supports local paths plus `--url` and `--registry` (`file://`, `http://`, `https://`) with SHA-256 verification and `$HOME/.vitro/cache/registry/` caching, though no hosted central public registry is operated yet; `--backend native` emits Rust and invokes local `rustc` (caching `libvitro_prelude.rlib` once) rather than targeting Cranelift or LLVM directly.
- **Nascent Ecosystem & Concurrency Scope**: Third-party libraries and public LLM pretraining corpora are still early-stage, and async I/O pairs an OS `kqueue`/`epoll` reactor with a bounded M:N worker pool rather than a Go-scale preemptive green-thread runtime—making pairing with [skills/vitro/SKILL.md](./skills/vitro/SKILL.md) and `--json` verification the recommended workflow today.
