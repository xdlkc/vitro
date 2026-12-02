---
name: vitro
description: >-
  Write, check, semantically edit, test, replay, and build Vitro (.vt) backend
  and systems programs using the `vitro` CLI (`vitro 0.0.1`). Use whenever
  working on `.vt` files or `vitro.toml` projects.
---

# Vitro Coding Agent Skill (`vitro 0.0.1`)

Vitro is a statically typed, value-semantics backend language with explicit side effects (`effects [...]`), algebraic data types, exhaustive `match`, first-class `requires`/`ensures` contracts, deterministic sandbox replay, and AST-level semantic editing.

## 1. Agent-First CLI Workflow

Prefer machine-readable `--json` diagnostics and AST-level `vitro edit` over blind text guessing:

```bash
# 1. Static check (types, exhaustive match E2002, missing effects E2001, mutability E2004)
vitro check --json <path>

# 2. Inspect module symbols, signatures, effects, and downstream impact
vitro query --json <path> [symbol]
vitro query --json --impact <path> <symbol>

# 3. Apply AST-safe semantic edits (auto-formats & re-checks!)
vitro edit --json add-effect <file.vt> <fn_name> <effect>
vitro edit --json add-variant <file.vt> <enum_name> <variant_decl>
vitro edit --json replace-fn <file.vt> <fn_name> '<new_body>'

# 4. Run unit + 24-iteration SplitMix64 property contract tests & record traces
vitro test --json --trace-dir traces <path>

# 5. Deterministically replay a recorded trace offline (zero real I/O)
vitro replay --json --source <file.vt> <traces/trace_....json>

# 6. Format canonically (preserves `//` comments), run, build, or start LSP
vitro fmt <path>
vitro run [--json] <path>
vitro build [--release] [--backend bundle|native] <path>
vitro lsp [--stdio]
```

## 2. Exact `.vt` Syntax Quick Reference

Every `.vt` file **must** begin with `module <name>` (e.g., `module order::service`). Semicolons are optional.

### Visibility, Imports, Types, Structs, Enums

```text
module app::models

import store::{save_order, OrderRecord}

pub type OrderId = Int(1..)
pub type Tag = String(len >= 1)

pub struct Order {
  id: OrderId,
  amount: Int,
}

pub enum OrderState {
  Pending,
  Paid,
  Cancelled,
  Refunded,
}

pub struct Page<T> {
  items: List<T>,
  total: Int,
}
```

### Capabilities, Functions, Effects & Contracts

Clause order in function headers is strictly:
`fn name(params) -> ReturnType effects [...] requires <cond> ensures |res| <cond> { body }`

```text
capability audit_db {
  fn record(order_id: Int, net: Int) -> Unit effects [db.write]
}

fn calc_net(amount: Int) -> Int
  requires amount > 0
  ensures |net| net > 0
{
  amount - amount / 20
}
```

### Control Flow, Error Handling, Traits & Concurrency

- **No `null`**: use `Option<T>` (`Some(v)`, `None`) and `Result<T, E>` (`Ok(v)`, `Err(e)`) with `?` propagation and exhaustive `match` (`Enum::Variant` required in both expressions and `match` patterns).
- **Mutability**: `let` bindings are immutable (`E2004` on reassign); use `let mut x = 0` for local mutable variables.
- **Value-semantics collections**: `List.push` returns a new list, so write `xs = xs.push(v)`.
- **Loops**: `while cond { ... }`, `for x in xs { ... }`, `for i in 0..n { ... }`, `break`, `continue`.
- **Closures**: `|x| x * 2`, `|x: Int| x + 1`, `|| compute()`.
- **Traits, Assoc Types & `dyn Trait`**: declare `[pub] trait Name { type Item; fn method(self) -> Self::Item; fn describe(self) -> String { ... } }` (`Self` is the implementing type; default methods are inherited if omitted), implement via `impl Name for Type { type Item = Concrete; ... }`, constrain generics with `<T: TraitA + TraitB>` (returning/accepting `T::Assoc`), or use object-safe `dyn Trait` (`List<dyn Drawable>`) for dynamic dispatch. Note that object-safe `dyn Trait` forbids associated types and `Self` in method params/return types (`E2003`).
- **CoW Value Semantics**: `List<T>` (`xs = xs.push(v)`) and `Map<K, V>` (`m = m.set(k, v)`) preserve value semantics with `Arc::make_mut` Copy-on-Write in both the bytecode VM and native Rust codegen.
- **Concurrency (`effects [task.spawn]`)**: `task.spawn(|| ...) -> Task<T>`, `t.join() -> Result<T, String>`, `task.parallel_map(xs, |x| ...) -> List<R>`, `Channel::new()`, `.send(v)`, `.recv()`, `.try_recv()`, `.close()`.
- **Async I/O (`effects [async.io]`)**: `async fn name(...) -> T` returns `Future<T>`; unwrap futures via postfix `fut.await` (canonical) or prefix `await fut` inside `async fn` / `test`, check completion with `fut.is_ready()`, or block synchronously with `async_io.block_on(fut)`. Standard async capabilities: `async_io.sleep_ms`, `yield_now`, `read_text`, `write_text`, `http_get`, `http_serve`, `join_all`, `race`. In `mock async_io`, remember `async fn` already wraps its return type in `Future<...>`.

### Mocks & Tests

`mock <cap> { ... }` can appear at top level or inline inside `test "name" { ... }`:

```text
test "process refund succeeds for paid order" {
  mock audit_db {
    fn record(order_id: Int, net: Int) -> Unit effects [db.write] {
      assert(order_id > 0 && net > 0, "valid audit args")
    }
  }
  let res = process_refund(101, 2000, OrderState::Paid)
  match res {
    Ok(net) => assert(net == 1900, "5% fee deducted"),
    Err(_) => assert(false, "expected Ok"),
  }
}
```

## 3. Built-In Functions, Methods & Standard Capabilities

| Category | API & Signature / Effect |
| --- | --- |
| **Pure Built-ins** | `assert(cond: Bool, msg: String)`, `to_string(x)`, `min(a, b)`, `max(a, b)`, `parse_int(s) -> Result<Int, String>` |
| **`String`** | `+`, `.len()`, `.contains(s)`, `.starts_with(s)`, `.trim()`, `.to_upper()`, `.to_lower()`, `.split(sep)`, `.replace(from, to)` |
| **`List<T>`** | `xs[i]`, `.len()`, `.is_empty()`, `.get(i)`, `.push(v)`, `.map(f)`, `.filter(f)`, `.fold(init, f)`, `.join(sep)` |
| **`Map<K, V>`** | `Map::new()`, `m[k]`, `.get(k)`, `.set(k, v)`, `.remove(k)`, `.contains_key(k)`, `.len()` |
| **Standard Capabilities** | `io.println` (`io.write`), `sys_clock.now_ms` (`clock.now`), `fs.read_text`/`exists` (`fs.read`), `fs.write_text` (`fs.write`), `log.info`/`warn` (`log.write`), `env.args`/`get` (`env.read`), `task.sleep_ms` (`clock.sleep`), `task.spawn`/`parallel_map` (`task.spawn`), `http.get`/`post`/`request`/`respond_once`/`serve` (`net.connect`/`net.bind`/`net.http`, supports HTTPS), `sqlite.query`/`query_params` (`db.read`) & `exec`/`exec_params` (`db.write`), `pg.query`/`query_params` (`db.read`) & `exec`/`exec_params` (`db.write`), `async_io.sleep_ms`/`yield_now`/`read_text`/`write_text`/`http_get`/`http_post`/`http_request`/`http_serve`/`join_all`/`race`/`block_on` (`async.io`), pure `json.{encode, encode_pretty, decode::<T>, parse_object, parse_list, get_str, get_int, get_bool, get_float, get_path}`, pure `hash.sha256` |

## 4. Common Pitfalls & Diagnostic Codes

- `E0001`: Missing `module <name>` at top of file, or placing `requires`/`ensures` before `effects [...]`.
- `E1001`: Using bare `Pending` instead of `OrderState::Pending` in expressions or `match` arms.
- `E2001`: Calling a capability or effectful function without declaring its effect in `effects [...]`. Fix immediately with `vitro edit --json add-effect <file.vt> <fn_name> <effect>`.
- `E2002`: Non-exhaustive `match` (for example after adding a new enum variant via `vitro edit add-variant`). Cover every variant explicitly or add `_ => ...`.
- `E2004`: Assigning to a `let` variable without `mut`.
- `W3001` / `W3002`: Unused declared effect / unreachable statement after `return`/`break`/`continue`.
