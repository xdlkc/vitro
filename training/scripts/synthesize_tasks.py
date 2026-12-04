#!/usr/bin/env python3
"""Synthesize and compiler-verify a diverse Vitro 0.0.1 corpus via Loom Hub."""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
import re
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

SKILL_PATH = Path("/Users/lkc/Code/vitro/skills/vitro/SKILL.md")
SPECS_PATH = Path("/Users/lkc/Code/vitro/training/scripts/task_specs.json")
OUTPUT_PATH = Path("/Users/lkc/Code/vitro/training/data/synthesized_verified.jsonl")
MODELS_JSON_PATH = Path.home() / ".pi/agent/models.json"
DEFAULT_HUB_KEY_PATH = Path("/Users/lkc/Library/Application Support/ModelHub/.local/hub.key")
VITRO_BIN = "/Users/lkc/.vitro/bin/vitro"
HUB_URL = "http://127.0.0.1:4319/v1/chat/completions"

DEFAULT_MODEL_CHAIN = [
    "glm/glm-5.3-flash",
    "deepseek/deepseek-flash",
    "glm/glm-5-turbo",
    "kimi/kimi-for-coding-highspeed",
    "deepseek/deepseek-v4-pro",
    "openai/gpt-5.4-mini",
]

V2_HOLDOUT_MODULES = (
    "codec::wal_frame",
    "auth::vault_envelope",
    "rpc::frame_router",
    "ingest::log_sanitizer",
    "worker::pool_state",
    "edge::plugin_tracer",
)

CAPABILITY_REMINDERS = """
## Crucial Vitro 0.0.1 Compiler Rules & Reminders

Follow these exact rules to pass `vitro check --json` (0 errors, 0 warnings) and `vitro test --json` (all unit + contract_fuzz tests passing):

1. **Module Header & Self-Containment**:
   - The file MUST start with `module <ns>::<name>` on line 1.
   - Do NOT `import` external project modules; everything must be self-contained in one `.vt` file.
2. **Function Header Clause Order**:
   - Strictly: `[pub] [async] fn name<T: Bound>(params) -> Ret effects [...] requires <cond> ensures |r| <cond> { body }`
   - `effects [...]` MUST appear BEFORE `requires` and `ensures`.
   - Omit `effects [...]` for pure functions! Never declare an unused effect (`W3001` warning fails verification).
   - Never write dead statements after `return`, `break`, or `continue` (`W3002`). Prefer implicit final expression return without `return`.
3. **Types, Mutability, CoW, and Enum Qualification**:
   - No `null`, no `&self` / `&mut self` / `mut self` (always `self` by value).
   - Always qualify user enum variants: `Status::Active`, `Decision::Allow { ... }` (never bare `Active`). Built-ins `Some`, `None`, `Ok`, `Err` are unqualified.
   - `let` is immutable (`let mut` for reassignment).
   - Copy-on-Write collections MUST be reassigned: `xs = xs.push(v)`, `m = m.set(k, v)`, `m = m.remove(k)`.
   - Empty collections require explicit type annotations: `let mut xs: List<Int> = []`, `let mut m: Map<String, Int> = Map::new()`.
4. **Exact Built-in Methods (DO NOT invent Rust/JS/Python methods)**:
   - Global pure: `assert(cond, msg)`, `to_string(x)`, `min(a, b)`, `max(a, b)`, `parse_int(s) -> Result<Int, String>`.
   - `String`: `+`, `.len()`, `.contains(s)`, `.starts_with(s)`, `.trim()`, `.to_upper()`, `.to_lower()`, `.split(sep)`, `.replace(from, to)`. (NO `.chars()`, `.substring()`, `.ends_with()`, or `s[i]`).
   - `List<T>`: `xs[i]`, `.len()`, `.is_empty()`, `.get(i) -> Option<T>`, `.push(v)`, `.map(f)`, `.filter(f)`, `.fold(init, f)`, `.join(sep)` (only on `List<String>`). (NO `.pop()`, `.sort()`, `.contains()`, `.iter()`, `.collect()`).
   - `Map<K, V>`: `Map::new()`, `m[k] -> Option<V>`, `.get(k) -> Option<V>`, `.set(k, v)`, `.remove(k)`, `.contains_key(k)`, `.len()`. (NO `.keys()`, `.values()`, or `for (k, v) in m` — maintain a `List<K>` alongside if you need to iterate keys).
5. **Standard Capabilities & Exact Effects**:
   - `json` (`encode`, `encode_pretty`, `decode::<T>`, `parse_object`, `parse_list`, `get_str`, `get_int`, `get_bool`, `get_float`, `get_path`) and `hash.sha256(s)` are PURE (NO `effects [...]`).
   - `Bytes` (pure CoW, reassign on concat/push): `Bytes::new()`, `Bytes::from_string(s)`, `Bytes::from_list([1, 2])`, `Bytes::from_hex(hex) -> Result<Bytes, String>`, `.len()`, `.is_empty()`, `.get(i) -> Option<Int>`, `.slice(start, end)`, `.concat(other)`, `.push(byte)`, `.to_string() -> Result<String, String>`, `.to_hex()`, `.to_list() -> List<Int>`, `.starts_with(prefix)`, `.find(needle) -> Option<Int>`.
    - `ByteBuf` (mutable builder): `ByteBuf::new()`, `ByteBuf::with_capacity(n)`, `.write_bytes(b)`, `.write_string(s)`, `.write_u8(v)`, `.write_u32_be(v)`, `.len()`, `.clear()`, `.freeze() -> Bytes`.
    - `bits` (PURE, no effects): `bits.and(a, b)`, `bits.or(a, b)`, `bits.xor(a, b)`, `bits.not(a)`, `bits.shl(a, n)`, `bits.shr(a, n)`, `bits.u32_be(bytes, offset) -> Result<Int, String>`, `bits.put_u32_be(val) -> Bytes`.
    - `compress` (PURE, no effects): `compress.lz4_compress(b) -> Bytes`, `compress.lz4_decompress(b, max_size) -> Result<Bytes, String>`, `compress.crc32(b) -> Int`.
    - `regex` (PURE, no effects, returns `Result`): `regex.is_match(pat, text) -> Result<Bool, String>`, `regex.find(pat, text) -> Result<Option<String>, String>`, `regex.find_all(pat, text) -> Result<List<String>, String>`, `regex.replace_all(pat, text, repl) -> Result<String, String>`.
    - `time` (PURE, no effects): `time.format_rfc3339(ms) -> String`, `time.parse_rfc3339(s) -> Result<Int, String>`, `time.add_ms(ms, delta) -> Int`, `time.diff_ms(a_ms, b_ms) -> Int`.
    - `proto` (PURE, no effects): `proto.encode_varint(n) -> Bytes`, `proto.decode_varint(b, offset) -> Result<List<Int>, String>` (returns `[val, next_offset]`), `proto.encode_field_varint(num, val) -> Bytes`, `proto.encode_field_bytes(num, b) -> Bytes`, `proto.encode_field_string(num, s) -> Bytes`, `proto.decode_fields(b) -> Result<Map<String, List<Bytes>>, String>`, `proto.grpc_frame(b) -> Bytes`, `proto.grpc_unframe(b) -> Result<Bytes, String>`, `proto.ws_encode_frame(opcode, payload, mask) -> Bytes`, `proto.ws_decode_frame(b) -> Result<Map<String, String>, String>` (keys: `"fin"`, `"opcode"`, `"payload_text"`, `"payload_hex"`, `"consumed"`).
    - `crypto` (PURE except `random_bytes`; mockable): `crypto.hmac_sha256(key: Bytes, msg: Bytes) -> Bytes`, `crypto.hmac_sha256_hex(key: Bytes, msg: Bytes) -> String`, `crypto.constant_time_eq(a: Bytes, b: Bytes) -> Bool`, `crypto.base64_encode(b) -> String`, `crypto.base64_decode(s) -> Result<Bytes, String>`, `crypto.base64url_encode(b) -> String`, `crypto.base64url_decode(s) -> Result<Bytes, String>`, `crypto.jwt_sign_hs256(claims_json, secret) -> Result<String, String>`, `crypto.jwt_verify_hs256(token, secret) -> Result<String, String>`, `crypto.aead_encrypt(key32: Bytes, nonce12: Bytes, aad: Bytes, pt: Bytes) -> Result<Bytes, String>`, `crypto.aead_decrypt(key32: Bytes, nonce12: Bytes, aad: Bytes, ct_tag: Bytes) -> Result<Bytes, String>`. `crypto.random_bytes(n) -> Result<Bytes, String>` requires `effects [sys.random]`.
    - `otel` (`effects [obs.trace]`, mockable): `otel.span_start(name: String, attrs: Map<String, String>) -> Int`, `otel.span_end(span_id: Int, status: String) -> Unit`, `otel.metric_inc(name: String, delta: Int, labels: Map<String, String>) -> Unit`, `otel.metric_gauge(name: String, value: Float, labels: Map<String, String>) -> Unit`, `otel.export_json() -> String`.
    - `sqlite`: `query(db, sql)`, `query_params(db, sql, params)` -> `effects [db.read]`; `exec(db, sql)`, `exec_params(db, sql, params)` -> `effects [db.write]`.
    - `fs`: `read_text(p)`, `exists(p)`, `read_bytes(p) -> Result<Bytes, String>`, `read_range(p, offset, len) -> Result<Bytes, String>` -> `effects [fs.read]`; `write_text(p, s)`, `write_bytes(p, b) -> Result<Unit, String>`, `append_bytes(p, b) -> Result<Unit, String>`, `sync(p) -> Result<Unit, String>` -> `effects [fs.write]`.
    - `sys`: `sys.pid() -> Int` (`effects [sys.info]`); `sys.install_signal_trap(sig) -> Result<Unit, String>`, `sys.signal_triggered(sig) -> Bool` (`effects [sys.signal]`).
    - `http`: `get(url)`, `post(url, body, content_type)`, `request(method, url, headers, body)` -> `effects [net.http]`.
    - `tcp` & `tls` (`effects [net.tcp]`; always use `mock tcp` / `mock tls` in tests): `tcp.{listen(addr), local_addr(lid), accept(lid, ms), connect(addr, ms), read(cid, max), write(cid, bytes), close(id), listen_unix(path), connect_unix(path, ms)}`, `tls.{connect(host, port, ca_pem), connect_mtls(host, port, ca_pem, cert_pem, key_pem), read(cid, max), write(cid, bytes), close(cid)}`. Async TCP `tcp.{accept_async(lid), read_async(cid, max), write_async(cid, bytes)}` requires `effects [net.tcp, async.io]`.
    - `ffi` (`effects [ffi.unsafe]`; always use `mock ffi` in tests): `ffi.call_c(lib, sym, args: List<Int>) -> Result<Int, String>`, `ffi.call_c_bytes(lib, sym, inp: Bytes, out_cap: Int) -> Result<Bytes, String>`, `ffi.exec_plugin(bin, stdin_bytes: Bytes, timeout_ms: Int) -> Result<Bytes, String>`.
    - `sys_clock.now_ms()` -> `effects [clock.now]`. `io.println(msg)` -> `effects [io.write]`.
    - Sync & Concurrency: `task.spawn(|| ...) -> Task<T>` (`effects [task.spawn]`), `.join() -> Result<T, String>`, `task.parallel_map(xs, f)`. `Channel::new()` has `.send(v)`, `.recv()`, `.recv_timeout(ms) -> Option<T>`, `.try_recv() -> Option<T>`, `.close()`. `CancelToken::new()` (`.cancel()`, `.is_cancelled()`, `.child()`), `AtomicInt::new(v)` (`.load()`, `.store(v)`, `.fetch_add(d)`, `.compare_exchange(exp, new)`), `RwCell::new(v)` (`.read()`, `.write(v)`, `.update(f)`).
    - `async_io`: `sleep_ms(ms)`, `yield_now()`, `read_text(path)`, `write_text(path, content)`, `http_get(url)`, `http_post(url, body, content_type)`, `http_request(method, url, headers, body)`, `join_all(futs)`, `race(futs)`, `with_timeout(fut, timeout_ms) -> Future<Result<T, String>>`, `select_index(futs) -> Future<Int>`, `block_on(fut)` -> `effects [async.io]`.
6. **Mock Blocks**:
    - `mock sqlite { fn query(db: String, sql: String) -> Result<List<Map<String, String>>, String> effects [db.read] { ... } }`
    - `mock http { fn request(method: String, url: String, headers: Map<String, String>, body: String) -> Result<Map<String, String>, String> effects [net.http] { ... } }`
    - `mock crypto { fn random_bytes(len: Int) -> Result<Bytes, String> effects [sys.random] { Ok(Bytes::from_string("0123456789ab")) } }`
    - `mock tcp { fn connect(addr: String, timeout_ms: Int) -> Result<Int, String> effects [net.tcp] { Ok(1) } fn write(cid: Int, data: Bytes) -> Result<Int, String> effects [net.tcp] { Ok(data.len()) } fn read(cid: Int, max_bytes: Int) -> Result<Bytes, String> effects [net.tcp] { Ok(Bytes::from_string("ok")) } fn close(cid: Int) -> Result<Unit, String> effects [net.tcp] { Ok(()) } }`
    - `mock async_io { async fn sleep_ms(_ms: Int) -> Unit { () } async fn http_get(url: String) -> Result<String, String> { Ok("...") } }` (note: inside `mock async_io` or `mock tcp` async methods, `async fn` returns the inner type `T`, NOT `Future<T>`).
    - `mock otel { fn span_start(name: String, attrs: Map<String, String>) -> Int { 1 } fn span_end(sid: Int, status: String) -> Unit { () } fn metric_inc(name: String, delta: Int, labels: Map<String, String>) -> Unit { () } fn metric_gauge(name: String, val: Float, labels: Map<String, String>) -> Unit { () } fn export_json() -> String { "{}" } }`
    - `mock ffi { fn call_c(lib: String, sym: String, args: List<Int>) -> Result<Int, String> { Ok(0) } fn exec_plugin(bin: String, inp: Bytes, ms: Int) -> Result<Bytes, String> { Ok(inp) } }`
    - For custom `capability` blocks used by functions that have `requires`/`ensures` contracts, put `mock <cap> { ... }` at **module top level** (outside `test`) so automatic `contract_fuzz` property tests also use the mock!
    - Note on `contract_fuzz`: `requires` on functions taking `Bytes` or complex structs must NOT require exact magic lengths like `requires nonce.len() == 12` unless validated at runtime inside `fn` (use runtime `if nonce.len() != 12 { return Err(...) }` instead of `requires nonce.len() == 12`, because fuzzer generates random short `Bytes`).
7. **Contracts & Property Fuzzing**:
   - `vitro test` runs automatic `contract_fuzz::<fn>` property tests on every function with `requires`/`ensures`. Keep `requires` satisfiable by fuzzed inputs (e.g., `requires amount > 0`, `requires denom > 0`) and avoid impossible preconditions or division by zero on unconstrained inputs.
8. **Traits & `dyn Trait`**:
   - Object-safe `dyn Trait` forbids `type Item` associated types and `Self` in method parameters or return types (`E2003`).
   - Use `type Item` + `Self::Item` + `<T: MyTrait>` for associated-type generic functions, and separate object-safe traits for `List<dyn MyTrait>`.
9. **Output Format**:
   - First write concise design reasoning inside `<think>...</think>`.
   - Then output ONE ```vitro ... ``` fenced code block containing the complete, self-contained `.vt` file with at least 2 `test "..."` blocks.
""".strip()


def load_hub_api_key() -> str:
    env_key = os.environ.get("LOOM_HUB_API_KEY", "").strip()
    if env_key:
        return env_key
    if MODELS_JSON_PATH.exists():
        try:
            data = json.loads(MODELS_JSON_PATH.read_text(encoding="utf-8"))
            raw_key = data.get("providers", {}).get("hub", {}).get("apiKey", "")
            if raw_key.startswith("!cat "):
                path_str = raw_key[5:].strip().strip("'\"")
                p = Path(path_str)
                if p.exists():
                    return p.read_text(encoding="utf-8").strip()
            elif raw_key:
                return raw_key.strip()
        except Exception:
            pass
    if DEFAULT_HUB_KEY_PATH.exists():
        return DEFAULT_HUB_KEY_PATH.read_text(encoding="utf-8").strip()
    raise RuntimeError("Could not locate Loom Hub API key")


def build_system_prompt() -> str:
    skill_text = SKILL_PATH.read_text(encoding="utf-8")
    # Strip the holdout-adjacent example snippet from SKILL.md so the teacher is never primed on it.
    sanitized_lines: list[str] = []
    skip_block = False
    for line in skill_text.splitlines():
        if "process_refund" in line or "refund paid order" in line or "OrderState::Refunded" in line:
            skip_block = True
        if skip_block:
            if line.strip() == "```" or line.strip().startswith("## "):
                skip_block = False
                if line.strip().startswith("## "):
                    sanitized_lines.append(line)
            continue
        sanitized_lines.append(line)
    clean_skill = "\n".join(sanitized_lines)
    return (
        "You are an expert Vitro 0.0.1 systems and backend engineer.\n"
        "Use the following official Vitro skill reference and compiler reminders to produce clean, idiomatic, "
        "100% compiler-verified Vitro code.\n\n"
        f"{clean_skill}\n\n{CAPABILITY_REMINDERS}"
    )


def call_loom_hub(
    api_key: str,
    model: str,
    messages: list[dict[str, str]],
    temperature: float = 0.4,
    max_tokens: int = 8192,
    timeout: int = 90,
) -> tuple[str, str]:
    payload: dict[str, Any] = {
        "model": model,
        "messages": messages,
        "max_tokens": max_tokens,
    }
    if "kimi" in model:
        # Kimi thinking models reject non-default temperature with HTTP 400.
        payload["temperature"] = 1.0
    elif "glm" in model:
        payload["temperature"] = temperature
        payload["reasoning_effort"] = "low"
    elif "openai/" in model:
        payload["temperature"] = temperature
    else:
        payload["temperature"] = temperature
        payload["reasoning_effort"] = "medium"
    body = json.dumps(payload).encode("utf-8")
    req = urllib.request.Request(
        HUB_URL,
        data=body,
        headers={
            "Authorization": f"Bearer {api_key}",
            "Content-Type": "application/json",
        },
        method="POST",
    )
    with urllib.request.urlopen(req, timeout=timeout) as resp:
        raw = resp.read().decode("utf-8")
    data = json.loads(raw)
    choices = data.get("choices") or []
    if not choices:
        raise RuntimeError(f"No choices in response from {model}: {raw[:300]}")
    msg = choices[0].get("message") or {}
    content = (msg.get("content") or "").strip()
    reasoning_content = (msg.get("reasoning_content") or "").strip()
    if not content:
        raise RuntimeError(f"Empty content from {model} (finish_reason={choices[0].get('finish_reason')})")
    return reasoning_content, content


def call_with_fallback(
    api_key: str,
    model_chain: list[str],
    messages: list[dict[str, str]],
    temperature: float = 0.4,
    max_tokens: int = 8192,
) -> tuple[str, str, str]:
    errors: list[str] = []
    for attempt in range(2):
        for model in model_chain:
            try:
                rc, content = call_loom_hub(
                    api_key=api_key,
                    model=model,
                    messages=messages,
                    temperature=temperature,
                    max_tokens=max_tokens,
                )
                return model, rc, content
            except (
                urllib.error.HTTPError,
                urllib.error.URLError,
                socket.timeout,
                TimeoutError,
                OSError,
                RuntimeError,
                json.JSONDecodeError,
            ) as exc:
                errors.append(f"{model}: {exc}")
                is_429 = isinstance(exc, urllib.error.HTTPError) and exc.code == 429
                time.sleep(2.5 if is_429 else 0.5)
        if attempt == 0:
            time.sleep(4.0)
    raise RuntimeError("All models failed: " + " | ".join(errors))


def extract_reasoning_and_code(reasoning_content: str, content: str) -> tuple[str, str]:
    think_matches = re.findall(r"<think>(.*?)</think>", content, flags=re.DOTALL)
    think_text = "\n".join(m.strip() for m in think_matches if m.strip()).strip()
    cleaned_content = re.sub(r"<think>.*?</think>", "", content, flags=re.DOTALL).strip()

    reasoning = think_text if think_text else reasoning_content.strip()
    if not reasoning:
        reasoning = "Designed module types, explicit effect signatures, contracts, mocks, and unit tests for Vitro 0.0.1."

    # Prefer fenced code block containing `module `
    fenced_blocks = re.findall(r"```(?:vitro|vt|rust)?\s*\n(.*?)```", cleaned_content, flags=re.DOTALL)
    code = ""
    for blk in fenced_blocks:
        if re.search(r"^\s*module\s+", blk, flags=re.MULTILINE):
            code = blk.strip()
            break
    if not code and fenced_blocks:
        code = max(fenced_blocks, key=len).strip()
    if not code:
        m = re.search(r"(^\s*module\s+.*)", cleaned_content, flags=re.DOTALL | re.MULTILINE)
        code = m.group(1).strip() if m else cleaned_content.strip()

    return reasoning, code


def violates_holdout_firewall(code: str) -> bool:
    low = code.lower()
    if "process_refund" in low or "order::refund" in low:
        return True
    if "OrderState" in code and "Refunded" in code:
        return True
    return any(mod in low for mod in V2_HOLDOUT_MODULES)


def run_vitro_json(args: list[str], timeout: int = 25) -> tuple[int, dict[str, Any] | None, str]:
    proc = subprocess.run(
        [VITRO_BIN, *args],
        capture_output=True,
        text=True,
        timeout=timeout,
    )
    out = proc.stdout.strip()
    err = proc.stderr.strip()
    parsed: dict[str, Any] | None = None
    if out:
        try:
            parsed = json.loads(out)
        except json.JSONDecodeError:
            parsed = None
    raw_msg = out if out else err
    return proc.returncode, parsed, raw_msg


def verify_code(code: str, tmp_dir: Path) -> tuple[bool, dict[str, Any]]:
    vt_path = tmp_dir / "candidate.vt"
    vt_path.write_text(code + "\n", encoding="utf-8")

    try:
        chk_rc, chk_json, chk_raw = run_vitro_json(["check", "--json", str(vt_path)], timeout=20)
    except subprocess.TimeoutExpired:
        return False, {"stage": "check", "error": "vitro check timed out"}

    if chk_json is None:
        return False, {"stage": "check", "rc": chk_rc, "raw": chk_raw[:2000]}

    chk_ok = (
        chk_rc == 0
        and chk_json.get("ok") is True
        and chk_json.get("error_count", 1) == 0
        and chk_json.get("warning_count", 1) == 0
    )
    if not chk_ok:
        return False, {"stage": "check", "check_json": chk_json}

    try:
        tst_rc, tst_json, tst_raw = run_vitro_json(["test", "--json", str(vt_path)], timeout=30)
    except subprocess.TimeoutExpired:
        return False, {"stage": "test", "error": "vitro test timed out (possible infinite loop)"}

    if tst_json is None:
        return False, {"stage": "test", "rc": tst_rc, "raw": tst_raw[:2000]}

    passed = int(tst_json.get("passed", 0))
    failed = int(tst_json.get("failed", 1))
    unit_passed = sum(
        1 for r in (tst_json.get("results") or []) if r.get("kind") == "unit" and r.get("passed") is True
    )
    tst_ok = tst_rc == 0 and tst_json.get("ok") is True and passed >= 1 and failed == 0 and unit_passed >= 1
    if not tst_ok:
        return False, {"stage": "test", "test_json": tst_json}

    # Format with `vitro fmt` and re-verify
    fmt_proc = subprocess.run([VITRO_BIN, "fmt", str(vt_path)], capture_output=True, text=True, timeout=15)
    if fmt_proc.returncode != 0:
        return False, {"stage": "fmt", "error": fmt_proc.stderr[:1000]}

    formatted_code = vt_path.read_text(encoding="utf-8").strip()

    chk2_rc, chk2_json, _ = run_vitro_json(["check", "--json", str(vt_path)], timeout=20)
    tst2_rc, tst2_json, _ = run_vitro_json(["test", "--json", str(vt_path)], timeout=30)
    if (
        chk2_rc != 0
        or not chk2_json
        or chk2_json.get("error_count", 1) != 0
        or chk2_json.get("warning_count", 1) != 0
        or tst2_rc != 0
        or not tst2_json
        or tst2_json.get("failed", 1) != 0
        or int(tst2_json.get("passed", 0)) < 1
    ):
        return False, {"stage": "post_fmt_verify", "check": chk2_json, "test": tst2_json}

    return True, {
        "formatted_code": formatted_code,
        "tests_passed": int(tst2_json["passed"]),
    }


def build_repair_prompt(spec: dict[str, str], prev_code: str, failure: dict[str, Any]) -> str:
    diag_str = json.dumps(failure, ensure_ascii=False, indent=2)
    if len(diag_str) > 4500:
        diag_str = diag_str[:4500] + "\n... (truncated)"
    return (
        f"Task ({spec['id']} - {spec['title']}):\n{spec['prompt']}\n\n"
        "Your previous Vitro 0.0.1 code failed compiler verification (`vitro check --json` / `vitro test --json`).\n\n"
        f"Previous code:\n```vitro\n{prev_code}\n```\n\n"
        f"Exact compiler/test failure JSON:\n```json\n{diag_str}\n```\n\n"
        "Fix ALL errors and warnings (0 errors, 0 warnings, all tests passing, >= 2 unit `test \"...\"` blocks).\n"
        "Return `<think>brief diagnosis of the fix</think>` followed by the COMPLETE corrected `.vt` file in one ```vitro ... ``` block."
    )


def synthesize_one(
    spec: dict[str, str],
    system_prompt: str,
    api_key: str,
    model_chain: list[str],
    max_repairs: int,
) -> dict[str, Any]:
    task_id = spec["id"]
    initial_user_prompt = (
        f"Task ({spec['title']}):\n{spec['prompt']}\n\n"
        "Requirements:\n"
        "- Complete, self-contained single-file Vitro 0.0.1 module starting with `module ...`.\n"
        "- Explicit `effects [...]` (omit for pure functions; no unused effects).\n"
        "- `requires`/`ensures` contracts where relevant (keep `requires` satisfiable by property fuzzing).\n"
        "- `mock` blocks for any external or standard I/O capabilities (`sqlite`, `http`, `async_io`, `sys_clock`, or custom `capability`).\n"
        "- At least 2 deterministic `test \"...\"` blocks.\n\n"
        "Output `<think>...</think>` reasoning followed by one ```vitro ... ``` block."
    )

    last_model = model_chain[0]
    last_failure: dict[str, Any] = {}
    code = ""
    reasoning = ""

    with tempfile.TemporaryDirectory(prefix=f"vitro_synth_{task_id}_") as tmp:
        tmp_dir = Path(tmp)
        for round_idx in range(max_repairs + 1):
            if round_idx == 0:
                messages = [
                    {"role": "system", "content": system_prompt},
                    {"role": "user", "content": initial_user_prompt},
                ]
                temp = 0.4
                active_chain = model_chain
            else:
                repair_prompt = build_repair_prompt(spec, code, last_failure)
                messages = [
                    {"role": "system", "content": system_prompt},
                    {"role": "user", "content": repair_prompt},
                ]
                temp = 0.2
                # On final repair round, rotate fallback model forward to diversify repair capability
                if round_idx == max_repairs and len(model_chain) > 1:
                    active_chain = model_chain[1:] + model_chain[:1]
                else:
                    active_chain = model_chain

            last_model, rc_text, content = call_with_fallback(
                api_key=api_key,
                model_chain=active_chain,
                messages=messages,
                temperature=temp,
                max_tokens=8192,
            )
            new_reasoning, code = extract_reasoning_and_code(rc_text, content)
            if round_idx == 0 or not reasoning:
                reasoning = new_reasoning
            else:
                reasoning = f"{reasoning}\n\n[Repair round {round_idx}]: {new_reasoning}".strip()

            if violates_holdout_firewall(code):
                last_failure = {"stage": "firewall", "error": "Disallowed holdout symbol detected"}
                continue

            ok, details = verify_code(code, tmp_dir)
            if ok:
                return {
                    "ok": True,
                    "rounds": round_idx,
                    "model": last_model,
                    "record": {
                        "id": task_id,
                        "category": spec["category"],
                        "prompt": spec["prompt"],
                        "reasoning": reasoning,
                        "code": details["formatted_code"],
                        "tests_passed": details["tests_passed"],
                    },
                }
            last_failure = details

    return {
        "ok": False,
        "id": task_id,
        "category": spec["category"],
        "model": last_model,
        "failure": last_failure,
    }


def load_completed_ids(output_path: Path) -> set[str]:
    done: set[str] = set()
    if not output_path.exists():
        return done
    with output_path.open("r", encoding="utf-8") as f:
        for line in f:
            line = line.strip()
            if not line:
                continue
            try:
                obj = json.loads(line)
                if "id" in obj:
                    done.add(obj["id"])
            except json.JSONDecodeError:
                continue
    return done


def main() -> int:
    parser = argparse.ArgumentParser(description="Synthesize compiler-verified Vitro 0.0.1 corpus.")
    parser.add_argument("--specs", type=Path, default=SPECS_PATH)
    parser.add_argument("--output", type=Path, default=OUTPUT_PATH)
    parser.add_argument("--workers", type=int, default=8)
    parser.add_argument("--max-repairs", type=int, default=3)
    parser.add_argument("--limit", type=int, default=0, help="Max pending tasks to run (0 = all)")
    parser.add_argument("--categories", type=str, default="", help="Comma-separated category filter")
    parser.add_argument("--ids", type=str, default="", help="Comma-separated task ID filter")
    parser.add_argument("--primary-model", type=str, default="glm/glm-5.3-flash")
    args = parser.parse_args()

    api_key = load_hub_api_key()
    system_prompt = build_system_prompt()
    specs: list[dict[str, str]] = json.loads(args.specs.read_text(encoding="utf-8"))

    if args.categories:
        cats = {c.strip() for c in args.categories.split(",") if c.strip()}
        specs = [s for s in specs if s["category"] in cats]
    if args.ids:
        id_set = {i.strip() for i in args.ids.split(",") if i.strip()}
        specs = [s for s in specs if s["id"] in id_set]

    args.output.parent.mkdir(parents=True, exist_ok=True)
    completed_ids = load_completed_ids(args.output)
    pending = [s for s in specs if s["id"] not in completed_ids]
    if args.limit > 0:
        pending = pending[: args.limit]

    model_chain = [args.primary_model] + [m for m in DEFAULT_MODEL_CHAIN if m != args.primary_model]
    print(
        f"Loaded {len(specs)} specs | already verified: {len(completed_ids)} | "
        f"pending: {len(pending)} | workers: {args.workers} | models: {model_chain}",
        flush=True,
    )
    if not pending:
        return 0

    write_lock = threading.Lock()
    stats = {"verified": 0, "failed": 0}
    cat_counts: dict[str, int] = {}

    def worker(spec: dict[str, str]) -> dict[str, Any]:
        return synthesize_one(
            spec=spec,
            system_prompt=system_prompt,
            api_key=api_key,
            model_chain=model_chain,
            max_repairs=args.max_repairs,
        )

    start_ts = time.time()
    with args.output.open("a", encoding="utf-8") as out_f:
        with concurrent.futures.ThreadPoolExecutor(max_workers=args.workers) as pool:
            future_map = {pool.submit(worker, spec): spec for spec in pending}
            for idx, fut in enumerate(concurrent.futures.as_completed(future_map), start=1):
                spec = future_map[fut]
                try:
                    res = fut.result()
                except Exception as exc:
                    res = {
                        "ok": False,
                        "id": spec["id"],
                        "category": spec["category"],
                        "failure": {"stage": "exception", "error": str(exc)},
                    }
                with write_lock:
                    if res.get("ok"):
                        rec = res["record"]
                        out_f.write(json.dumps(rec, ensure_ascii=False) + "\n")
                        out_f.flush()
                        stats["verified"] += 1
                        cat_counts[rec["category"]] = cat_counts.get(rec["category"], 0) + 1
                        print(
                            f"[{idx}/{len(pending)}] PASS {rec['id']} "
                            f"(cat={rec['category']}, rounds={res['rounds']}, "
                            f"tests={rec['tests_passed']}, model={res['model']})",
                            flush=True,
                        )
                    else:
                        stats["failed"] += 1
                        fail_obj = res.get("failure") or {}
                        fail_stage = fail_obj.get("stage", "unknown")
                        fail_hint = json.dumps(fail_obj, ensure_ascii=False)[:220]
                        print(
                            f"[{idx}/{len(pending)}] FAIL {spec['id']} "
                            f"(cat={spec['category']}, stage={fail_stage}, hint={fail_hint})",
                            flush=True,
                        )

    elapsed = time.time() - start_ts
    print(
        f"\nCompleted in {elapsed:.1f}s: verified={stats['verified']}/{len(pending)}, "
        f"failed={stats['failed']}, breakdown={cat_counts}",
        flush=True,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
