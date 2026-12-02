# Vitro

English | [简体中文](./README.zh-CN.md)

> **Status: Vitro 0.0.1** — Standalone Cargo-parity toolchain (`19` subcommands including built-in `vitro lsp`), `vitro.toml` `[dependencies]` & `vitro.lock`, zero-`rustc` default bundle backend (`--backend bundle`) on a stack bytecode VM with `Arc::make_mut` Copy-on-Write collections alongside AOT native builds (`--backend native`), `target/debug` & `target/release` layout, multi-file `import`/`pub` modules, generics & Traits (`trait`/`impl`/default methods/associated types/`dyn Trait`), first-class `Fn` closures, structured multi-core concurrency (`Task<T>`, `Channel<T>`, `task.parallel_map`, concurrent `http.serve`), async I/O (`async`/`await`, `Future<T>`, `async_io`), structured JSON encode/`decode::<T>`, HTTPS `http.request`, embedded SQLite & pure-`std` PostgreSQL v3, CFA (`W3002`), comment-preserving formatter, deterministic sandbox replay, and AST semantic edit protocol across 6 pure-`std` Rust bootstrap crates (`edition = "2024"`, zero external dependencies).

**Vitro** is a backend and systems programming language designed specifically for AI coding agents — prioritizing transparent local reasoning, explicit side effects, first-class contracts, millisecond incremental verification, deterministic sandbox replay, and fast standalone or native builds.

The name comes from Latin *vitrum* (glass) and *in vitro* (controlled, observable execution inside glass): every effect is visible at the boundary, and every failure can be reproduced deterministically.

> **Scope & Non-Goals**:
> - Vitro targets reliable backend services, storage/network infrastructure, CLI tools, parsers, and system components.
> - Rust is **only the bootstrap host language** used to build the `vitro` compiler and VM binary; once installed, `vitro` operates as a standalone Cargo-parity toolchain whose default `vitro build` (`--backend bundle`) requires **zero `rustc`** at build or runtime.
> - Vitro is **not** a dynamic glue/scripting language, **not** an LLM orchestration framework, and does **not** optimize for implicit syntactic sugar or metaprogramming magic at the expense of local reasoning.

---

## Documentation & Cookbook

- **[Vitro Cookbook (Chinese Textbook)](./docs/cookbook/README.md)** — Practical 14-chapter guide covering syntax, algebraic types, generics & closures, effects, contracts, *In Vitro* mocking & trace replay, multi-file modules & stdlib, bundle/native builds, the `task_hub` capstone project, the [Backend Comparative Benchmark Report (Ch. 11)](./docs/cookbook/11-backend-benchmark-comparison.md), [Structured Concurrency & Multi-Core Channels (Ch. 12)](./docs/cookbook/12-concurrency.md), [Trait Interfaces, Bounded Generics & `async`/`await` Async I/O (Ch. 13)](./docs/cookbook/13-traits-and-async-io.md), and [Production I/O, CoW VM, `dyn Trait` & `vitro lsp` (Ch. 14)](./docs/cookbook/14-production-io-cow-and-lsp.md).
- **[Vitro 0.0.1 Language Specification](./docs/spec-v2.md)** — Complete `0.0.1` specification (`vitro.toml` `[dependencies]`, `vitro.lock`, `import`/`pub`, generics & Traits with default methods/associated types/`dyn Trait`, `Fn` closures, `Task<T>`/`Channel<T>`/`task.parallel_map`, `async`/`await`/`Future<T>`/`async_io`, structured `json`/`http`/`sqlite`/`pg`, CoW stack bytecode VM, CFA `W3002`, comment-preserving `fmt`, and 19 CLI subcommands including `vitro lsp`).
- Earlier historical specs: [Vitro v1.0 Specification](./docs/spec-v1.md) | [Vitro v0.1 Specification](./docs/spec-v0.md).

---

## Quick Start

### 1. One-Time Install (`vitro`)

Bootstrapping `vitro` from source requires Rust (`cargo` / `rustc`, Edition 2024) once:

```bash
export PATH="$HOME/.cargo/bin:$PATH"

# Verify the bootstrap compiler workspace
cargo test --workspace

# Install the standalone `vitro` binary and place it in $HOME/.vitro/bin
cargo install --path crates/vitro-cli --force
mkdir -p "$HOME/.vitro/bin" && cp "$HOME/.cargo/bin/vitro" "$HOME/.vitro/bin/vitro"
export PATH="$HOME/.vitro/bin:$PATH"

vitro --version
# vitro 0.0.1
```

Once installed, all day-to-day Vitro development uses `vitro` directly (no `cargo` wrapper needed, and default `vitro build` needs zero `rustc`).

### 2. Cargo-Parity Project Workflow

```bash
# 1. Scaffold a runnable multi-file project (vitro.toml version = "0.0.1" + src/ + .gitignore)
vitro new target/my_app
vitro check target/my_app

# Or initialize an existing directory in place (`cd my_dir && vitro init`)
mkdir -p target/existing_app && vitro init target/existing_app

# 2. Add a local path dependency (updates [dependencies] in vitro.toml and writes vitro.lock)
cd target/my_app
vitro add shared_lib --path ../existing_app
vitro tree
vitro metadata --json
cd ../..

# 3. Check all examples (standalone .vt files AND multi-file `examples/task_hub`)
vitro check examples/

# 4. Query symbol signatures, impact references, and generate Markdown API docs (`target/doc/`)
vitro query --json examples/ledger.vt transfer
vitro query --impact examples/task_hub/src/models.vt Task
vitro doc examples/task_hub

# 5. Run unit tests + seeded 24-iteration property contract tests
vitro test examples/

# 6. Execute inside the deterministic VM (and forward CLI args via `-- <args...>`)
vitro run examples/task_hub -- --env prod

# 7. Default bundle build (`--backend bundle`, zero rustc) -> target/debug/ & target/release/
vitro build examples/task_hub
./examples/task_hub/target/debug/task_hub

# Optional: release native AOT build via `rustc -O`
vitro build --release --backend native examples/task_hub
./examples/task_hub/target/release/task_hub

# 8. Check comment-preserving canonical formatting, dry-run an AST edit, or clean `target/`
vitro fmt --check examples/
vitro edit --json add-effect --dry-run examples/hello_service.vt main io.write
vitro clean target/my_app
```

---

## Core Design Principles

1. **Transparent Local Reasoning (Zero Magic)**
   No implicit type coercions, no hidden global mutable state, no convention-based auto-wiring, and no opaque macro expansion. Functions explicitly declare required capabilities and side effects in their signatures (`effects [...]`), allowing an agent to understand I/O, network, or state boundaries without chasing deep call chains.

2. **Multi-File Packages, Path Dependencies & Visibility (`0.0.1`)**
   Organize services with [vitro.toml](./examples/task_hub/vitro.toml) (`version = "0.0.1"`), `[dependencies]` (`dep = { path = "../dep" }`), deterministic `vitro.lock` (`sha256:` package checksums), `import` (`mod`, `mod::{A, B}`, `mod::*`), and `pub` visibility boundaries (`E1003` cycle detection, `E1004` privacy checks). Write reusable abstractions with `<T>` generics on `struct` / `enum` / `type` / `fn`, first-class `Fn(A) -> B` function values, and `List.{map, filter, fold, join}` pipelines without manual lifetime annotations.

3. **First-Class Contracts, CFA & Algebraic Types**
   Algebraic data types (`enum` / `struct`), exhaustive `match`, and explicit `Option<T>` / `Result<T, E>` (no `null`) eliminate entire classes of boundary bugs, reinforced by definite-return and unreachable-code analysis (`W3002`). Refinement types (`type Money = Int(1..=1_000_000_00)`) and `requires` / `ensures` contracts are fuzzed automatically with `SplitMix64` during `vitro test` and checked at runtime in both the VM/bundle and native AOT binaries.

4. **Deterministic *In Vitro* Sandbox & Trace Replay**
   External interactions — `io`, `sys_clock`, `fs`, `log`, `json`, `http`, `env`, `hash`, `task`, and user-defined `capability` handles — can be overridden deterministically with `mock` blocks (module-level or inline inside `test`), recorded as JSON traces (`--trace-dir`), and replayed offline via `vitro replay` without touching real I/O.

5. **Zero-Rust Bundle Executables & Optional Native AOT Builds**
   `vitro fmt` enforces an idempotent canonical form (`format(format(x)) == format(x)`) while preserving `//` comments. Structured JSON diagnostics (`--json`) emit error codes (`E0001`, `E1001`–`E1004`, `E2001`–`E2004`, `W3001`–`W3002`), exact spans, hints, and `add_effect` fixes, and `vitro edit` applies AST-safe mutations. By default, `vitro build` (`--backend bundle`) writes a self-contained executable bundle (`target/debug/<pkg>` or `target/release/<pkg>` with `--release`) executed via `vitro __exec` with zero `rustc` dependency; passing `--backend native` emits pure-`std` Edition 2024 Rust (`--emit-rust` to inspect) and compiles natively with `rustc -O`.

---

## Language Preview (`.vt`)

Excerpt from [examples/task_hub/src/service.vt](./examples/task_hub/src/service.vt) (cross-module imports, contracts, closures, generic `Page<Task>`, and inline mocks):

```text
module service

import models::{Page, Task, make_page, status_label}
import store::{audit_sink, parse_task, record_audit}

pub fn filter_priority(tasks: List<Task>, min_priority: Int) -> List<Task>
  requires min_priority >= 1 && min_priority <= 5
{
  tasks.filter(|t| t.priority >= min_priority)
}

pub fn format_summaries(tasks: List<Task>) -> List<String> {
  tasks.map(|t| "#" + to_string(t.id) + " " + t.title + " [" + status_label(t.status) + "]")
}

pub fn paginate_priority(
  tasks: List<Task>,
  min_priority: Int,
  page_num: Int,
) -> Page<Task>
  requires min_priority >= 1 && min_priority <= 5 && page_num >= 1
  ensures |p| p.page == page_num && p.total >= 0
{
  let matched = filter_priority(tasks, min_priority)
  make_page(matched, matched.len(), page_num)
}
```

---

## Verification Loop & Cargo-Parity CLI

```mermaid
flowchart LR
  New["Scaffold (vitro new / init)"] --> Deps["Deps (vitro add / remove / tree)"]
  Deps --> Agent["Edit and Format (vitro edit / fmt)"]
  Agent --> Check["Static Check (vitro check)"]
  Check --> Query["Inspect (vitro query / doc / metadata)"]
  Query --> Test["VM and Fuzz Tests (vitro test)"]
  Test --> Replay["Trace Replay (vitro replay)"]
  Replay --> Build["Bundle or Native Build (vitro build / install)"]
  Build -->|"JSON Diagnostics and Traces"| Agent
```

### CLI Subcommands (19 Subcommands Including `vitro lsp`)

Commands that inspect or build a project default to `.` when no `<path>` is provided and `vitro.toml` exists in the current directory.

| Command | Purpose |
| --- | --- |
| `vitro new <dir>` | Scaffold a runnable multi-file project (`vitro.toml` at `0.0.1`, `src/models.vt`, `src/main.vt`, `.gitignore`) |
| `vitro init [dir]` | Initialize `vitro.toml` (`0.0.1`) and `src/main.vt` in an existing directory (without overwriting existing `src/main.vt`) |
| `vitro add <name> --path <dir>` | Validate target `vitro.toml`, add `[dependencies]` entry in `./vitro.toml`, and regenerate `vitro.lock` |
| `vitro remove <name>` | Remove a dependency from `./vitro.toml` and regenerate `vitro.lock` |
| `vitro check [--json] [path...]` | Type, generic, closure, effect (`E2001`), mutability (`E2004`), loop/return CFA (`E2003`/`W3002`), visibility (`E1003`/`E1004`), and `match` (`E2002`) checks |
| `vitro build [--release] [--backend bundle\|native] [--emit-rust] [-o <output>] [path]` | Build project or `.vt` file into `target/debug/<pkg>` or `target/release/<pkg>` (`bundle` default needs zero `rustc`; `native` compiles AOT via `rustc -O`) |
| `vitro run [--release] [--json] [path] [-- <args...>]` | Static check and execute `fn main()` inside the deterministic VM, forwarding `-- <args...>` to `env.args()` |
| `vitro test [--json] [--trace-dir <dir>] [path...]` | Execute `test` blocks with `mock` overrides + 24-iteration `SplitMix64` property contract tests |
| `vitro replay [--json] [--source <path>] <trace.json>` | Replay a recorded capability trace deterministically offline and detect execution divergence |
| `vitro fmt [--check] [path...]` | Format `.vt` files canonically while preserving `//` comments, or verify formatting in CI (`--check`) |
| `vitro query [--json] [--impact] [path] [symbol]` | Inspect signatures, effects, contracts, members, and caller/type impact references across files or projects |
| `vitro edit [--json] <add-effect\|replace-fn\|add-variant> [--dry-run] <file.vt> <target> <value>` | Perform AST-backed semantic edits with comment preservation, automatic formatting, and re-checking |
| `vitro doc [-o <dir>] [path]` | Generate Markdown API reference files into `target/doc/` (or `-o <dir>`) from `pub` items, comments, signatures, effects, and contracts |
| `vitro tree [--json] [path]` | Display the resolved package dependency and module import tree |
| `vitro metadata [--json] [path]` | Print package manifest, dependencies, resolved modules, and entry metadata |
| `vitro clean [path]` | Remove the `target/` build directory |
| `vitro install [--backend bundle\|native] [--root <dir>] [path]` | Build and install binary into `<root>/bin/<name>` (default `$HOME/.vitro`) |
| `vitro uninstall [--root <dir>] <name>` | Remove an installed binary from `<root>/bin/<name>` (default `$HOME/.vitro`) |
| `vitro lsp [--stdio]` | Start a pure-`std` JSON-RPC 2.0 Language Server Protocol (LSP) server over stdio |

### Project Manifest, Lockfile & `target/` Layout

- **`vitro.toml`**: Declares `[package]` (`name`, `version` defaulting to `"0.0.1"`, `entry` defaulting to `"src/main.vt"`) and optional `[dependencies]` (`dep = { path = "../dep" }` or `dep = "../dep"`), resolved transitively across `src/<submod>.vt`, `src/lib.vt`, and `src/main.vt`.
- **`vitro.lock`**: Automatically maintained by `vitro add` / `vitro remove` with `version = 1` and `[[package]]` entries recording `name`, `version`, `path`, and deterministic `checksum = "sha256:..."` over all `.vt` sources.
- **`target/`**: Build outputs follow Cargo conventions — `target/debug/<pkg>` (default), `target/release/<pkg>` (`--release`), and `target/doc/` (`vitro doc`).

---

## Built-In Types, Functions & Standard Capabilities

- **Types**: `Int`, `Float`, `Bool`, `String`, `Unit`, `Option<T>`, `Result<T, E>`, `List<T>`, `Map<K, V>`, `Range`, `Fn(P1, ...) -> R`, `Task<T>`, `Channel<T>`, `Future<T>`, `dyn Trait`
- **Pure Functions & Methods**:
  - `assert(cond, msg)`, `to_string(x)`, `min(a, b)`, `max(a, b)`, `parse_int(s)`
  - `String`: `+`, `.len()`, `.contains(s)`, `.starts_with(s)`, `.trim()`, `.to_upper()`, `.to_lower()`, `.split(sep)`, `.replace(from, to)`
  - `List<T>` (`Arc::make_mut` CoW): `xs[i]`, `.len()`, `.is_empty()`, `.get(i)`, `.push(v)`, `.map(f)`, `.filter(pred)`, `.fold(init, f)`, `.join(sep)` (for `List<String>`)
  - `Map<K, V>` (`Arc::make_mut` CoW): `Map::new()`, `m[k]`, `.get(k)`, `.set(k, v)`, `.remove(k)`, `.contains_key(k)`, `.len()`
  - `Task<T>` / `Channel<T>` / `Future<T>`: `task.join() -> Result<T, String>`, `Channel::new()`, `.send(v)`, `.recv()`, `.try_recv()`, `.close()`, `fut.await`, `fut.is_ready()`
- **Standard Capabilities** (implicitly available; extendable/shadowable via explicit `capability`):
  - `io.println` (`io.write`)
  - `sys_clock.now_ms` (`clock.now`)
  - `fs.read_text`, `fs.exists` (`fs.read`), `fs.write_text` (`fs.write`)
  - `log.info`, `log.warn` (`log.write`)
  - `env.args`, `env.get` (`env.read`)
  - `task.sleep_ms` (`clock.sleep`), `task.spawn`, `task.parallel_map` (`task.spawn`)
  - `async_io.sleep_ms`, `yield_now`, `read_text`, `write_text`, `http_get`, `http_post`, `http_request`, `http_serve`, `join_all`, `race`, `block_on` (`async.io`)
  - `json.encode`, `json.encode_pretty`, `json.decode::<T>`, `json.stringify_str`, `json.stringify_int`, `json.pair`, `json.object`, `json.parse_object`, `json.parse_list`, `json.get_str`, `json.get_int`, `json.get_bool`, `json.get_float`, `json.get_path` (pure, 0 effects)
  - `hash.sha256` (pure, 0 effects)
  - `http.get`, `http.post`, `http.request`, `http.respond_once`, `http.serve(port, max_requests, handler)` (supports HTTPS & concurrent per-connection OS threads)
  - `sqlite.query`, `sqlite.query_params` (`db.read`), `sqlite.exec`, `sqlite.exec_params` (`db.write`)
  - `pg.query`, `pg.query_params` (`db.read`), `pg.exec`, `pg.exec_params` (`db.write`, pure-`std` Postgres Wire Protocol v3.0)

---

## Repository Layout

```text
vitro/
├── Cargo.toml                        # Rust bootstrap workspace (version = "0.0.1", edition 2024, zero external deps)
├── .gitignore                        # Git ignore rules
├── README.md                         # English project overview (this file)
├── README.zh-CN.md                   # Simplified Chinese project overview
├── docs/
│   ├── spec-v0.md                    # Initial Phase 0/1 language specification
│   ├── spec-v1.md                    # Vitro v1.0 specification & protocol reference
│   ├── spec-v2.md                    # Vitro 0.0.1 language & toolchain specification
│   └── cookbook/                     # Chinese textbook & runnable examples
├── skills/
│   └── vitro/SKILL.md                # Portable AI coding agent skill for Vitro 0.0.1
├── examples/
│   ├── hello_service.vt              # Complete runnable single-file service (VM + bundle/native + tests)
│   ├── ledger.vt                     # Account transfer example (Result, contracts, mocks, tests)
│   ├── rate_limit.vt                 # Sliding-window rate limiter (clock/kv capabilities, mocks, tests)
│   ├── kv_store.vt                   # WAL-backed KV state machine (exhaustive enum match, mocks, tests)
│   ├── concurrent_pipeline.vt        # Multi-core concurrency (`task.parallel_map`, `task.spawn`, `Channel<T>`)
│   ├── traits_and_async.vt           # Traits, bounded generics (`<T: ...>`), `async fn`/`.await`, and `async_io`
│   ├── p0_p2_showcase.vt             # P0-P2 showcase (JSON codec, SQLite, CoW collections, default methods, assoc types, dyn Trait)
│   └── task_hub/                     # Flagship multi-file project (vitro.toml + models/store/service/main)
└── crates/
    ├── vitro-syntax/                 # Lexer, span/line index, AST, parser, comment-preserving formatter
    ├── vitro-check/                  # Project & dependency loader, lockfile, type/CFA/effect/visibility checker, query
    ├── vitro-vm/                     # Multi-module stack bytecode VM, CoW collections, bundle runtime, fuzzer, trace & replay
    ├── vitro-codegen/                # Multi-module Rust emission (CoW, traits, dyn Trait) and optional native AOT compilation
    ├── vitro-edit/                   # Comment-preserving AST semantic edits (`add-effect`, `replace-fn`, `add-variant`)
    └── vitro-cli/                    # Standalone Cargo-parity `vitro` CLI (19 subcommands incl. `vitro lsp` + `__exec` bundle runner)
```

See [skills/vitro/SKILL.md](./skills/vitro/SKILL.md), [docs/cookbook/README.md](./docs/cookbook/README.md), [docs/cookbook/14-production-io-cow-and-lsp.md](./docs/cookbook/14-production-io-cow-and-lsp.md), [docs/spec-v2.md](./docs/spec-v2.md), [docs/spec-v1.md](./docs/spec-v1.md), [docs/spec-v0.md](./docs/spec-v0.md), [examples/task_hub/vitro.toml](./examples/task_hub/vitro.toml), [Cargo.toml](./Cargo.toml), [examples/hello_service.vt](./examples/hello_service.vt), [examples/ledger.vt](./examples/ledger.vt), [examples/rate_limit.vt](./examples/rate_limit.vt), [examples/kv_store.vt](./examples/kv_store.vt), [examples/concurrent_pipeline.vt](./examples/concurrent_pipeline.vt), [examples/traits_and_async.vt](./examples/traits_and_async.vt), [examples/p0_p2_showcase.vt](./examples/p0_p2_showcase.vt), and [README.zh-CN.md](./README.zh-CN.md).
