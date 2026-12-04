---
name: vitro
description: >-
  Write, check, semantically edit, test, replay, and build Vitro (.vt) backend
  and systems programs using the `vitro` CLI (`vitro 0.0.1`). Use whenever
  working on `.vt` files or `vitro.toml` projects.
---

# Vitro Coding Agent Skill (`vitro 0.0.1`)

Statically typed, value-semantics backend language with explicit `effects [...]`, ADTs, exhaustive `match`, `requires`/`ensures` contracts, sandbox `mock`/`replay`, and AST edits.

## 1. Agent-First Workflow (Minimize Turns & Tokens)

1. **Batch AST edits in 1 call** instead of sequential edits (`add-variant`, `add-effect`, `replace-fn`):
   `vitro edit --json batch <file.vt> --ops '[{"op":"add-variant","target":"OrderState","value":"Refunded"},{"op":"replace-fn","target":"can_refund","value":"{ ... }"}]'`
   (`--ops-file <path|->` also accepted).
2. **Compact JSON & safe `&&` chaining**: `vitro edit --json` omits `formatted_source` by default (add `--include-source` only if needed) and exits `0` whenever edits apply cleanly—even if follow-up `E2002`/`E2001` diagnostics remain (check `"ok"`/`"diagnostics"`; pass `--strict-exit` for CI).
3. **Combine verification in 1 shell call**:
   ```bash
   vitro check --json --cache <path> && vitro audit --json <path> && vitro test --json --trace-dir traces <path>
   vitro replay --json --source <file.vt> traces/<trace>.json
   ```
4. **Other essentials**: `vitro query --json [--impact] <path> [sym]`, `vitro run [--json] <path>`, `vitro profile [--json | --flamegraph] <path>`, `vitro build [--release] [--backend bundle|native] <path>`, `vitro add <name> (--path|--url|--registry [--version]) [--sha256]`, `vitro fmt <path>`, `vitro lsp [--stdio]`, `vitro debug --dap [path]`.

## 2. Exact `.vt` Syntax & Semantics

Every `.vt` file **must** begin with `module <name>` (e.g., `module app::service`). Semicolons optional.
Function header clause order is strictly:
`[pub] [async] fn name<T: Bound>(params) -> Ret effects [...] requires <cond> ensures |r| <cond> { body }`

```text
module app::models
import store::{save_order, OrderRecord}

pub type OrderId = Int(1..)
pub type Tag = String(len >= 1)
pub struct Order { id: OrderId, amount: Int }
pub enum OrderState { Pending, Paid, Cancelled, Refunded }

capability audit_db { fn record(id: Int, net: Int) -> Unit effects [db.write] }

fn calc_net(amount: Int) -> Int requires amount > 0 ensures |net| net > 0 {
  amount - amount / 20
}
```

- **No `null`**: `Option<T>` (`Some(v)`, `None`) and `Result<T, E>` (`Ok(v)`, `Err(e)`) with `?` propagation and exhaustive `match`; always qualify enum variants (`OrderState::Paid`, never bare `Paid`).
- **Immutability & CoW**: `let` is immutable (`E2004` on reassign; use `let mut`). `List<T>` (`xs = xs.push(v)`) and `Map<K, V>` (`m = m.set(k, v)`) use `Arc::make_mut` CoW value semantics.
- **Control flow & closures**: `while cond { ... }`, `for x in xs { ... }`, `for i in 0..n { ... }`, `break`/`continue`; closures `|x| x * 2`, `|x: Int| x + 1`, `|| run()`.
- **Traits & `dyn Trait`**: `trait Show { type Out; fn fmt(self) -> Self::Out; fn tag(self) -> String { "x" } }`, `impl Show for T { type Out = String; ... }`, `<T: A + B>`, `List<dyn Drawable>` (object-safe `dyn Trait` forbids assoc types and `Self` in signatures: `E2003`).
- **Concurrency & sync primitives**: `task.spawn(|| ...)->Task<T>`, `.join()->Result<T,String>`, `task.parallel_map(xs, f)`, `Channel::new()` (`.send`/`.recv`/`.recv_timeout(ms)`/`.try_recv`/`.close`), `CancelToken::new()` (`.cancel`/`.is_cancelled`/`.child`), `AtomicInt::new(v)` (`.load`/`.store`/`.fetch_add`/`.compare_exchange`), `RwCell::new(v)` (`.read`/`.write`/`.update(f)`). `async fn` returns `Future<T>`; unwrap with `fut.await` (or `await fut`), poll `fut.is_ready()`, or run via `async_io.block_on(fut)`. In `mock async_io` or `mock tcp` (`accept_async`/`read_async`/`write_async`), `async fn` already wraps its return type in `Future<...>`.

### Inline `mock` & `test`

```text
test "refund paid order" {
  mock audit_db {
    fn record(id: Int, net: Int) -> Unit effects [db.write] {
      assert(id > 0 && net > 0, "valid args")
    }
  }
  match process_refund(101, 2000, OrderState::Paid) {
    Ok(net) => assert(net == 1900, "5% fee"),
    Err(_) => assert(false, "expected Ok"),
  }
}
```

## 3. Built-ins & Standard Capabilities

- **Pure**: `assert(cond, msg)`, `to_string(x)`, `min(a,b)`, `max(a,b)`, `parse_int(s)->Result<Int,String>`, `hash.sha256(s)`, `bits.{and, or, xor, not, shl, shr, u32_be, put_u32_be}`, `compress.{lz4_compress, lz4_decompress, crc32}`, `regex.{is_match, find, find_all, replace_all}`, `time.{format_rfc3339, parse_rfc3339, add_ms, diff_ms}`, `proto.{encode_varint, decode_varint, encode_field_varint, encode_field_bytes, encode_field_string, decode_fields, grpc_frame, grpc_unframe, ws_encode_frame, ws_decode_frame}`, `crypto.{hmac_sha256, hmac_sha256_hex, constant_time_eq, base64_encode, base64_decode, base64url_encode, base64url_decode, jwt_sign_hs256, jwt_verify_hs256, aead_encrypt, aead_decrypt}` (`mock`-able)
- **`String`**: `+`, `.len()`, `.contains(s)`, `.starts_with(s)`, `.trim()`, `.to_upper()`, `.to_lower()`, `.split(sep)`, `.replace(from, to)`
- **`Bytes` (pure CoW) & `ByteBuf` (mutable builder)**: `Bytes::{new, from_string, from_list, from_hex}`, `.len()`, `.is_empty()`, `.get(i)`, `.slice(s, e)`, `.concat(b)`, `.push(byte)`, `.to_string()`, `.to_hex()`, `.to_list()`, `.starts_with(p)`, `.find(n)`; `ByteBuf::{new, with_capacity}`, `.write_bytes(b)`, `.write_string(s)`, `.write_u8(v)`, `.write_u32_be(v)`, `.len()`, `.clear()`, `.freeze()`
- **`List<T>`**: `xs[i]`, `.len()`, `.is_empty()`, `.get(i)`, `.push(v)`, `.map(f)`, `.filter(f)`, `.fold(init, f)`, `.join(sep)`
- **`Map<K, V>`**: `Map::new()`, `m[k]`, `.get(k)`, `.set(k, v)`, `.remove(k)`, `.contains_key(k)`, `.len()`
- **`json` (pure)**: `encode(v)`, `encode_pretty(v)`, `decode::<T>(s)`, `parse_object(s)`, `parse_list(s)`, `get_str`/`get_int`/`get_bool`/`get_float`/`get_path`
- **Effects**: `io.println` (`io.write`), `sys_clock.now_ms` (`clock.now`), `fs.{read_text, exists, read_bytes, read_range}` (`fs.read`), `fs.{write_text, write_bytes, append_bytes, sync}` (`fs.write`), `log.info`/`warn` (`log.write`), `env.args`/`get` (`env.read`), `crypto.random_bytes` (`sys.random`), `otel.{span_start, span_end, metric_inc, metric_gauge, export_json}` (`obs.trace`), `sys.pid` (`sys.info`), `sys.{install_signal_trap, signal_triggered}` (`sys.signal`), `task.sleep_ms` (`clock.sleep`), `task.spawn`/`parallel_map` (`task.spawn`), `tcp.{listen, local_addr, accept, connect, read, write, close, listen_unix, connect_unix}` & `tls.{connect, connect_mtls, read, write, close}` (`net.tcp`), `tcp.{accept_async, read_async, write_async}` (`net.tcp, async.io`), `http.{get, post, request, respond_once, serve}` (`net.connect`/`net.bind`/`net.http`, HTTPS), `sqlite.*` & `pg.*` (`db.read`/`db.write`), `async_io.{sleep_ms, yield_now, read_text, write_text, http_get, http_post, http_request, http_serve, join_all, race, with_timeout, select_index, block_on}` (`async.io`), `ffi.{call_c, call_c_bytes, exec_plugin}` (`ffi.unsafe`)

## 4. Diagnostic Codes

- `E0001`: Syntax/module header missing or wrong header clause order (`requires`/`ensures` before `effects`).
- `E1001`: Unqualified enum variant (`Pending` vs `OrderState::Pending`) or missing symbol/module.
- `E2001`: Undeclared effect -> fix via `add-effect` (in `batch` or single `edit`).
- `E2002`: Non-exhaustive `match` -> cover every variant or add `_ => ...`.
- `E2004`: Reassignment to non-`mut` `let`.
- `W3001` / `W3002`: Unused declared effect / unreachable code after `return`/`break`/`continue`.
