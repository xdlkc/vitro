# Vitro

English | [简体中文](./README.zh-CN.md)

> **Status: Pre-implementation / Design Phase** — Vitro is currently in architecture and language specification design. The syntax, CLI commands, and toolchain interfaces shown below are **Design Previews (Planned)** and are not yet implemented.

**Vitro** is a backend and systems programming language designed specifically for AI coding agents — prioritizing transparent local reasoning, explicit side effects, first-class contracts, millisecond incremental verification, and deterministic sandbox replay.

The name comes from Latin *vitrum* (glass) and *in vitro* (controlled, observable execution inside glass): every effect is visible at the boundary, and every failure can be reproduced deterministically.

> **Scope & Non-Goals**:
> - Vitro targets reliable backend services, storage/network infrastructure, CLI tools, parsers, and system components.
> - Vitro is **not** a dynamic glue/scripting language, **not** an LLM orchestration framework, and does **not** optimize for implicit syntactic sugar or metaprogramming magic at the expense of local reasoning.

---

## Core Design Principles

1. **Transparent Local Reasoning (Zero Magic)**
   No implicit type coercions, no hidden global mutable state, no convention-based auto-wiring, and no opaque macro expansion. Functions explicitly declare required capabilities and side effects in their signatures (`effects [...]`), allowing an agent to understand I/O, network, or state boundaries without chasing deep call chains.

2. **First-Class Contracts & Algebraic Types**
   Algebraic data types (`enum` / `struct`), exhaustive `match`, and explicit `Option<T>` / `Result<T, E>` (no `null`) eliminate entire classes of boundary bugs. Refinement types and `requires` / `ensures` contracts make business invariants part of the function interface, checked statically where decidable and compiled into property tests or runtime assertions otherwise.

3. **Millisecond Agent Verification Loop**
   Agents iterate through tight generate-check-repair cycles where slow full-project rebuilds destroy velocity. Vitro prioritizes function-level and module-level incremental verification, defaulting to predictable value semantics with localized mutability while reserving explicit low-level control for performance-critical paths.

4. **Canonical Syntax & Machine-Native Diagnostics**
   One canonical form per construct minimizes generation ambiguity and diff noise. Instead of human-formatted terminal logs or verbose trait-bound stack traces, the compiler exposes structured JSON diagnostics (error codes, exact AST spans, minimal counterexamples, and candidate fixes) plus compiler-backed symbol and impact queries to prevent API hallucinations.

5. **Deterministic *In Vitro* Execution**
   All external interactions — filesystem, network, clock, and randomness — flow through injected capability handles. Any failing test or production trace can be captured and replayed deterministically inside an isolated sandbox with structured state snapshots.

---

## Language Design Preview (`.vt`, Conceptual)

> **Design Preview (Planned)**: The snippet below illustrates the intended direction of Vitro syntax and semantics; details are subject to change before Phase 1.

```text
module ledger::transfer

type AccountId = String(len == 16)
type Money = Int(1..=1_000_000_00)

enum TransferErr {
  InsufficientFunds { available: Int, requested: Int },
  AccountFrozen(AccountId),
  StorageError(String),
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

## Planned Verification Loop & Toolchain

Vitro treats the compiler and sandbox runtime as a structured feedback engine for coding agents:

```mermaid
flowchart LR
  Agent["Agent Edit (AST or Source)"] --> Check["Incremental Type & Effect Check"]
  Check --> Contracts["Contract & Property Verification"]
  Contracts --> Sandbox["Deterministic Sandbox Replay"]
  Sandbox -->|"Structured JSON Diagnostics & Counterexample"| Agent
```

### Planned CLI Subcommands (Not Yet Implemented)

| Command | Planned Purpose |
| --- | --- |
| `vitro check [target]` | Run millisecond incremental type, effect, and contract checks (with `--json` diagnostics) |
| `vitro test [target]` | Execute unit tests and auto-derived property tests from `requires` / `ensures` contracts |
| `vitro query <symbol>` | Query exact signatures, effect sets, and downstream call-site impact from the compiler index |
| `vitro replay <trace>` | Deterministically replay a recorded failure trace inside the *in vitro* capability sandbox |

---

## Roadmap

- **Phase 0 — Language Specification & Core IR**: Formalize syntax, effect/capability system, value-semantics memory model, and contract representation.
- **Phase 1 — Incremental Frontend & Machine Diagnostics**: Implement lexer, parser, canonical formatter, incremental type/effect checker, and JSON diagnostic protocol.
- **Phase 2 — Deterministic Sandbox & Contract Engine**: Build capability-injected test runner, property-based contract verifier, and deterministic trace replay.
- **Phase 3 — Native Codegen & Core Backend Stdlib**: Add native backend compilation along with a stable, batteries-included standard library (HTTP, JSON, SQL, structured logging, concurrency).
- **Phase 4 — Semantic / AST Agent Editing Protocol**: Expose symbol-level and AST-node-level edit/refactor primitives so agents can modify code without fragile line-based diffs.

---

## Repository Layout

```text
vitro/
├── .gitignore                        # Git ignore rules
├── README.md                         # English project overview (this file)
└── README.zh-CN.md                   # Simplified Chinese project overview
```

See [README.zh-CN.md](./README.zh-CN.md) and [.gitignore](./.gitignore) for the current files in this repository.
