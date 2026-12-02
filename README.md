# Vitro

English | [简体中文](./README.zh-CN.md)

> **Status: v0.1 Prototype (Phase 1 Frontend Implemented)** — The Rust compiler frontend (`vitro-syntax`, `vitro-check`, `vitro-cli`) implements `vitro check` (including `--json` diagnostics) and `vitro query`. Sandbox execution (`vitro test`, `vitro replay`) and native codegen remain **Planned**.

**Vitro** is a backend and systems programming language designed specifically for AI coding agents — prioritizing transparent local reasoning, explicit side effects, first-class contracts, millisecond incremental verification, and deterministic sandbox replay.

The name comes from Latin *vitrum* (glass) and *in vitro* (controlled, observable execution inside glass): every effect is visible at the boundary, and every failure can be reproduced deterministically.

> **Scope & Non-Goals**:
> - Vitro targets reliable backend services, storage/network infrastructure, CLI tools, parsers, and system components.
> - Vitro is **not** a dynamic glue/scripting language, **not** an LLM orchestration framework, and does **not** optimize for implicit syntactic sugar or metaprogramming magic at the expense of local reasoning.

---

## Quick Start

Requires Rust (`cargo` / `rustc`) installed locally:

```bash
# Run all workspace unit and CLI integration tests
cargo test --workspace

# Check all golden backend examples
cargo run -p vitro-cli -- check examples/

# Emit machine-native JSON diagnostics
cargo run -p vitro-cli -- check --json examples/

# Query symbol signature, effects, and contract count
cargo run -p vitro-cli -- query --json examples/ledger.vt transfer
```

---

## Core Design Principles

1. **Transparent Local Reasoning (Zero Magic)**
   No implicit type coercions, no hidden global mutable state, no convention-based auto-wiring, and no opaque macro expansion. Functions explicitly declare required capabilities and side effects in their signatures (`effects [...]`), allowing an agent to understand I/O, network, or state boundaries without chasing deep call chains.

2. **First-Class Contracts & Algebraic Types**
   Algebraic data types (`enum` / `struct`), exhaustive `match`, and explicit `Option<T>` / `Result<T, E>` (no `null`) eliminate entire classes of boundary bugs. Refinement types and `requires` / `ensures` contracts make business invariants part of the function interface, checked statically where decidable and compiled into property tests or runtime assertions in later phases.

3. **Millisecond Agent Verification Loop**
   Agents iterate through tight generate-check-repair cycles where slow full-project rebuilds destroy velocity. Vitro prioritizes function-level and module-level incremental verification, defaulting to predictable value semantics with localized mutability (`let mut`) while reserving explicit low-level control for performance-critical paths.

4. **Canonical Syntax & Machine-Native Diagnostics**
   One canonical form per construct minimizes generation ambiguity and diff noise. Instead of human-formatted terminal logs or verbose trait-bound stack traces, the compiler exposes structured JSON diagnostics (error codes, exact AST spans, hints, and candidate fixes such as `add_effect`) plus compiler-backed symbol queries to prevent API hallucinations.

5. **Deterministic *In Vitro* Execution (Planned for Phase 2)**
   All external interactions — filesystem, network, clock, and randomness — flow through declared `capability` handles. Any failing test or trace can be captured and replayed deterministically inside an isolated sandbox with structured state snapshots.

---

## Language Preview (`.vt`)

Excerpt from [examples/ledger.vt](./examples/ledger.vt) (checked cleanly by `vitro check`):

```text
module ledger::transfer

type AccountId = String(len == 16)
type Money = Int(1..=1_000_000_00)
type Timestamp = Int(0..)

enum TransferErr {
  InsufficientFunds { available: Int, requested: Int },
  AccountFrozen(AccountId),
  StorageError(String),
}

capability db {
  fn load_account(id: AccountId) -> Result<Account, TransferErr> effects [db.read]
  fn commit_transfer(
    from: AccountId,
    to: AccountId,
    amount: Money,
    at: Timestamp,
  ) -> Result<Receipt, TransferErr> effects [db.write]
}

fn transfer(
  from: AccountId,
  to: AccountId,
  amount: Money,
) -> Result<Receipt, TransferErr>
  effects [db.read, db.write, clock.now, audit.log]
  requires from != to
  ensures |res| match res {
    Ok(r) => r.amount == amount,
    Err(_) => true,
  }
{
  let src = db.load_account(from)?
  if src.frozen {
    return Err(TransferErr::AccountFrozen(from))
  }
  if src.balance < amount {
    return Err(TransferErr::InsufficientFunds {
      available: src.balance,
      requested: amount,
    })
  }

  let receipt = db.commit_transfer(from, to, amount, clock.now())?
  audit.log("transfer.ok", receipt.id)
  Ok(receipt)
}
```

---

## Verification Loop & CLI Toolchain

Vitro treats the compiler and sandbox runtime as a structured feedback engine for coding agents:

```mermaid
flowchart LR
  Agent["Agent Edit (AST or Source)"] --> Check["Type, Effect & Exhaustiveness Check"]
  Check --> Contracts["Contract & Property Verification (Planned)"]
  Contracts --> Sandbox["Deterministic Sandbox Replay (Planned)"]
  Sandbox -->|"Structured JSON Diagnostics & Fix Hints"| Agent
```

### CLI Subcommands

| Command | Status | Purpose |
| --- | --- | --- |
| `vitro check [--json] <path...>` | Implemented | Run static type, effect (`E2001`), mutability (`E2004`), and exhaustive `match` (`E2002`) checks |
| `vitro query [--json] <file.vt> [symbol]` | Implemented | Query exact signatures, effect sets, contracts, and fields/variants from the parsed module |
| `vitro test [target]` | Planned | Execute unit tests and auto-derived property tests from `requires` / `ensures` contracts |
| `vitro replay <trace>` | Planned | Deterministically replay a recorded failure trace inside the *in vitro* capability sandbox |

---

## Roadmap

- **Phase 0 — Language Specification & Core IR** *(Initial spec drafted)*: Formalize syntax, effect/capability system, value-semantics memory model, and contract representation in [docs/spec-v0.md](./docs/spec-v0.md).
- **Phase 1 — Incremental Frontend & Machine Diagnostics** *(v0.1 prototype implemented)*: Lexer, parser, type/effect/exhaustiveness checker, JSON diagnostics, and `vitro check` / `vitro query` CLI.
- **Phase 2 — Deterministic Sandbox & Contract Engine** *(Planned)*: Capability-injected VM/test runner, property-based contract verifier, and deterministic trace replay.
- **Phase 3 — Native Codegen & Core Backend Stdlib** *(Planned)*: Cranelift native backend along with a stable, batteries-included standard library (HTTP, JSON, SQL, structured logging, concurrency).
- **Phase 4 — Semantic / AST Agent Editing Protocol** *(Planned)*: Symbol-level and AST-node-level edit/refactor primitives so agents can modify code without fragile line-based diffs.

---

## Repository Layout

```text
vitro/
├── Cargo.toml                        # Rust workspace manifest (edition 2024, zero external deps)
├── .gitignore                        # Git ignore rules
├── README.md                         # English project overview (this file)
├── README.zh-CN.md                   # Simplified Chinese project overview
├── docs/
│   └── spec-v0.md                    # Phase 0/1 language specification & diagnostic codes
├── examples/
│   ├── ledger.vt                     # Account transfer example (Result, contracts, effects)
│   ├── rate_limit.vt                 # Sliding-window rate limiter (clock/kv capabilities, let mut)
│   └── kv_store.vt                   # WAL-backed KV state machine (exhaustive enum match)
└── crates/
    ├── vitro-syntax/                 # Lexer, span/line index, AST, and recursive-descent parser
    ├── vitro-check/                  # Type, effect, exhaustiveness checker, JSON report, and query
    └── vitro-cli/                    # `vitro` CLI binary (`check`, `query`)
```

See [docs/spec-v0.md](./docs/spec-v0.md), [Cargo.toml](./Cargo.toml), [examples/ledger.vt](./examples/ledger.vt), [examples/rate_limit.vt](./examples/rate_limit.vt), [examples/kv_store.vt](./examples/kv_store.vt), and [README.zh-CN.md](./README.zh-CN.md).
