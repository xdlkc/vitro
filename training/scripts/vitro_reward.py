#!/usr/bin/env python3
"""Dense compiler/test/replay reward scorer for Vitro 0.0.1 completions.

Reward breakdown (clamped to [0.0, 1.0]):
  +0.20  Extracted Vitro code parses without syntax errors (no E0* diagnostics)
  +0.30  `vitro check --json` reports 0 errors (`error_count == 0`)
  +0.40  `vitro test --json` runs >= 1 test and reports 0 failures
  +0.10  `vitro replay --json --source` matches on unit test trace(s)
  -0.05  Per compiler warning (`warning_count`)
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

THINK_BLOCK_RE = re.compile(r"<think>.*?</think>", re.DOTALL | re.IGNORECASE)
FENCED_BLOCK_RE = re.compile(
    r"```([a-zA-Z0-9_-]*)\s*\n(.*?)```", re.DOTALL
)
MODULE_LINE_RE = re.compile(r"(?m)^\s*module\s+[A-Za-z_][A-Za-z0-9_:]*")


def strip_thinking(text: str) -> str:
    """Remove <think>...</think> blocks from model output."""
    cleaned = THINK_BLOCK_RE.sub("", text)
    # If an unclosed <think> tag remains, discard content inside it when no fence follows.
    if "<think>" in cleaned.lower():
        idx = cleaned.lower().find("<think>")
        tail = cleaned[idx:]
        if "```" not in tail:
            cleaned = cleaned[:idx]
    return cleaned.strip()


def extract_vitro_code(text: str) -> str:
    """Extract Vitro source code from ```vitro / ```vt / ```text fences or raw module text."""
    if not text or not text.strip():
        return ""

    cleaned = strip_thinking(text)
    if not cleaned:
        return ""

    matches = FENCED_BLOCK_RE.findall(cleaned)
    if matches:
        preferred: list[str] = []
        fallback: list[str] = []
        for lang, body in matches:
            lang_norm = lang.strip().lower()
            code = body.strip()
            if not code:
                continue
            if lang_norm in ("vitro", "vt"):
                preferred.append(code)
            elif lang_norm in ("", "text", "txt"):
                fallback.append(code)
            else:
                fallback.append(code)
        if preferred:
            return preferred[-1]
        for candidate in reversed(fallback):
            if MODULE_LINE_RE.search(candidate):
                return candidate
        if fallback:
            return fallback[-1]

    # Fallback: raw Vitro module without Markdown fences
    m = MODULE_LINE_RE.search(cleaned)
    if m:
        return cleaned[m.start() :].strip()
    return ""


def _completion_to_text(completion: Any) -> str:
    """Normalize TRL completion inputs (string or conversational message list)."""
    if isinstance(completion, str):
        return completion
    if isinstance(completion, list):
        parts: list[str] = []
        for item in completion:
            if isinstance(item, dict):
                content = item.get("content", "")
                if isinstance(content, str):
                    parts.append(content)
            elif isinstance(item, str):
                parts.append(item)
        return "\n".join(parts)
    if isinstance(completion, dict):
        content = completion.get("content", "")
        return content if isinstance(content, str) else str(content)
    return str(completion)


def _run_json_cmd(
    cmd: list[str], timeout: float = 5.0
) -> tuple[int, dict[str, Any] | None, str]:
    """Run a vitro subcommand and parse JSON stdout safely."""
    try:
        proc = subprocess.run(
            cmd,
            capture_output=True,
            text=True,
            timeout=timeout,
        )
    except subprocess.TimeoutExpired:
        return -1, None, "timeout"
    except OSError as exc:
        return -1, None, f"os_error: {exc}"

    stdout = proc.stdout.strip()
    if not stdout:
        return proc.returncode, None, proc.stderr.strip()

    try:
        data = json.loads(stdout)
        return proc.returncode, data, proc.stderr.strip()
    except json.JSONDecodeError:
        return proc.returncode, None, stdout[:300]


def score_vitro_code(
    code: str,
    vitro_bin: str = "/content/vitro-train/bin/vitro",
    timeout: float = 5.0,
) -> dict[str, Any]:
    """Score a Vitro module via check, test, and replay in an isolated temp dir."""
    result: dict[str, Any] = {
        "reward": 0.0,
        "parsed": False,
        "check_ok": False,
        "error_count": 0,
        "warning_count": 0,
        "tests_passed": 0,
        "tests_failed": 0,
        "replay_matched": None,
        "details": "",
    }
    if not code or not code.strip():
        result["details"] = "empty_code"
        return result

    with tempfile.TemporaryDirectory(prefix="vitro_reward_") as tmpdir:
        tmp_path = Path(tmpdir)
        src_path = tmp_path / "candidate.vt"
        trace_dir = tmp_path / "traces"
        trace_dir.mkdir(parents=True, exist_ok=True)
        src_path.write_text(code, encoding="utf-8")

        _, check_data, check_err = _run_json_cmd(
            [vitro_bin, "check", "--json", str(src_path)], timeout=timeout
        )
        if check_data is None:
            result["details"] = f"check_failed:{check_err}"
            return result

        diagnostics = check_data.get("diagnostics") or []
        syntax_errors = [
            d for d in diagnostics if str(d.get("code", "")).startswith("E0")
        ]
        error_count = int(check_data.get("error_count", len(diagnostics)))
        warning_count = int(check_data.get("warning_count", 0))
        check_ok = bool(check_data.get("ok", False)) and error_count == 0
        parsed = len(syntax_errors) == 0

        result["parsed"] = parsed
        result["check_ok"] = check_ok
        result["error_count"] = error_count
        result["warning_count"] = warning_count

        score = 0.0
        if parsed:
            score += 0.2
        if check_ok:
            score += 0.3
        score -= 0.05 * warning_count

        if not check_ok:
            result["reward"] = round(max(0.0, min(1.0, score)), 4)
            result["details"] = f"check_errors:{error_count}"
            return result

        _, test_data, test_err = _run_json_cmd(
            [
                vitro_bin,
                "test",
                "--json",
                "--trace-dir",
                str(trace_dir),
                str(src_path),
            ],
            timeout=timeout,
        )
        if test_data is None:
            result["reward"] = round(max(0.0, min(1.0, score)), 4)
            result["details"] = f"test_failed:{test_err}"
            return result

        passed = int(test_data.get("passed", 0))
        failed = int(test_data.get("failed", 0))
        test_ok = bool(test_data.get("ok", False)) and passed >= 1 and failed == 0

        result["tests_passed"] = passed
        result["tests_failed"] = failed

        if test_ok:
            score += 0.4

        # Replay recorded unit test traces (property/contract_fuzz traces lack fn args in replay).
        test_results = test_data.get("results") or []
        unit_traces = [
            r.get("trace_file")
            for r in test_results
            if r.get("kind") == "unit"
            and r.get("trace_file")
            and Path(str(r.get("trace_file"))).is_file()
        ]
        if test_ok and unit_traces:
            all_matched = True
            for trace_file in unit_traces:
                _, replay_data, _ = _run_json_cmd(
                    [
                        vitro_bin,
                        "replay",
                        "--json",
                        "--source",
                        str(src_path),
                        str(trace_file),
                    ],
                    timeout=timeout,
                )
                if not replay_data or not bool(replay_data.get("matched", False)):
                    all_matched = False
                    break
            result["replay_matched"] = all_matched
            if all_matched:
                score += 0.1

        result["reward"] = round(max(0.0, min(1.0, score)), 4)
        result["details"] = "ok"
        return result


def resolve_vitro_bin(explicit: str | None = None) -> str:
    """Resolve the Vitro CLI binary path."""
    candidates = [
        explicit,
        os.environ.get("VITRO_BIN"),
        "/content/vitro-train/bin/vitro",
        "/Users/lkc/.vitro/bin/vitro",
        shutil.which("vitro"),
    ]
    for cand in candidates:
        if cand and Path(cand).is_file():
            return cand
    return explicit or "/content/vitro-train/bin/vitro"


def vitro_reward_func(
    completions: list[Any], prompts: list[Any] | None = None, **kwargs: Any
) -> list[float]:
    """TRL GRPOTrainer-compatible reward function returning a float reward per completion."""
    del prompts
    vitro_bin = resolve_vitro_bin(kwargs.get("vitro_bin"))
    timeout = float(kwargs.get("timeout", 5.0))
    rewards: list[float] = []
    for comp in completions:
        text = _completion_to_text(comp)
        code = extract_vitro_code(text)
        scored = score_vitro_code(code, vitro_bin=vitro_bin, timeout=timeout)
        rewards.append(float(scored["reward"]))
    return rewards


def _run_self_test(vitro_bin: str, sample_file: Path | None) -> int:
    """Run local deterministic self-tests against vitro CLI."""
    bin_path = resolve_vitro_bin(vitro_bin)
    if not Path(bin_path).is_file():
        print(f"ERROR: vitro binary not found: {bin_path}", file=sys.stderr)
        return 1

    repo_root = Path(__file__).resolve().parents[2]
    target_file = sample_file or (repo_root / "examples" / "ledger.vt")
    if not target_file.is_file():
        print(f"ERROR: sample file not found: {target_file}", file=sys.stderr)
        return 1

    ledger_src = target_file.read_text(encoding="utf-8")
    wrapped_completion = (
        "<think>\nDesign ledger transfer module with explicit effects and mocks.\n</think>\n"
        f"```vitro\n{ledger_src}\n```"
    )

    # 1. Valid completion via TRL wrapper
    batch_rewards = vitro_reward_func([wrapped_completion], vitro_bin=bin_path)
    full_detail = score_vitro_code(extract_vitro_code(wrapped_completion), vitro_bin=bin_path)

    # 2. Negative/partial cases
    syntax_bad = "```vitro\nmodule bad\nfn oops( -> Int { 1 }\n```"
    type_bad = "```vitro\nmodule bad\nfn oops() -> Int { \"str\" }\n```"
    warn_only = (
        "```vitro\nmodule warn_mod\n"
        "capability db { fn get() -> Int effects [db.read] }\n"
        "fn ping() -> Int effects [db.read] { 1 }\n"
        "test \"ok\" { assert(ping() == 1, \"ok\") }\n```"
    )
    fail_test = (
        "```vitro\nmodule fail_mod\n"
        "fn one() -> Int { 1 }\n"
        "test \"fails\" { assert(one() == 2, \"bad\") }\n```"
    )

    cases = {
        "target_file": full_detail,
        "syntax_bad": score_vitro_code(extract_vitro_code(syntax_bad), vitro_bin=bin_path),
        "type_bad": score_vitro_code(extract_vitro_code(type_bad), vitro_bin=bin_path),
        "warn_only": score_vitro_code(extract_vitro_code(warn_only), vitro_bin=bin_path),
        "fail_test": score_vitro_code(extract_vitro_code(fail_test), vitro_bin=bin_path),
    }

    print(
        json.dumps(
            {
                "vitro_bin": bin_path,
                "target_file": str(target_file),
                "batch_rewards": batch_rewards,
                "cases": cases,
            },
            indent=2,
            ensure_ascii=False,
        )
    )

    assert full_detail["reward"] == 1.0, f"Expected 1.0 for {target_file}, got {full_detail}"
    assert cases["syntax_bad"]["reward"] == 0.0, f"Expected 0.0 for syntax_bad: {cases['syntax_bad']}"
    assert cases["type_bad"]["reward"] == 0.2, f"Expected 0.2 for type_bad: {cases['type_bad']}"
    assert cases["warn_only"]["reward"] < 1.0, f"Expected warning penalty: {cases['warn_only']}"
    assert cases["fail_test"]["reward"] == 0.5, f"Expected 0.5 for fail_test: {cases['fail_test']}"
    return 0


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Score Vitro code with vitro check/test/replay.")
    parser.add_argument(
        "--vitro-bin",
        default="/Users/lkc/.vitro/bin/vitro",
        help="Path to the vitro CLI binary.",
    )
    parser.add_argument(
        "--file",
        type=Path,
        default=None,
        help="Optional .vt file to score (defaults to examples/ledger.vt).",
    )
    args = parser.parse_args()
    raise SystemExit(_run_self_test(args.vitro_bin, args.file))
