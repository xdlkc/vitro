#!/usr/bin/env python3
"""Combine, deduplicate, firewall-check, format, and split Vitro training datasets."""

from __future__ import annotations

import argparse
import hashlib
import json
import random
import re
import sys
from pathlib import Path
from typing import Any

DEFAULT_REPO_ROOT = Path(__file__).resolve().parents[2]

SYSTEM_PROMPT = (
    "You are an expert Vitro 0.0.1 systems engineer. Write self-contained, "
    "compiler-verified Vitro modules with explicit effects, contracts, capability mocks, "
    "and unit tests inside a ```vitro code block."
)


V2_HOLDOUT_MODULES = (
    "codec::wal_frame",
    "auth::vault_envelope",
    "rpc::frame_router",
    "ingest::log_sanitizer",
    "worker::pool_state",
    "edge::plugin_tracer",
)

V2_API_TOKENS = (
    "Bytes",
    "ByteBuf",
    "bits.",
    "crypto.",
    "proto.",
    "compress.",
    "regex.",
    "time.",
    "otel.",
    "tcp.",
    "tls.",
    "ffi.",
    "CancelToken",
    "AtomicInt",
    "RwCell",
    "recv_timeout",
    "with_timeout",
    "select_index",
    "read_bytes",
    "append_bytes",
    "sys.",
)


def is_scenario5_forbidden(text: str) -> bool:
    """Strict Scenario 5 and V2 holdout firewall check."""
    if "order::refund" in text or "process_refund" in text:
        return True
    if "OrderState" in text and "Refunded" in text:
        return True
    if any(mod in text for mod in V2_HOLDOUT_MODULES):
        return True
    return False


def assert_no_scenario5(text: str, label: str) -> None:
    if is_scenario5_forbidden(text):
        raise AssertionError(f"Holdout firewall violation detected in {label}")


def normalize_hash(text: str) -> str:
    norm = "\n".join(line.rstrip() for line in text.strip().splitlines())
    return hashlib.sha256(norm.encode("utf-8")).hexdigest()


def load_jsonl(path: Path) -> list[dict[str, Any]]:
    if not path.exists():
        return []
    rows: list[dict[str, Any]] = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line:
            rows.append(json.loads(line))
    return rows


def clean_reasoning_text(raw: str) -> str:
    """Strip outer <think>...</think> tags if already present."""
    text = raw.strip()
    text = re.sub(r"^\s*<think>\s*", "", text, flags=re.IGNORECASE)
    text = re.sub(r"\s*</think>\s*$", "", text, flags=re.IGNORECASE)
    return text.strip()


def synthesize_seed_reasoning(code: str, source_origin: str) -> str:
    """Create a concise structural <think> trace for seeds without pre-authored reasoning."""
    mod_m = re.search(r"^\s*module\s+([A-Za-z0-9_:]+)", code, re.M)
    mod_name = mod_m.group(1) if mod_m else "app::module"
    structs = re.findall(r"^\s*(?:pub\s+)?struct\s+([A-Za-z0-9_]+)", code, re.M)
    enums = re.findall(r"^\s*(?:pub\s+)?enum\s+([A-Za-z0-9_]+)", code, re.M)
    traits = re.findall(r"^\s*(?:pub\s+)?trait\s+([A-Za-z0-9_]+)", code, re.M)
    caps = re.findall(r"^\s*capability\s+([A-Za-z0-9_]+)", code, re.M)
    fns = re.findall(r"^\s*(?:pub\s+)?(?:async\s+)?fn\s+([A-Za-z0-9_]+)", code, re.M)
    tests = re.findall(r'^\s*test\s+"([^"]+)"', code, re.M)
    effects = sorted(
        {
            eff.strip()
            for grp in re.findall(r"effects\s*\[([^\]]+)\]", code)
            for eff in grp.split(",")
            if eff.strip()
        }
    )

    steps: list[str] = [f"Designing Vitro 0.0.1 module `{mod_name}` (source: `{source_origin}`)."]
    if structs or enums or traits:
        parts = []
        if structs:
            parts.append(f"structs {', '.join(structs[:4])}")
        if enums:
            parts.append(f"enums {', '.join(enums[:4])} with qualified variants and exhaustive `match`")
        if traits:
            parts.append(f"traits {', '.join(traits[:3])}")
        steps.append("Model the domain with " + "; ".join(parts) + ".")
    if caps or effects:
        cap_str = f"capabilities {', '.join(caps)}" if caps else "standard capabilities"
        eff_str = f"effects `[{', '.join(effects)}]`" if effects else "pure value semantics"
        steps.append(f"Declare {cap_str} and annotate functions explicitly with {eff_str}.")
    if re.search(r"\b(?:requires|ensures)\b", code):
        steps.append("Attach `requires`/`ensures` contracts to enforce invariants at runtime and property fuzzing.")
    if fns:
        steps.append(f"Implement core functions ({', '.join(fns[:5])}) with CoW/value semantics.")
    if tests:
        steps.append(f"Add deterministic `mock` blocks (where needed) and {len(tests)} `test` block(s) so `vitro check` and `vitro test` pass cleanly.")
    else:
        steps.append("Ensure all types, ownership/mutability (`let mut`), and effect signatures pass `vitro check` with zero warnings.")
    return " ".join(steps)


def format_multifile_bundle(files: list[dict[str, str]]) -> str:
    chunks: list[str] = []
    for f in files:
        path = f["path"]
        content = f["content"].strip()
        lang = "toml" if path.endswith(".toml") else "vitro"
        chunks.append(f"### File: `{path}`\n```{lang}\n{content}\n```")
    return "\n\n".join(chunks)


def format_assistant_message(reasoning: str, body: str, use_think: bool, is_multifile: bool = False) -> str:
    rendered_body = body.strip() if is_multifile else f"```vitro\n{body.strip()}\n```"
    if use_think:
        think_clean = clean_reasoning_text(reasoning)
        return f"<think>\n{think_clean}\n</think>\n\n{rendered_body}"
    return rendered_body


def collect_unified_items(data_dir: Path) -> tuple[list[dict[str, Any]], dict[str, int]]:
    """Load, deduplicate, and firewall-filter all input sources."""
    seeds = load_jsonl(data_dir / "seeds_verified.jsonl")
    multifile = load_jsonl(data_dir / "multifile_seeds.jsonl")
    synth = load_jsonl(data_dir / "synthesized_verified.jsonl")
    mutations = load_jsonl(data_dir / "mutations_verified.jsonl")

    seen_code_hashes: set[str] = set()
    seen_mut_hashes: set[str] = set()
    items: list[dict[str, Any]] = []
    counts = {
        "seeds_loaded": len(seeds),
        "multifile_loaded": len(multifile),
        "synthesized_loaded": len(synth),
        "mutations_loaded": len(mutations),
        "deduped": 0,
        "firewall_skipped": 0,
    }

    # 1. Single-file repo seeds
    for rec in seeds:
        code = rec["code"]
        prompt = rec["prompt"]
        if is_scenario5_forbidden(code) or is_scenario5_forbidden(prompt):
            counts["firewall_skipped"] += 1
            continue
        h = normalize_hash(code)
        if h in seen_code_hashes:
            counts["deduped"] += 1
            continue
        seen_code_hashes.add(h)
        reasoning = rec.get("reasoning") or synthesize_seed_reasoning(code, rec.get("source_origin", "repo"))
        items.append(
            {
                "id": rec["id"],
                "kind": "seed_generation",
                "source_origin": rec.get("source_origin", "repo"),
                "prompt": prompt,
                "reasoning": reasoning,
                "body": code,
                "is_multifile": False,
                "tests_count": int(rec.get("tests_count", 0)),
            }
        )

    # 2. Synthesized verified modules (from data-synth, if present)
    for rec in synth:
        code = rec["code"]
        prompt = rec["prompt"]
        if is_scenario5_forbidden(code) or is_scenario5_forbidden(prompt):
            counts["firewall_skipped"] += 1
            continue
        h = normalize_hash(code)
        if h in seen_code_hashes:
            counts["deduped"] += 1
            continue
        seen_code_hashes.add(h)
        category = rec.get("category", "synthesized")
        reasoning = rec.get("reasoning") or synthesize_seed_reasoning(code, f"synthesized/{category}")
        items.append(
            {
                "id": rec["id"],
                "kind": "synthesized_generation",
                "source_origin": f"synthesized/{category}",
                "prompt": prompt,
                "reasoning": reasoning,
                "body": code,
                "is_multifile": False,
                "tests_count": int(rec.get("tests_passed", rec.get("tests_count", 0))),
            }
        )

    # 3. Multi-file bundles (examples/task_hub)
    for rec in multifile:
        files = rec.get("files", [])
        bundle_body = format_multifile_bundle(files)
        prompt = rec["prompt"]
        if is_scenario5_forbidden(bundle_body) or is_scenario5_forbidden(prompt):
            counts["firewall_skipped"] += 1
            continue
        h = normalize_hash(bundle_body)
        if h in seen_code_hashes:
            counts["deduped"] += 1
            continue
        seen_code_hashes.add(h)
        reasoning = rec.get("reasoning") or (
            "Designing multi-file Vitro 0.0.1 package `task_hub`. Split domain models (`src/models.vt`), "
            "storage/capability boundary (`src/store.vt`), business logic (`src/service.vt`), and CLI entry "
            "point (`src/main.vt`) wired via `vitro.toml` and explicit `import` statements, with `mock audit_sink` tests."
        )
        items.append(
            {
                "id": rec["id"],
                "kind": "multifile_generation",
                "source_origin": rec.get("source_origin", "examples/task_hub"),
                "prompt": prompt,
                "reasoning": reasoning,
                "body": bundle_body,
                "is_multifile": True,
                "tests_count": int(rec.get("tests_count", 0)),
            }
        )

    # 4. Compiler-verified bugfix & test-writing mutations
    for rec in mutations:
        prompt = rec["prompt"]
        fixed_code = rec["fixed_code"]
        buggy_code = rec.get("buggy_code", "")
        reasoning = rec.get("reasoning", "")
        if any(is_scenario5_forbidden(x) for x in (prompt, fixed_code, buggy_code, reasoning)):
            counts["firewall_skipped"] += 1
            continue
        mtype = rec.get("mutation_type", "mutation")
        mh = normalize_hash(f"{mtype}\n---\n{buggy_code}\n---\n{fixed_code}")
        if mh in seen_mut_hashes:
            counts["deduped"] += 1
            continue
        seen_mut_hashes.add(mh)
        items.append(
            {
                "id": rec["id"],
                "kind": f"mutation_{mtype}",
                "source_origin": rec.get("source_origin", "mutation"),
                "prompt": prompt,
                "reasoning": reasoning or f"Analyze the `{rec.get('diagnostic_code', 'compiler')}` output and apply the minimal verified fix.",
                "body": fixed_code,
                "is_multifile": False,
                "tests_count": 1,
            }
        )

    return items, counts


def build_chatml_record(item: dict[str, Any], use_think: bool) -> dict[str, Any]:
    assistant_content = format_assistant_message(
        item["reasoning"],
        item["body"],
        use_think=use_think,
        is_multifile=item["is_multifile"],
    )
    record = {
        "id": item["id"],
        "kind": item["kind"],
        "source_origin": item["source_origin"],
        "has_thinking": use_think,
        "messages": [
            {"role": "system", "content": SYSTEM_PROMPT},
            {"role": "user", "content": item["prompt"]},
            {"role": "assistant", "content": assistant_content},
        ],
    }
    for msg in record["messages"]:
        assert_no_scenario5(msg["content"], f"sample {item['id']} ({msg['role']})")
    return record


def assign_reasoning_mix(items: list[dict[str, Any]], think_ratio: float, seed: int) -> list[dict[str, Any]]:
    """Assign >= think_ratio (default 82%) <think> samples deterministically within a split."""
    n = len(items)
    if n == 0:
        return []
    target_think = max(int(round(n * think_ratio)), int((n * 4 + 4) // 5))  # strictly >= 80%
    target_think = min(n, target_think)
    indices = list(range(n))
    rng = random.Random(seed)
    rng.shuffle(indices)
    think_set = set(indices[:target_think])
    return [build_chatml_record(item, use_think=(i in think_set)) for i, item in enumerate(items)]


def build_grpo_prompts(items: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Create deduplicated single-file generation & fix prompts for Stage 2 RLVR."""
    seen_prompts: set[str] = set()
    grpo_rows: list[dict[str, Any]] = []
    for item in items:
        if item["is_multifile"]:
            continue
        user_prompt = item["prompt"].strip()
        # Ensure GRPO generation prompts ask for at least one unit test so vitro_reward can score >= 0.9
        if item["kind"] in ("seed_generation", "synthesized_generation") and "test" not in user_prompt.lower():
            user_prompt += ' Include at least one unit test block (`test "..."`) so `vitro test` passes.'
        h = normalize_hash(user_prompt)
        if h in seen_prompts:
            continue
        seen_prompts.add(h)
        assert_no_scenario5(user_prompt, f"grpo_prompt {item['id']}")
        grpo_rows.append(
            {
                "id": item["id"],
                "kind": item["kind"],
                "messages": [
                    {"role": "system", "content": SYSTEM_PROMPT},
                    {"role": "user", "content": user_prompt},
                ],
                "prompt": user_prompt,
            }
        )
    return grpo_rows


def build_hard_grpo_prompts(
    specs_path: Path,
    sft_prompt_hashes: set[str],
) -> list[dict[str, Any]]:
    """Build unseen hard GRPO prompts with 0% overlap against SFT train/val and eval holdouts."""
    specs = json.loads(specs_path.read_text(encoding="utf-8"))
    rows: list[dict[str, Any]] = []
    seen_hard_hashes: set[str] = set()
    for spec in specs:
        prompt = spec["prompt"].strip()
        if "test" not in prompt.lower():
            prompt += ' Include at least 2 deterministic unit test blocks (`test "..."`) so `vitro test` passes.'
        assert_no_scenario5(prompt, f"hard_grpo:{spec['id']}")
        h = normalize_hash(prompt)
        if h in sft_prompt_hashes or h in seen_hard_hashes:
            continue
        seen_hard_hashes.add(h)
        rows.append(
            {
                "id": spec["id"],
                "kind": "grpo_hard_generation",
                "category": spec.get("category", "grpo_hard"),
                "messages": [
                    {"role": "system", "content": SYSTEM_PROMPT},
                    {"role": "user", "content": prompt},
                ],
                "prompt": prompt,
            }
        )
    return rows


def compute_length_stats(rows: list[dict[str, Any]]) -> dict[str, Any]:
    lengths = sorted(sum(len(m["content"]) for m in r["messages"]) for r in rows)
    if not lengths:
        return {"avg_chars": 0.0, "p95_chars": 0, "max_chars": 0, "over_14000_chars": 0}
    p95_idx = min(len(lengths) - 1, int(0.95 * (len(lengths) - 1)))
    return {
        "avg_chars": round(sum(lengths) / len(lengths), 1),
        "p95_chars": lengths[p95_idx],
        "max_chars": lengths[-1],
        "over_14000_chars": sum(1 for x in lengths if x > 14000),
    }


def compute_v2_api_coverage(rows: list[dict[str, Any]]) -> dict[str, int]:
    coverage: dict[str, int] = {tok: 0 for tok in V2_API_TOKENS}
    for r in rows:
        asst = r["messages"][2]["content"]
        for tok in V2_API_TOKENS:
            if tok in asst:
                coverage[tok] += 1
    return coverage


def write_jsonl(path: Path, rows: list[dict[str, Any]]) -> None:
    with path.open("w", encoding="utf-8") as f:
        for row in rows:
            f.write(json.dumps(row, ensure_ascii=False) + "\n")


def main() -> int:
    parser = argparse.ArgumentParser(description="Build Vitro Qwen3.8-27B SFT & GRPO datasets.")
    parser.add_argument(
        "--data-dir",
        type=Path,
        default=DEFAULT_REPO_ROOT / "training" / "data",
    )
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--val-ratio", type=float, default=0.05)
    parser.add_argument("--min-val", type=int, default=40)
    parser.add_argument("--think-ratio", type=float, default=0.82)
    parser.add_argument(
        "--hard-grpo-specs",
        type=Path,
        default=None,
        help="Optional JSON specs file for building unseen hard GRPO prompts (grpo_prompts_hard.jsonl).",
    )
    args = parser.parse_args()

    if args.think_ratio < 0.80:
        raise ValueError("--think-ratio must be >= 0.80 per Qwen3.8-27B guidelines")

    data_dir = args.data_dir.resolve()
    data_dir.mkdir(parents=True, exist_ok=True)

    items, load_counts = collect_unified_items(data_dir)
    if not items:
        raise RuntimeError(f"No verified samples found in {data_dir}")

    rng = random.Random(args.seed)
    shuffled = list(items)
    rng.shuffle(shuffled)

    if len(shuffled) <= args.min_val:
        val_count = max(1, len(shuffled) // 5)
    else:
        val_count = max(args.min_val, int(round(len(shuffled) * args.val_ratio)))
        val_count = min(val_count, len(shuffled) - 1)

    val_items = shuffled[:val_count]
    train_items = shuffled[val_count:]

    train_rows = assign_reasoning_mix(train_items, args.think_ratio, args.seed + 1)
    val_rows = assign_reasoning_mix(val_items, args.think_ratio, args.seed + 2)
    grpo_rows = build_grpo_prompts(shuffled)

    # Final strict Scenario 5 firewall + reasoning ratio verification
    for split_name, rows in (("train", train_rows), ("val", val_rows)):
        think_cnt = 0
        for row in rows:
            asst = row["messages"][2]["content"]
            if asst.startswith("<think>"):
                think_cnt += 1
            for m in row["messages"]:
                assert_no_scenario5(m["content"], f"{split_name}:{row['id']}")
        ratio = think_cnt / len(rows)
        assert ratio >= 0.80, f"{split_name} think ratio {ratio:.3f} < 0.80"

    for row in grpo_rows:
        assert_no_scenario5(row["prompt"], f"grpo:{row['id']}")

    train_path = data_dir / "train.jsonl"
    val_path = data_dir / "val.jsonl"
    grpo_path = data_dir / "grpo_prompts.jsonl"
    stats_path = data_dir / "dataset_stats.json"

    write_jsonl(train_path, train_rows)
    write_jsonl(val_path, val_rows)
    write_jsonl(grpo_path, grpo_rows)

    hard_grpo_rows: list[dict[str, Any]] = []
    hard_grpo_path = data_dir / "grpo_prompts_hard.jsonl"
    sft_prompt_hashes = {
        normalize_hash(r["messages"][1]["content"]) for r in (train_rows + val_rows)
    }
    grpo_hard_sft_overlap = 0
    if args.hard_grpo_specs is not None:
        hard_grpo_rows = build_hard_grpo_prompts(args.hard_grpo_specs.resolve(), sft_prompt_hashes)
        grpo_hard_sft_overlap = sum(
            1 for r in hard_grpo_rows if normalize_hash(r["prompt"]) in sft_prompt_hashes
        )
        assert grpo_hard_sft_overlap == 0, f"Hard GRPO overlap detected: {grpo_hard_sft_overlap}"
        write_jsonl(hard_grpo_path, hard_grpo_rows)

    kind_counts: dict[str, int] = {}
    for item in items:
        k = item["kind"]
        kind_counts[k] = kind_counts.get(k, 0) + 1

    train_think = sum(1 for r in train_rows if r["has_thinking"])
    val_think = sum(1 for r in val_rows if r["has_thinking"])

    outputs_map = {
        "train": str(train_path),
        "val": str(val_path),
        "grpo_prompts": str(grpo_path),
    }
    if hard_grpo_rows:
        outputs_map["grpo_prompts_hard"] = str(hard_grpo_path)

    stats = {
        "total_samples": len(items),
        "train_count": len(train_rows),
        "val_count": len(val_rows),
        "grpo_prompts_count": len(grpo_rows),
        "grpo_hard_count": len(hard_grpo_rows),
        "grpo_hard_sft_overlap": grpo_hard_sft_overlap,
        "train_think_count": train_think,
        "train_think_ratio": round(train_think / len(train_rows), 4),
        "val_think_count": val_think,
        "val_think_ratio": round(val_think / len(val_rows), 4),
        "overall_think_ratio": round((train_think + val_think) / len(items), 4),
        "scenario5_firewall_passed": True,
        "v2_holdout_firewall_passed": True,
        "train_length_stats": compute_length_stats(train_rows),
        "val_length_stats": compute_length_stats(val_rows),
        "v2_api_coverage": compute_v2_api_coverage(train_rows),
        "source_counts": load_counts,
        "kind_breakdown": dict(sorted(kind_counts.items())),
        "outputs": outputs_map,
    }
    stats_path.write_text(json.dumps(stats, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    print(json.dumps(stats, indent=2, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())
