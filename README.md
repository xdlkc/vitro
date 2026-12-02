# Vitro

English | [简体中文](./README.zh-CN.md)

> **Status: v2 Complete** — Full Rust compiler, multi-file `vitro.toml` modules (`import` / `pub`), user-defined generics (`<T>`), first-class `Fn` closures, control-flow & reachability analysis (`W3002`), comment-preserving canonical formatter, deterministic sandbox VM, seeded property contract tester, trace replay, native AOT binary builder, and AST-level semantic edit protocol implemented across 6 pure-`std` crates (`edition = "2024"`, zero external dependencies).

**Vitro** is a backend and systems programming language designed specifically for AI coding agents — prioritizing transparent local reasoning, explicit side effects, first-class contracts, millisecond incremental verification, deterministic sandbox replay, and fast native builds.

The name comes from Latin *vitrum* (glass) and *in vitro* (controlled, observable execution inside glass): every effect is visible at the boundary, and every failure can be reproduced deterministically.

> **Scope & Non-Goals**:
> - Vitro targets reliable backend services, storage/network infrastructure, CLI tools, parsers, and system components.
> - Vitro is **not** a dynamic glue/scripting language, **not** an LLM orchestration framework, and does **not** optimize for implicit syntactic sugar or metaprogramming magic at the expense of local reasoning.

---

## Documentation & Cookbook

- **[Vitro Cookbook (Chinese Textbook, 10 Chapters)](./docs/cookbook/README.md)** — Practical guide covering syntax, algebraic types, generics & closures, effects, contracts, *In Vitro* mocking & trace replay, multi-file modules & stdlib, native AOT builds, and the `task_hub` capstone project.
- **[Vitro v2 Language Specification](./docs/spec-v2.md)** — Complete v2 specification (`vitro.toml`, `import`/`pub`, `<T>` generics, `Fn` closures, CFA `W3002`, comment-preserving `fmt`, v2 stdlib, and `vitro new`).
- Earlier specs: [Vitro v1.0 Specification](./docs/spec-v1.md) | [Vitro v0.1 Specification](./docs/spec-v0.md).

---

## Quick Start

Requires Rust (`cargo` / `rustc`, Edition 2024) installed locally:

```bash
# 1. Run the full workspace test suite
cargo test --workspace

# 2. Scaffold a runnable multi-file Vitro project (`vitro.toml` + `src/`)
cargo run -p vitro-cli -- new target/my_app
cargo run -p vitro-cli -- check target/my_app

# 3. Check all examples (standalone .vt files AND multi-file `examples/task_hub`)
cargo run -p vitro-cli -- check examples/

# 4. Query symbol signatures and impact references
cargo run -p vitro-cli -- query --json examples/ledger.vt transfer
cargo run -p vitro-cli -- query --impact examples/task_hub/src/models.vt Task

# 5. Run unit tests + seeded 24-iteration property contract tests (with trace output)
cargo run -p vitro-cli -- test examples/

# 6. Execute the multi-file Task Hub service inside the deterministic VM
cargo run -p vitro-cli -- run examples/task_hub

# 7. Compile to a standalone native binary and run it
cargo run -p vitro-cli -- build examples/task_hub -o target/task_hub
./target/task_hub

# 8. Check comment-preserving canonical formatting or dry-run an AST semantic edit
cargo run -p vitro-cli -- fmt --check examples/
cargo run -p vitro-cli -- edit --json add-effect --dry-run examples/hello_service.vt main io.write
```

---

## Core Design Principles

1. **Transparent Local Reasoning (Zero Magic)**
   No implicit type coercions, no hidden global mutable state, no convention-based auto-wiring, and no opaque macro expansion. Functions explicitly declare required capabilities and side effects in their signatures (`effects [...]`), allowing an agent to understand I/O, network, or state boundaries without chasing deep call chains.

2. **Multi-File Modules, Generics & First-Class Closures (v2)**
   Organize services with [vitro.toml](./examples/task_hub/vitro.toml), `import` (`mod`, `mod::{A, B}`, `mod::*`), and `pub` visibility boundaries (`E1003` cycle detection, `E1004` privacy checks). Write reusable abstractions with `<T>` generics on `struct` / `enum` / `type` / `fn`, first-class `Fn(A) -> B` function values, and `List.{map, filter, fold, join}` pipelines without manual lifetime annotations.

3. **First-Class Contracts, CFA & Algebraic Types**
   Algebraic data types (`enum` / `struct`), exhaustive `match`, and explicit `Option<T>` / `Result<T, E>` (no `null`) eliminate entire classes of boundary bugs, reinforced by definite-return and unreachable-code analysis (`W3002`). Refinement types (`type Money = Int(1..=1_000_000_00)`) and `requires` / `ensures` contracts are fuzzed automatically with `SplitMix64` during `vitro test` and checked at runtime in both the VM and native AOT binaries.

4. **Deterministic *In Vitro* Sandbox & Trace Replay**
   External interactions — `io`, `sys_clock`, `fs`, `log`, `json`, `http`, `env`, `hash`, `task`, and user-defined `capability` handles — can be overridden deterministically with `mock` blocks (module-level or inline inside `test`), recorded as JSON traces (`--trace-dir`), and replayed offline via `vitro replay` without touching real I/O.

5. **Comment-Preserving Canonical Syntax, AST Edits & Native Builds**
   `vitro fmt` enforces an idempotent canonical form (`format(format(x)) == format(x)`) while preserving `//` comments. Structured JSON diagnostics (`--json`) emit error codes (`E0001`, `E1001`–`E1004`, `E2001`–`E2004`, `W3001`–`W3002`), exact spans, hints, and `add_effect` fixes, `vitro edit` applies AST-safe mutations, and `vitro build` compiles single-file or multi-file programs into standalone native executables via `rustc --edition 2024 -O` (`--emit-rust` inspects the generated Rust).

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

## Verification Loop & CLI Toolchain

```mermaid
flowchart LR
  New["Scaffold (vitro new)"] --> Agent["Agent Edit (vitro edit / fmt)"]
  Agent --> Check["Static Check (vitro check)"]
  Check --> Query["Symbol & Impact Query (vitro query)"]
  Query --> Test["VM Unit & Property Tests (vitro test)"]
  Test --> Replay["Deterministic Trace Replay (vitro replay)"]
  Replay --> Build["Native Binary Build (vitro build)"]
  Build -->|"JSON Diagnostics & Traces"| Agent
```

### CLI Subcommands (9 Subcommands)

| Command | Purpose |
| --- | --- |
| `vitro check [--json] <path...>` | Type, generic, closure, effect (`E2001`), mutability (`E2004`), loop/return CFA (`E2003`/`W3002`), visibility (`E1003`/`E1004`), and `match` (`E2002`) checks |
| `vitro query [--json] [--impact] <path> [symbol]` | Inspect signatures, effects, contracts, members, and caller/type impact references across files or projects |
| `vitro run [--json] <path>` | Static check and execute `fn main()` inside the deterministic VM (supports `.vt`, `vitro.toml`, or project dirs) |
| `vitro test [--json] [--trace-dir <dir>] <path...>` | Execute `test` blocks with `mock` overrides + 24-iteration `SplitMix64` property contract tests |
| `vitro replay [--json] [--source <path>] <trace.json>` | Replay a recorded capability trace deterministically offline and detect execution divergence |
| `vitro build [--emit-rust] [-o <output>] <path>` | Static check and AOT-compile a `.vt` file or multi-file project into a native binary (or emit Rust source) |
| `vitro fmt [--check] <path...>` | Format `.vt` files canonically while preserving `//` comments, or verify formatting in CI (`--check`) |
| `vitro edit [--json] <add-effect\|replace-fn\|add-variant> [--dry-run] <file.vt> <target> <value>` | Perform AST-backed semantic edits with comment preservation, automatic formatting, and re-checking |
| `vitro new <dir>` | Scaffold a runnable multi-file Vitro project (`vitro.toml`, `src/models.vt`, `src/main.vt`) |

---

## Built-In Types, Functions & Standard Capabilities

- **Types**: `Int`, `Float`, `Bool`, `String`, `Unit`, `Option<T>`, `Result<T, E>`, `List<T>`, `Map<K, V>`, `Range`, `Fn(P1, ...) -> R`
- **Pure Functions & Methods**:
  - `assert(cond, msg)`, `to_string(x)`, `min(a, b)`, `max(a, b)`, `parse_int(s)`
  - `String`: `+`, `.len()`, `.contains(s)`, `.starts_with(s)`, `.trim()`, `.to_upper()`, `.to_lower()`, `.split(sep)`, `.replace(from, to)`
  - `List<T>`: `xs[i]`, `.len()`, `.is_empty()`, `.get(i)`, `.push(v)`, `.map(f)`, `.filter(pred)`, `.fold(init, f)`, `.join(sep)` (for `List<String>`)
  - `Map<K, V>`: `Map::new()`, `m[k]`, `.get(k)`, `.set(k, v)`, `.remove(k)`, `.contains_key(k)`, `.len()`
- **Standard Capabilities** (implicitly available; extendable/shadowable via explicit `capability`):
  - `io.println` (`io.write`)
  - `sys_clock.now_ms` (`clock.now`)
  - `fs.read_text`, `fs.exists` (`fs.read`), `fs.write_text` (`fs.write`)
  - `log.info`, `log.warn` (`log.write`)
  - `env.args`, `env.get` (`env.read`)
  - `task.sleep_ms` (`clock.sleep`)
  - `json.stringify_str`, `json.stringify_int`, `json.pair`, `json.object`, `json.parse_object`, `json.get_str`, `json.get_int` (pure, 0 effects)
  - `hash.sha256` (pure, 0 effects)
  - `http.get`, `http.respond_once`, `http.serve(port, max_requests, handler)` (`net.http`)

---

## Repository Layout

```text
vitro/
├── Cargo.toml                        # Rust workspace manifest (edition 2024, resolver 3, zero external deps)
├── .gitignore                        # Git ignore rules
├── README.md                         # English project overview (this file)
├── README.zh-CN.md                   # Simplified Chinese project overview
├── docs/
│   ├── spec-v0.md                    # Initial Phase 0/1 language specification
│   ├── spec-v1.md                    # Vitro v1.0 specification & protocol reference
│   ├── spec-v2.md                    # Vitro v2 specification (multi-file, generics, closures, CFA, stdlib)
│   └── cookbook/                     # 10-chapter Chinese textbook & runnable examples
├── examples/
│   ├── hello_service.vt              # Complete runnable single-file service (VM + native binary + tests)
│   ├── ledger.vt                     # Account transfer example (Result, contracts, mocks, tests)
│   ├── rate_limit.vt                 # Sliding-window rate limiter (clock/kv capabilities, mocks, tests)
│   ├── kv_store.vt                   # WAL-backed KV state machine (exhaustive enum match, mocks, tests)
│   └── task_hub/                     # Flagship multi-file project (vitro.toml + models/store/service/main)
└── crates/
    ├── vitro-syntax/                 # Lexer, span/line index, AST, parser, comment-preserving formatter
    ├── vitro-check/                  # Project loader, type/generic/closure/CFA/effect/visibility checker, query
    ├── vitro-vm/                     # Multi-module deterministic VM, SplitMix64 contract fuzzer, trace & replay
    ├── vitro-codegen/                # Multi-module Rust emission and native AOT compilation via rustc
    ├── vitro-edit/                   # Comment-preserving AST semantic edits (`add-effect`, `replace-fn`, `add-variant`)
    └── vitro-cli/                    # `vitro` CLI (`check`, `query`, `run`, `test`, `replay`, `build`, `fmt`, `edit`, `new`)
```

See [docs/cookbook/README.md](./docs/cookbook/README.md), [docs/spec-v2.md](./docs/spec-v2.md), [docs/spec-v1.md](./docs/spec-v1.md), [docs/spec-v0.md](./docs/spec-v0.md), [examples/task_hub/vitro.toml](./examples/task_hub/vitro.toml), [Cargo.toml](./Cargo.toml), [examples/hello_service.vt](./examples/hello_service.vt), [examples/ledger.vt](./examples/ledger.vt), [examples/rate_limit.vt](./examples/rate_limit.vt), [examples/kv_store.vt](./examples/kv_store.vt), and [README.zh-CN.md](./README.zh-CN.md).
