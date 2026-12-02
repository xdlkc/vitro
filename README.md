# Vitro

English | [简体中文](./README.zh-CN.md)

> **Status: v1.0 Complete** — Full Rust compiler, deterministic sandbox VM, seeded property contract tester, trace replay, native AOT binary builder, canonical formatter, and AST-level semantic edit protocol implemented across 6 pure-`std` crates (`edition = "2024"`, zero external dependencies).

**Vitro** is a backend and systems programming language designed specifically for AI coding agents — prioritizing transparent local reasoning, explicit side effects, first-class contracts, millisecond incremental verification, deterministic sandbox replay, and fast native builds.

The name comes from Latin *vitrum* (glass) and *in vitro* (controlled, observable execution inside glass): every effect is visible at the boundary, and every failure can be reproduced deterministically.

> **Scope & Non-Goals**:
> - Vitro targets reliable backend services, storage/network infrastructure, CLI tools, parsers, and system components.
> - Vitro is **not** a dynamic glue/scripting language, **not** an LLM orchestration framework, and does **not** optimize for implicit syntactic sugar or metaprogramming magic at the expense of local reasoning.

---

## Quick Start

Requires Rust (`cargo` / `rustc`, Edition 2024) installed locally:

```bash
# 1. Run the full workspace test suite
cargo test --workspace

# 2. Check all examples with static type, effect, and exhaustiveness verification
cargo run -p vitro-cli -- check examples/

# 3. Query symbol signatures and impact references
cargo run -p vitro-cli -- query --json examples/ledger.vt transfer
cargo run -p vitro-cli -- query --impact examples/ledger.vt TransferErr

# 4. Run unit tests + seeded 24-iteration property contract tests (with trace output)
cargo run -p vitro-cli -- test examples/

# 5. Execute the runnable backend service example inside the deterministic VM
cargo run -p vitro-cli -- run examples/hello_service.vt

# 6. Compile to a standalone native binary and run it
cargo run -p vitro-cli -- build examples/hello_service.vt -o target/hello_service
./target/hello_service

# 7. Check canonical formatting or dry-run an AST semantic edit
cargo run -p vitro-cli -- fmt --check examples/
cargo run -p vitro-cli -- edit --json add-effect --dry-run examples/hello_service.vt main io.write
```

---

## Core Design Principles

1. **Transparent Local Reasoning (Zero Magic)**
   No implicit type coercions, no hidden global mutable state, no convention-based auto-wiring, and no opaque macro expansion. Functions explicitly declare required capabilities and side effects in their signatures (`effects [...]`), allowing an agent to understand I/O, network, or state boundaries without chasing deep call chains.

2. **First-Class Contracts & Algebraic Types**
   Algebraic data types (`enum` / `struct`), exhaustive `match`, and explicit `Option<T>` / `Result<T, E>` (no `null`) eliminate entire classes of boundary bugs. Refinement types (`type Money = Int(1..=1_000_000_00)`) and `requires` / `ensures` contracts are enforced statically where applicable, fuzzed automatically with `SplitMix64` during `vitro test`, and checked at runtime in both the VM and native AOT binaries.

3. **Deterministic *In Vitro* Sandbox & Trace Replay**
   External interactions — `io`, `sys_clock`, `fs`, `log`, `json`, `http`, and user-defined `capability` handles — can be overridden deterministically with `mock` blocks (module-level or inline inside `test`), recorded as JSON traces (`--trace-dir`), and replayed offline via `vitro replay` without touching real I/O.

4. **Canonical Syntax, AST Edits & Machine Diagnostics**
   `vitro fmt` enforces a single idempotent canonical form (`format(format(x)) == format(x)`). Structured JSON diagnostics (`--json`) emit error codes (`E0001`–`E2004`, `W3001`), exact spans, hints, and `add_effect` fixes, while `vitro edit` applies AST-safe mutations (`add-effect`, `replace-fn`, `add-variant`) and immediately re-checks the module.

5. **Zero-Dependency Native AOT Compilation**
   `vitro build` compiles type-checked `.vt` modules into standalone native executables via `rustc --edition 2024 -O` (`--emit-rust` inspects the generated Rust code directly).

---

## Language Preview (`.vt`)

Excerpt from [examples/hello_service.vt](./examples/hello_service.vt) (runs cleanly via both `vitro run` and `vitro build`, and passes `vitro test`):

```text
module service::hello

type ServiceName = String(len >= 1)
type Weight = Int(1..=100)

struct Request {
  id: Int,
  route: String,
  weight: Weight,
}

enum RouteOutcome {
  Served { route: String, cost: Int },
  Skipped(String),
  Rejected { code: Int, reason: String },
}

fn evaluate_request(service: ServiceName, req: Request) -> RouteOutcome
  requires req.id >= 0
  ensures |out| match out {
    RouteOutcome::Served { cost, .. } => cost > 0,
    RouteOutcome::Skipped(_) => true,
    RouteOutcome::Rejected { code, .. } => code >= 400,
  }
{
  let clean_route = req.route.trim().to_lower()
  if !clean_route.starts_with("/") {
    return RouteOutcome::Rejected {
      code: 400,
      reason: "invalid route in " + service,
    }
  }
  if clean_route == "/healthz" {
    return RouteOutcome::Skipped("healthcheck")
  }
  RouteOutcome::Served {
    route: clean_route,
    cost: req.weight * 2,
  }
}
```

---

## Verification Loop & CLI Toolchain

```mermaid
flowchart LR
  Agent["Agent Edit (vitro edit / fmt)"] --> Check["Static Check (vitro check)"]
  Check --> Query["Symbol & Impact Query (vitro query)"]
  Query --> Test["VM Unit & Property Tests (vitro test)"]
  Test --> Replay["Deterministic Trace Replay (vitro replay)"]
  Replay --> Build["Native Binary Build (vitro build)"]
  Build -->|"JSON Diagnostics & Traces"| Agent
```

### CLI Subcommands

| Command | Purpose |
| --- | --- |
| `vitro check [--json] <path...>` | Type, effect (`E2001`), mutability (`E2004`), loop control (`E2003`), and exhaustive `match` (`E2002`) checks |
| `vitro query [--json] [--impact] <file.vt> [symbol]` | Inspect signatures, effects, contracts, members, and caller/type impact references |
| `vitro run [--json] <file.vt>` | Static check and execute `fn main()` inside the deterministic VM |
| `vitro test [--json] [--trace-dir <dir>] <path...>` | Execute `test` blocks with `mock` overrides + 24-iteration `SplitMix64` property contract tests |
| `vitro replay [--json] [--source <file.vt>] <trace.json>` | Replay a recorded capability trace deterministically offline and detect execution divergence |
| `vitro build [--emit-rust] [-o <output>] <file.vt>` | Static check and AOT-compile a `.vt` module into a native binary (or emit Rust source) |
| `vitro fmt [--check] <path...>` | Format `.vt` files canonically or verify formatting in CI (`--check`) |
| `vitro edit [--json] <add-effect\|replace-fn\|add-variant> [--dry-run] ...` | Perform AST-backed semantic edits with automatic formatting and re-checking |

---

## Built-In Types, Functions & Standard Capabilities

- **Types**: `Int`, `Float`, `Bool`, `String`, `Unit`, `Option<T>`, `Result<T, E>`, `List<T>`, `Map<K, V>`, `Range`
- **Pure Functions & Methods**:
  - `assert(cond, msg)`, `to_string(x)`, `min(a, b)`, `max(a, b)`
  - `String`: `+`, `.len()`, `.contains(s)`, `.starts_with(s)`, `.trim()`, `.to_upper()`, `.to_lower()`
  - `List<T>`: `xs[i]`, `.len()`, `.is_empty()`, `.get(i)`, `.push(v)`
  - `Map<K, V>`: `Map::new()`, `m[k]`, `.get(k)`, `.set(k, v)`, `.remove(k)`, `.contains_key(k)`, `.len()`
- **Standard Capabilities** (implicitly available; extendable/shadowable via explicit `capability`):
  - `io.println` (`io.write`)
  - `sys_clock.now_ms` (`clock.now`)
  - `fs.read_text`, `fs.exists` (`fs.read`), `fs.write_text` (`fs.write`)
  - `log.info`, `log.warn` (`log.write`)
  - `json.stringify_str`, `json.stringify_int`, `json.pair`, `json.object` (pure, 0 effects)
  - `http.get`, `http.respond_once` (`net.http`)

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
│   └── spec-v1.md                    # Complete Vitro v1.0 specification & protocol reference
├── examples/
│   ├── hello_service.vt              # Complete runnable backend service (VM + native binary + tests)
│   ├── ledger.vt                     # Account transfer example (Result, contracts, mocks, tests)
│   ├── rate_limit.vt                 # Sliding-window rate limiter (clock/kv capabilities, mocks, tests)
│   └── kv_store.vt                   # WAL-backed KV state machine (exhaustive enum match, mocks, tests)
└── crates/
    ├── vitro-syntax/                 # Lexer, span/line index, AST, recursive-descent parser, formatter
    ├── vitro-check/                  # Type, effect, loop, exhaustiveness checker, JSON report, impact query
    ├── vitro-vm/                     # Deterministic VM, SplitMix64 contract fuzzer, trace recorder & replay
    ├── vitro-codegen/                # Rust emission and native AOT compilation via rustc
    ├── vitro-edit/                   # AST-backed semantic edit operations (`add-effect`, `replace-fn`, `add-variant`)
    └── vitro-cli/                    # `vitro` CLI binary (`check`, `query`, `run`, `test`, `replay`, `build`, `fmt`, `edit`)
```

See [docs/spec-v1.md](./docs/spec-v1.md), [docs/spec-v0.md](./docs/spec-v0.md), [Cargo.toml](./Cargo.toml), [examples/hello_service.vt](./examples/hello_service.vt), [examples/ledger.vt](./examples/ledger.vt), [examples/rate_limit.vt](./examples/rate_limit.vt), [examples/kv_store.vt](./examples/kv_store.vt), and [README.zh-CN.md](./README.zh-CN.md).
