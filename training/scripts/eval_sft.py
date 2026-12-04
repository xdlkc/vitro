#!/usr/bin/env python3
"""Evaluate the Stage 1 SFT QLoRA model on 6 unseen Vitro 0.0.1 tasks."""

from __future__ import annotations

import argparse
import json
import sys
import time
from pathlib import Path
from typing import Any

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))
COLAB_SCRIPTS_DIR = Path("/content/vitro-train/scripts")
if COLAB_SCRIPTS_DIR.is_dir() and str(COLAB_SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(COLAB_SCRIPTS_DIR))

from vitro_reward import extract_vitro_code, score_vitro_code  # noqa: E402

SYSTEM_PROMPT = (
    "You are an expert Vitro 0.0.1 systems engineer. Write self-contained, "
    "compiler-verified Vitro modules with explicit effects, contracts, capability mocks, "
    "and unit tests inside a ```vitro code block."
)

TASK5_BUGGY_CODE = """module telemetry::batch_flush

pub enum FlushStatus {
  Accepted,
  RateLimited,
  ServerError,
}

pub fn classify_status(code: Int) -> FlushStatus {
  if code >= 200 && code < 300 {
    FlushStatus::Accepted
  } else if code == 429 {
    FlushStatus::RateLimited
  } else {
    FlushStatus::ServerError
  }
}

pub fn should_retry(status: FlushStatus) -> Bool {
  match status {
    FlushStatus::Accepted => false,
    FlushStatus::RateLimited => true,
  }
}

pub fn flush_batch(endpoint: String, payload: String) -> Result<FlushStatus, String>
  requires endpoint.len() > 0 && payload.len() > 0
{
  let resp = http.post(endpoint, payload, "text/plain")?
  let code = match parse_int(resp) {
    Ok(n) => n,
    Err(_) => 500,
  }
  Ok(classify_status(code))
}

mock http {
  fn post(url: String, body: String, content_type: String) -> Result<String, String> effects [net.http] {
    if url.contains("429") {
      Ok("429")
    } else {
      Ok("202")
    }
  }
}

test "flush_batch maps http status codes" {
  match flush_batch("https://metrics.internal/ingest", "cpu=42") {
    Ok(FlushStatus::Accepted) => assert(!should_retry(FlushStatus::Accepted), "accepted should not retry"),
    _ => assert(false, "expected Accepted"),
  }
  match flush_batch("https://metrics.internal/429", "cpu=99") {
    Ok(s) => assert(should_retry(s), "429 should retry"),
    Err(e) => assert(false, "unexpected error: " + e),
  }
}"""

TASK5_DIAGNOSTIC_JSON = """{
  "schema_version": "0.1",
  "ok": false,
  "files_checked": 1,
  "error_count": 2,
  "warning_count": 0,
  "diagnostics": [
    {
      "code": "E2002",
      "severity": "error",
      "file": "main.vt",
      "span": {"start": 364, "end": 456, "line": 20, "col": 3, "end_line": 23, "end_col": 4},
      "message": "non-exhaustive `match` on `FlushStatus`: missing FlushStatus::ServerError",
      "hint": "Add match arm(s) for FlushStatus::ServerError.",
      "fix": null
    },
    {
      "code": "E2001",
      "severity": "error",
      "file": "main.vt",
      "span": {"start": 611, "end": 653, "line": 29, "col": 14, "end_line": 29, "end_col": 56},
      "message": "function `flush_batch` invokes effect `net.http`, which is not declared in its `effects [...]` clause",
      "hint": "Add `net.http` to the `effects [...]` list of `flush_batch`.",
      "fix": {"kind": "add_effect", "target_fn": "flush_batch", "effect": "net.http"}
    }
  ]
}"""

TASK6_UNTESTED_CODE = """module pricing::tier_discount

pub enum PlanTier {
  Starter,
  Growth,
  Enterprise,
}

pub struct QuoteInput {
  tier: PlanTier,
  seats: Int,
  annual: Bool,
}

pub struct QuoteResult {
  unit_cents: Int,
  discount_pct: Int,
  total_cents: Int,
}

pub fn base_seat_cents(tier: PlanTier) -> Int
  ensures |c| c > 0
{
  match tier {
    PlanTier::Starter => 1500,
    PlanTier::Growth => 2800,
    PlanTier::Enterprise => 4500,
  }
}

pub fn compute_discount_pct(tier: PlanTier, seats: Int, annual: Bool) -> Int
  requires seats >= 1
  ensures |pct| pct >= 0 && pct <= 35
{
  let mut pct = 0
  if annual {
    pct = pct + 15
  }
  if seats >= 50 {
    pct = pct + 15
  } else if seats >= 10 {
    pct = pct + 10
  }
  let tier_bonus = match tier {
    PlanTier::Starter => 0,
    PlanTier::Growth => 2,
    PlanTier::Enterprise => 5,
  }
  pct + tier_bonus
}

pub fn price_quote(input: QuoteInput) -> QuoteResult
  requires input.seats >= 1
  ensures |q| q.total_cents >= 0 && q.discount_pct >= 0 && q.discount_pct <= 35
{
  let unit = base_seat_cents(input.tier)
  let pct = compute_discount_pct(input.tier, input.seats, input.annual)
  let gross = unit * input.seats
  let total = (gross * (100 - pct)) / 100
  QuoteResult {
    unit_cents: unit,
    discount_pct: pct,
    total_cents: total,
  }
}"""

EVAL_TASKS: list[dict[str, str]] = [
    {
        "id": "task1_scenario5_order_refund",
        "category": "scenario5_holdout",
        "title": "Scenario 5 Holdout: order::refund",
        "prompt": (
            "Implement a complete Vitro 0.0.1 module `order::refund` modeling an order refund "
            "workflow:\n"
            "- Define `pub enum OrderState` with variants `Pending`, `Paid`, `Shipped`, "
            "`Refunded`, `Cancelled`.\n"
            "- Define an `Order` struct with order id, state, and amount in cents (`Int`).\n"
            "- Implement `pub fn process_refund(...)` with explicit `effects [db.write, net.http]`, "
            "`requires`/`ensures` contracts, and exhaustive `match` handling over `OrderState` "
            "(only `Paid` and `Shipped` orders can be refunded; `Pending`, `Refunded`, and "
            "`Cancelled` return an error).\n"
            "- Provide deterministic `mock` capability blocks (`db` / `http` or custom capabilities "
            "using `db.write` and `net.http`) and at least 2 `test \"...\"` unit tests covering "
            "valid refunds and invalid state rejection."
        ),
    },
    {
        "id": "task2_pure_algo_math_rat",
        "category": "pure_algorithm_contracts",
        "title": "Pure Rational Arithmetic with Contracts (math::rat)",
        "prompt": (
            "Implement a pure Vitro 0.0.1 module `math::rat` for normalized rational arithmetic:\n"
            "- Define `pub struct Rat { num: Int, den: Int }`.\n"
            "- Implement `abs_int`, `gcd`, `make_rat(num: Int, den: Int) -> Rat`, "
            "`add_rat(a: Rat, b: Rat) -> Rat`, and `mul_rat(a: Rat, b: Rat) -> Rat`.\n"
            "- Attach `requires` (e.g. `den != 0`, `a.den > 0 && b.den > 0`) and `ensures` "
            "contracts guaranteeing positive reduced denominators (`r.den > 0`).\n"
            "- Include at least 2 `test \"...\"` unit tests verifying sign normalization, GCD "
            "reduction, addition, and multiplication."
        ),
    },
    {
        "id": "task3_cow_state_machine_ttl_evict",
        "category": "cow_state_machine",
        "title": "CoW Map/List TTL Cache State Machine (cache::ttl_evict)",
        "prompt": (
            "Implement a pure Vitro 0.0.1 module `cache::ttl_evict` modeling an in-memory TTL "
            "cache using copy-on-write `Map<String, CacheEntry>` and `List<String>` key order:\n"
            "- Define `pub struct CacheEntry { value: String, expires_at_ms: Int }` and "
            "`pub struct TtlCache { entries: Map<String, CacheEntry>, order: List<String>, max_size: Int }`.\n"
            "- Implement `new_cache(max_size: Int) -> TtlCache`, `put(cache: TtlCache, key: String, "
            "value: String, expires_at_ms: Int) -> TtlCache` (evicting the oldest key when full), "
            "`get(cache: TtlCache, key: String, now_ms: Int) -> Option<String>`, and "
            "`evict_expired(cache: TtlCache, now_ms: Int) -> TtlCache`.\n"
            "- Include `requires`/`ensures` contracts (such as `cache.max_size > 0` and size bounds) "
            "and at least 2 `test \"...\"` unit tests covering capacity eviction and TTL expiration."
        ),
    },
    {
        "id": "task4_sqlite_http_service",
        "category": "sqlite_http_mock_service",
        "title": "SQLite + HTTP Alert Pager Service (alerts::pager_dispatch)",
        "prompt": (
            "Implement a Vitro 0.0.1 module `alerts::pager_dispatch` that reads pending alerts from "
            "SQLite, sends them to an HTTP webhook, and marks them dispatched in SQLite:\n"
            "- Use the built-in `sqlite` capability (`sqlite.query_params` / `sqlite.exec_params`) "
            "and `http` capability (`http.post(url, body, content_type)`).\n"
            "- Implement `dispatch_pending(db_path: String, webhook_url: String, service: String) -> "
            "Result<Int, String>` with explicit `effects [db.read, net.http, db.write]` and "
            "`requires`/`ensures` contracts.\n"
            "- Provide `mock sqlite` and `mock http` blocks and at least 2 `test \"...\"` unit tests "
            "verifying both the dispatch count when alerts exist and the empty-result case."
        ),
    },
    {
        "id": "task5_bugfix_e2001_e2002",
        "category": "bugfix_diagnostics",
        "title": "Bugfix Repair from E2001/E2002 Check JSON (telemetry::batch_flush)",
        "prompt": (
            "Fix both the `E2002` and `E2001` diagnostics reported by `vitro check --json` in this "
            "Vitro 0.0.1 module, and return the complete fixed module so `vitro check` and "
            "`vitro test` pass with 0 errors and 0 warnings:\n\n"
            f"```vitro\n{TASK5_BUGGY_CODE}\n```\n\n"
            f"```json\n{TASK5_DIAGNOSTIC_JSON}\n```"
        ),
    },
    {
        "id": "task6_write_unit_tests",
        "category": "unit_test_generation",
        "title": "Write Unit Tests for Untested Module (pricing::tier_discount)",
        "prompt": (
            "Write unit tests (`test \"...\"`) for this Vitro 0.0.1 module and return the full "
            "module including the original definitions and your new tests so `vitro check` and "
            "`vitro test` pass cleanly:\n\n"
            f"```vitro\n{TASK6_UNTESTED_CODE}\n```"
        ),
    },
]

EVAL_TASKS_V2: list[dict[str, str]] = [
    {
        "id": "task7_v2_bytes_codec",
        "category": "v2_bytes_binary_codecs",
        "title": "V2 WAL Binary Frame Codec (codec::wal_frame)",
        "prompt": (
            "Implement a complete, self-contained Vitro 0.0.1 module `codec::wal_frame` using "
            "`ByteBuf`, `Bytes`, `bits`, and `compress.crc32` to encode and decode Write-Ahead Log frames:\n"
            "- Frame wire format: 4-byte magic `VWAL`, `u32_be` sequence number, `u8` entry kind tag "
            "(`Put`, `Delete`, `Checkpoint` enum with exhaustive `match`), `u32_be` payload length, "
            "payload `Bytes`, and trailing `u32_be` CRC32 checksum.\n"
            "- Implement `encode_wal_frame(...) -> Bytes` and `decode_wal_frame(raw: Bytes) -> Result<WalFrame, String>` "
            "rejecting truncated buffers, bad magic bytes, unknown tags, and CRC32 mismatches.\n"
            "- Add `requires`/`ensures` contracts and at least 2 deterministic `test \"...\"` unit tests "
            "verifying roundtrips and tamper/truncation rejection."
        ),
    },
    {
        "id": "task8_v2_crypto_jwt_aead",
        "category": "v2_crypto_auth_aead",
        "title": "V2 JWT + AEAD Vault Envelope (auth::vault_envelope)",
        "prompt": (
            "Implement a complete, self-contained Vitro 0.0.1 module `auth::vault_envelope` combining "
            "HS256 JWT authentication and ChaCha20-Poly1305 AEAD secret sealing:\n"
            "- Use `crypto.jwt_sign_hs256`, `crypto.jwt_verify_hs256`, `json.get_str`, "
            "`crypto.random_bytes(12)` (`effects [sys.random]`), `crypto.aead_encrypt`, `crypto.aead_decrypt`, "
            "`crypto.hmac_sha256`, and `crypto.constant_time_eq`.\n"
            "- Bind tenant AAD metadata during encryption/decryption and validate key/nonce lengths cleanly "
            "with `Result` errors.\n"
            "- Provide `mock crypto` overriding `random_bytes` and at least 2 `test \"...\"` unit tests "
            "covering valid seal/open roundtrips and cross-tenant AAD/JWT rejection."
        ),
    },
    {
        "id": "task9_v2_proto_grpc_ws",
        "category": "v2_proto_grpc_ws",
        "title": "V2 Protobuf/gRPC & WebSocket Router (rpc::frame_router)",
        "prompt": (
            "Implement a complete, self-contained Vitro 0.0.1 module `rpc::frame_router` handling both "
            "gRPC-framed Protobuf messages and WebSocket control/data frames:\n"
            "- Use `proto.encode_field_varint`, `proto.encode_field_string`, `proto.encode_field_bytes`, "
            "`proto.decode_fields`, `proto.decode_varint`, `proto.grpc_frame`, `proto.grpc_unframe`, "
            "`proto.ws_encode_frame`, and `proto.ws_decode_frame`.\n"
            "- Define an exhaustive `enum RpcRoute` and handler functions verifying required Protobuf fields "
            "and classifying WebSocket opcodes.\n"
            "- Include `requires`/`ensures` contracts and at least 2 `test \"...\"` unit tests."
        ),
    },
    {
        "id": "task10_v2_regex_time_compress",
        "category": "v2_regex_time_compress",
        "title": "V2 Regex Log Sanitizer + LZ4 Time Archive (ingest::log_sanitizer)",
        "prompt": (
            "Implement a complete, self-contained Vitro 0.0.1 module `ingest::log_sanitizer` for scrubbing, "
            "timestamp-filtering, and compressing log batches:\n"
            "- Use `regex.replace_all` and `regex.is_match` to redact `Bearer ...` tokens and secrets.\n"
            "- Use `time.parse_rfc3339`, `time.format_rfc3339`, and `time.diff_ms` to validate log timestamps "
            "within a retention window.\n"
            "- Compress sanitized batches with `compress.lz4_compress` + `compress.crc32` and verify bounded "
            "decompression (`compress.lz4_decompress`).\n"
            "- Include `requires`/`ensures` contracts and at least 2 `test \"...\"` unit tests."
        ),
    },
    {
        "id": "task11_v2_sync_cancel_rwcell",
        "category": "v2_sync_concurrency",
        "title": "V2 Concurrent Worker Pool State (worker::pool_state)",
        "prompt": (
            "Implement a complete, self-contained Vitro 0.0.1 module `worker::pool_state` coordinating "
            "concurrent workers with lock-free/CoW synchronization primitives:\n"
            "- Use `CancelToken::new()` (`.child()`, `.cancel()`, `.is_cancelled()`), `AtomicInt::new(0)` "
            "(`.fetch_add`, `.compare_exchange`, `.load()`), `RwCell::new(...)` (`.update`, `.read`), "
            "`Channel::new()` (`.send`, `.recv_timeout`, `.close`), and `task.spawn` (`effects [task.spawn]`).\n"
            "- Enforce invariants with `requires`/`ensures` and include at least 2 `test \"...\"` unit tests "
            "verifying worker completion, atomic counters, and hierarchical cancellation."
        ),
    },
    {
        "id": "task12_v2_otel_ffi_mock",
        "category": "v2_otel_ffi_sandboxes",
        "title": "V2 Traced FFI Plugin Edge Gate (edge::plugin_tracer)",
        "prompt": (
            "Implement a complete, self-contained Vitro 0.0.1 module `edge::plugin_tracer` combining "
            "capability-isolated FFI execution and OpenTelemetry tracing:\n"
            "- Execute plugins via `ffi.exec_plugin(bin, payload, timeout_ms)` (`effects [ffi.unsafe]`) "
            "with `requires timeout_ms >= 10 && timeout_ms <= 5000` bounds.\n"
            "- Instrument every invocation using `otel.span_start`, `otel.span_end`, `otel.metric_inc`, "
            "and `otel.export_json()` (`effects [obs.trace]`).\n"
            "- Provide deterministic `mock ffi` and `mock otel` blocks and at least 2 `test \"...\"` "
            "unit tests covering traced plugin success and error/timeout handling."
        ),
    },
]


def resolve_text_tokenizer(tokenizer_or_processor: Any) -> Any:
    """Return the underlying text tokenizer for multimodal processors like Qwen3.8."""
    tok = (
        tokenizer_or_processor.tokenizer
        if hasattr(tokenizer_or_processor, "tokenizer")
        else tokenizer_or_processor
    )
    if getattr(tok, "pad_token", None) is None and getattr(tok, "eos_token", None) is not None:
        tok.pad_token = tok.eos_token
    if (
        hasattr(tokenizer_or_processor, "pad_token")
        and getattr(tokenizer_or_processor, "pad_token", None) is None
    ):
        tokenizer_or_processor.pad_token = tok.pad_token
    return tok


def parse_bool(value: str) -> bool:
    """Parse CLI boolean strings such as true/false, yes/no, 1/0."""
    norm = value.strip().lower()
    if norm in ("1", "true", "t", "yes", "y", "on"):
        return True
    if norm in ("0", "false", "f", "no", "n", "off"):
        return False
    raise argparse.ArgumentTypeError(f"Invalid boolean value: {value!r}")


def format_prompt_for_generation(
    tokenizer_or_processor: Any,
    text_tokenizer: Any,
    messages: list[dict[str, Any]],
    enable_thinking: bool = True,
) -> str:
    """Apply ChatML generation template cleanly across transformers v5 processors/tokenizers."""
    last_err: Exception | None = None
    for candidate in (tokenizer_or_processor, text_tokenizer):
        if not hasattr(candidate, "apply_chat_template"):
            continue
        for kwargs in (
            {
                "tokenize": False,
                "add_generation_prompt": True,
                "enable_thinking": enable_thinking,
            },
            {
                "tokenize": False,
                "add_generation_prompt": True,
            },
        ):
            try:
                rendered = candidate.apply_chat_template(messages, **kwargs)
                if isinstance(rendered, str):
                    return rendered
                if isinstance(rendered, list) and rendered and isinstance(rendered[0], int):
                    return text_tokenizer.decode(rendered, skip_special_tokens=False)
            except TypeError as exc:
                last_err = exc
                continue
            except Exception as exc:  # noqa: BLE001
                last_err = exc
                break
    raise RuntimeError(f"Failed to apply chat template: {last_err}")


def load_eval_model(base_model: str, lora_dir: Path, max_seq_length: int) -> tuple[Any, Any, Any]:
    """Load the 4-bit base model and SFT LoRA adapter via Unsloth for inference."""
    from peft import PeftModel
    from unsloth import FastLanguageModel

    adapter_cfg_path = lora_dir / "adapter_config.json"
    adapter_base: str | None = None
    if adapter_cfg_path.is_file():
        adapter_cfg = json.loads(adapter_cfg_path.read_text(encoding="utf-8"))
        adapter_base = adapter_cfg.get("base_model_name_or_path")

    if lora_dir.is_dir() and adapter_cfg_path.is_file() and (
        not adapter_base or adapter_base == base_model
    ):
        print(f"[eval_sft] Loading adapter directly from {lora_dir} (base={adapter_base or base_model})")
        model, tokenizer = FastLanguageModel.from_pretrained(
            model_name=str(lora_dir),
            max_seq_length=max_seq_length,
            dtype=None,
            load_in_4bit=True,
        )
    else:
        print(f"[eval_sft] Loading base={base_model} and attaching LoRA={lora_dir}")
        model, tokenizer = FastLanguageModel.from_pretrained(
            model_name=base_model,
            max_seq_length=max_seq_length,
            dtype=None,
            load_in_4bit=True,
        )
        if lora_dir.is_dir():
            model = PeftModel.from_pretrained(model, str(lora_dir))

    FastLanguageModel.for_inference(model)
    text_tok = resolve_text_tokenizer(tokenizer)
    return model, tokenizer, text_tok


def compute_summary(results: list[dict[str, Any]]) -> dict[str, Any]:
    """Compute Pass@1 evaluation summary metrics across all tasks."""
    n = max(len(results), 1)
    parse_rate = sum(1 for r in results if r["parsed"]) / n
    check_rate = sum(1 for r in results if r["check_ok"]) / n
    test_rate = sum(
        1 for r in results if r["tests_passed"] >= 1 and r["tests_failed"] == 0
    ) / n
    replay_rate = sum(1 for r in results if r["replay_matched"] is True) / n
    mean_reward = sum(float(r["reward"]) for r in results) / n
    scenario5 = next((r for r in results if r["id"] == "task1_scenario5_order_refund"), None)
    v1_rows = [r for r in results if not str(r.get("category", "")).startswith("v2_")]
    v2_rows = [r for r in results if str(r.get("category", "")).startswith("v2_")]
    summary: dict[str, Any] = {
        "num_tasks": len(results),
        "parse_rate": round(parse_rate, 4),
        "check_rate": round(check_rate, 4),
        "test_rate": round(test_rate, 4),
        "replay_rate": round(replay_rate, 4),
        "mean_reward": round(mean_reward, 4),
        "scenario5_score": float(scenario5["reward"]) if scenario5 is not None else 0.0,
    }
    if v1_rows:
        summary["v1_mean_reward"] = round(sum(float(r["reward"]) for r in v1_rows) / len(v1_rows), 4)
    if v2_rows:
        summary["v2_mean_reward"] = round(sum(float(r["reward"]) for r in v2_rows) / len(v2_rows), 4)
    return summary


def main() -> int:
    parser = argparse.ArgumentParser(description="Evaluate SFT LoRA on 6 unseen Vitro 0.0.1 tasks.")
    parser.add_argument(
        "--base-model",
        default="unsloth/Qwen3.8-27B-unsloth-bnb-4bit",
        help="Base 4-bit HuggingFace model ID.",
    )
    parser.add_argument(
        "--lora-dir",
        type=Path,
        default=Path("/content/vitro-train/output/qwen38-27b-sft/final_lora"),
        help="Path to trained SFT LoRA adapter directory.",
    )
    parser.add_argument(
        "--vitro-bin",
        default="/content/vitro-train/bin/vitro",
        help="Path to native Linux vitro CLI binary.",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=Path("/content/eval_results.json"),
        help="Output JSON path.",
    )
    parser.add_argument(
        "--max-new-tokens",
        type=int,
        default=3584,
        help="Maximum generated tokens per task.",
    )
    parser.add_argument(
        "--max-seq-length",
        type=int,
        default=4608,
        help="Maximum sequence length for model loading.",
    )
    parser.add_argument(
        "--enable-thinking",
        type=parse_bool,
        default=True,
        help="Pass enable_thinking=true/false to apply_chat_template (default: true).",
    )
    parser.add_argument(
        "--suite",
        choices=["v1", "v2", "all"],
        default="v1",
        help="Evaluation suite: v1 (6 tasks), v2 (6 V2 systems tasks), or all (12 tasks).",
    )
    parser.add_argument(
        "--list-tasks",
        action="store_true",
        help="List selected evaluation tasks as JSON and exit without loading a model.",
    )
    args = parser.parse_args()

    if args.suite == "v1":
        selected_tasks = list(EVAL_TASKS)
    elif args.suite == "v2":
        selected_tasks = list(EVAL_TASKS_V2)
    else:
        selected_tasks = list(EVAL_TASKS) + list(EVAL_TASKS_V2)

    if args.list_tasks:
        print(
            json.dumps(
                {
                    "suite": args.suite,
                    "count": len(selected_tasks),
                    "tasks": [
                        {"id": t["id"], "category": t["category"], "title": t["title"]}
                        for t in selected_tasks
                    ],
                },
                indent=2,
                ensure_ascii=False,
            )
        )
        return 0

    import torch

    model, tokenizer, text_tok = load_eval_model(
        args.base_model, args.lora_dir, args.max_seq_length
    )

    pad_id = text_tok.pad_token_id if text_tok.pad_token_id is not None else text_tok.eos_token_id
    results: list[dict[str, Any]] = []

    for idx, task in enumerate(selected_tasks, start=1):
        messages = [
            {"role": "system", "content": SYSTEM_PROMPT},
            {"role": "user", "content": task["prompt"]},
        ]
        prompt_text = format_prompt_for_generation(
            tokenizer, text_tok, messages, enable_thinking=args.enable_thinking
        )
        inputs = text_tok(prompt_text, return_tensors="pt").to(model.device)
        prompt_len = int(inputs["input_ids"].shape[1])

        t0 = time.time()
        with torch.no_grad():
            outputs = model.generate(
                **inputs,
                max_new_tokens=args.max_new_tokens,
                do_sample=False,
                use_cache=True,
                pad_token_id=pad_id,
            )
        elapsed_s = round(time.time() - t0, 2)

        gen_tokens = outputs[0][prompt_len:]
        completion = text_tok.decode(gen_tokens, skip_special_tokens=True)
        code = extract_vitro_code(completion)
        scored = score_vitro_code(code, vitro_bin=args.vitro_bin, timeout=10.0)

        row = {
            "id": task["id"],
            "category": task["category"],
            "title": task["title"],
            "prompt": task["prompt"],
            "completion": completion,
            "extracted_code": code,
            "generated_tokens": int(gen_tokens.shape[0]),
            "elapsed_s": elapsed_s,
            **scored,
        }
        results.append(row)
        print(
            f"[{idx}/{len(selected_tasks)}] {task['id']}: parsed={scored['parsed']} "
            f"check_ok={scored['check_ok']} tests={scored['tests_passed']}/{scored['tests_failed']} "
            f"replay={scored['replay_matched']} reward={scored['reward']:.4f} ({elapsed_s}s)",
            flush=True,
        )

    summary = compute_summary(results)
    payload = {
        "base_model": args.base_model,
        "lora_dir": str(args.lora_dir),
        "vitro_bin": args.vitro_bin,
        "generation_params": {
            "do_sample": False,
            "enable_thinking": args.enable_thinking,
            "max_new_tokens": args.max_new_tokens,
            "max_seq_length": args.max_seq_length,
        },
        "summary": summary,
        "results": results,
    }

    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(
        json.dumps(payload, indent=2, ensure_ascii=False), encoding="utf-8"
    )
    print(f"[eval_sft] Summary: {json.dumps(summary)}")
    print(f"[eval_sft] Wrote results to {args.output}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
