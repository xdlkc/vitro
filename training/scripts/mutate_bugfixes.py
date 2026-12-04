#!/usr/bin/env python3
"""Generate compiler-verified Vitro 0.0.1 bugfix and test-writing mutations."""

from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from typing import Any

DEFAULT_REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_VITRO_BIN = "/Users/lkc/.vitro/bin/vitro"

UNUSED_EFFECT_CANDIDATES = [
    "net.http",
    "fs.write",
    "db.write",
    "clock.now",
    "log.write",
    "env.read",
    "obs.trace",
    "net.tcp",
    "sys.random",
    "ffi.unsafe",
    "sys.signal",
]

V2_HOLDOUT_MODULES = (
    "codec::wal_frame",
    "auth::vault_envelope",
    "rpc::frame_router",
    "ingest::log_sanitizer",
    "worker::pool_state",
    "edge::plugin_tracer",
)

OP_MUTATIONS = [
    (" + ", " - "),
    (" - ", " + "),
    (" * ", " + "),
    (" <= ", " < "),
    (" >= ", " > "),
    (" < ", " <= "),
    (" > ", " >= "),
    (" == ", " != "),
    (" != ", " == "),
]


def is_scenario5_forbidden(text: str) -> bool:
    if "order::refund" in text or "process_refund" in text:
        return True
    if "OrderState" in text and "Refunded" in text:
        return True
    if any(mod in text for mod in V2_HOLDOUT_MODULES):
        return True
    return False


def clean_env() -> dict[str, str]:
    return {
        "PATH": "/Users/lkc/.vitro/bin:/usr/bin:/bin",
        "HOME": os.environ.get("HOME", "/tmp"),
        "LANG": "C.UTF-8",
    }


def parse_json_output(raw: str) -> dict[str, Any] | None:
    raw = raw.strip()
    if not raw:
        return None
    try:
        return json.loads(raw)
    except json.JSONDecodeError:
        start = raw.find("{")
        end = raw.rfind("}")
        if start != -1 and end > start:
            try:
                return json.loads(raw[start : end + 1])
            except json.JSONDecodeError:
                return None
        return None


def sanitize_diagnostic_json(data: dict[str, Any], tmp_path: str) -> str:
    """Replace temporary file paths and strip bulky `trace_json` blobs from JSON output."""
    cleaned = json.loads(json.dumps(data))
    if isinstance(cleaned, dict) and isinstance(cleaned.get("results"), list):
        for res in cleaned["results"]:
            if isinstance(res, dict) and "trace_json" in res:
                res["trace_json"] = None
    text = json.dumps(cleaned, ensure_ascii=False, indent=2)
    text = text.replace(tmp_path, "main.vt")
    text = text.replace(os.path.basename(tmp_path), "main.vt")
    return text


def run_check_and_test(
    vitro_bin: str,
    code: str,
    run_test: bool = False,
) -> tuple[int, dict[str, Any] | None, str, int, dict[str, Any] | None, str]:
    """Run `vitro check --json` (and optionally `vitro test --json`) on `code`."""
    with tempfile.TemporaryDirectory(prefix="vitro_mut_") as tmpdir:
        vt_path = Path(tmpdir) / "main.vt"
        vt_path.write_text(code, encoding="utf-8")
        try:
            chk = subprocess.run(
                [vitro_bin, "check", "--json", str(vt_path)],
                cwd=tmpdir,
                env=clean_env(),
                capture_output=True,
                text=True,
                timeout=10,
            )
        except subprocess.TimeoutExpired:
            return -1, None, "timeout", -1, None, "timeout"
        chk_json = parse_json_output(chk.stdout)
        chk_str = sanitize_diagnostic_json(chk_json, str(vt_path)) if chk_json else chk.stdout.strip()

        if not run_test:
            return chk.returncode, chk_json, chk_str, 0, None, ""

        try:
            tst = subprocess.run(
                [vitro_bin, "test", "--json", str(vt_path)],
                cwd=tmpdir,
                env=clean_env(),
                capture_output=True,
                text=True,
                timeout=8,
            )
        except subprocess.TimeoutExpired:
            return chk.returncode, chk_json, chk_str, -1, None, "timeout"
        tst_json = parse_json_output(tst.stdout)
        tst_str = sanitize_diagnostic_json(tst_json, str(vt_path)) if tst_json else tst.stdout.strip()
        return chk.returncode, chk_json, chk_str, tst.returncode, tst_json, tst_str


def find_matching_brace(text: str, open_idx: int) -> int:
    """Return index of matching `}` for `{` at `open_idx`, skipping strings/comments."""
    n = len(text)
    depth = 0
    i = open_idx
    while i < n:
        ch = text[i]
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            nl = text.find("\n", i + 2)
            i = n if nl == -1 else nl + 1
            continue
        if ch == '"':
            i += 1
            while i < n:
                if text[i] == "\\":
                    i += 2
                    continue
                if text[i] == '"':
                    i += 1
                    break
                i += 1
            continue
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return -1


def find_top_level_blocks(code: str, keyword: str) -> list[tuple[int, int]]:
    """Find (start, end_inclusive) byte ranges of top-level blocks like `test "..." { ... }`."""
    spans: list[tuple[int, int]] = []
    if keyword == "test":
        pat = re.compile(r'^[ \t]*test\s+"[^"]*"\s*\{', re.M)
    elif keyword == "capability":
        pat = re.compile(r'^[ \t]*capability\s+[A-Za-z0-9_]+\s*\{', re.M)
    elif keyword == "mock":
        pat = re.compile(r'^[ \t]*mock\s+[A-Za-z0-9_]+\s*\{', re.M)
    else:
        return spans

    for m in pat.finditer(code):
        brace_idx = code.find("{", m.start())
        if brace_idx == -1:
            continue
        end_idx = find_matching_brace(code, brace_idx)
        if end_idx != -1:
            spans.append((m.start(), end_idx + 1))
    return spans


def inside_any_span(idx: int, spans: list[tuple[int, int]]) -> bool:
    return any(s <= idx < e for s, e in spans)


def find_fn_body_spans(code: str) -> list[tuple[int, int, str]]:
    """Find `(body_start, body_end, fn_name)` for top-level `fn` definitions."""
    cap_spans = find_top_level_blocks(code, "capability")
    mock_spans = find_top_level_blocks(code, "mock")
    test_spans = find_top_level_blocks(code, "test")
    excluded = cap_spans + mock_spans + test_spans

    results: list[tuple[int, int, str]] = []
    fn_pat = re.compile(r"^[ \t]*(?:pub\s+)?(?:async\s+)?fn\s+([A-Za-z0-9_]+)", re.M)
    for m in fn_pat.finditer(code):
        if inside_any_span(m.start(), excluded):
            continue
        fn_name = m.group(1)
        # Find opening `{` of the function body (not `{` inside ensures/requires match blocks if any;
        # actually find first `{` after `)` and after `effects`/`requires`/`ensures`, wait: contracts can have `{` in match!).
        # Walk forward tracking parens/brackets; after `-> RetType` + optional clauses, body `{` opens at line or after `)` / type.
        # Practical reliable scan: find `{` where preceding non-whitespace is NOT `=>` and we aren't inside `match ... {`.
        pos = m.end()
        # Skip parameter list (...)
        paren_start = code.find("(", pos)
        if paren_start == -1:
            continue
        depth = 0
        i = paren_start
        while i < len(code):
            if code[i] == "(":
                depth += 1
            elif code[i] == ")":
                depth -= 1
                if depth == 0:
                    i += 1
                    break
            i += 1
        # Scan until top-level `{` that is not part of `match ... {`
        body_open = -1
        while i < len(code):
            if code[i] == "{":
                # Check if `match` precedes `{` on the same clause
                prefix = code[max(pos, i - 40) : i]
                if re.search(r"\bmatch\b[^;\n]*$", prefix):
                    end_m = find_matching_brace(code, i)
                    if end_m == -1:
                        break
                    i = end_m + 1
                    continue
                body_open = i
                break
            i += 1
        if body_open != -1:
            body_end = find_matching_brace(code, body_open)
            if body_end != -1:
                results.append((body_open, body_end + 1, fn_name))
    return results


def mutate_e2001_remove_effect(vitro_bin: str, code: str) -> dict[str, Any] | None:
    """Mutation 1: Remove an effect from `effects [...]` -> confirm E2001."""
    cap_spans = find_top_level_blocks(code, "capability")
    for m in re.finditer(r"effects\s*\[([^\]]+)\]", code):
        if inside_any_span(m.start(), cap_spans):
            continue
        effs = [e.strip() for e in m.group(1).split(",") if e.strip()]
        if not effs:
            continue
        for idx, removed in enumerate(effs):
            remaining = [e for j, e in enumerate(effs) if j != idx]
            if remaining:
                repl = f"effects [{', '.join(remaining)}]"
                buggy = code[: m.start()] + repl + code[m.end() :]
            else:
                # Remove the entire `effects [...]` clause cleanly
                start = m.start()
                while start > 0 and code[start - 1] in (" ", "\t"):
                    start -= 1
                buggy = code[:start] + code[m.end() :]
            if buggy == code:
                continue
            rc, chk_json, chk_str, _, _, _ = run_check_and_test(vitro_bin, buggy)
            if rc != 0 and chk_json:
                codes = [d.get("code") for d in chk_json.get("diagnostics", [])]
                if "E2001" in codes:
                    diag = next(d for d in chk_json["diagnostics"] if d.get("code") == "E2001")
                    return {
                        "mutation_type": "E2001_missing_effect",
                        "diagnostic_code": "E2001",
                        "buggy_code": buggy,
                        "diagnostic_json": chk_str,
                        "reasoning": (
                            f"The compiler reports `E2001` ({diag.get('message', 'undeclared effect')}). "
                            f"A function invokes an effectful operation requiring `{removed}`, which is missing "
                            f"from its `effects [...]` clause. Adding `{removed}` back to the function's `effects` list resolves `E2001`."
                        ),
                    }
    return None


def mutate_e2002_drop_match_arm(vitro_bin: str, code: str) -> dict[str, Any] | None:
    """Mutation 2: Drop a `match` arm -> confirm E2002."""
    for m in re.finditer(r"\bmatch\b[^{;\n]+\{", code):
        open_brace = code.find("{", m.start())
        close_brace = find_matching_brace(code, open_brace)
        if close_brace == -1:
            continue
        inner = code[open_brace + 1 : close_brace]
        # Split top-level arms inside `inner` by scanning brace/paren depth and `=>`
        arms: list[tuple[int, int]] = []
        i = 0
        n = len(inner)
        depth = 0
        arm_start = 0
        while i < n:
            ch = inner[i]
            if ch == '"':
                i += 1
                while i < n:
                    if inner[i] == "\\":
                        i += 2
                        continue
                    if inner[i] == '"':
                        i += 1
                        break
                    i += 1
                continue
            if ch in "{([":
                depth += 1
            elif ch in "})]":
                depth = max(0, depth - 1)
            elif depth == 0 and ch == ",":
                arm_end = i + 1
                if inner[arm_start:arm_end].strip():
                    arms.append((arm_start, arm_end))
                arm_start = arm_end
            i += 1
        if inner[arm_start:].strip():
            arms.append((arm_start, n))

        if len(arms) < 2:
            continue

        # Try dropping from last arm backwards
        for s_off, e_off in reversed(arms):
            dropped_arm = inner[s_off:e_off].strip()
            new_inner = inner[:s_off] + inner[e_off:]
            buggy = code[: open_brace + 1] + new_inner + code[close_brace:]
            if buggy == code:
                continue
            rc, chk_json, chk_str, _, _, _ = run_check_and_test(vitro_bin, buggy)
            if rc != 0 and chk_json:
                codes = [d.get("code") for d in chk_json.get("diagnostics", [])]
                if "E2002" in codes:
                    diag = next(d for d in chk_json["diagnostics"] if d.get("code") == "E2002")
                    return {
                        "mutation_type": "E2002_non_exhaustive_match",
                        "diagnostic_code": "E2002",
                        "buggy_code": buggy,
                        "diagnostic_json": chk_str,
                        "reasoning": (
                            f"`vitro check` reports `E2002`: {diag.get('message', 'non-exhaustive match')}. "
                            f"The `match` expression omits a branch (`{dropped_arm.splitlines()[0].strip()}`). "
                            f"Restoring the missing match arm makes the `match` exhaustive."
                        ),
                    }
    return None


def mutate_e2004_remove_mut(vitro_bin: str, code: str) -> dict[str, Any] | None:
    """Mutation 3: Change `let mut ` -> `let ` -> confirm E2004."""
    for m in re.finditer(r"\blet\s+mut\s+([A-Za-z_][A-Za-z0-9_]*)", code):
        var_name = m.group(1)
        buggy = code[: m.start()] + f"let {var_name}" + code[m.end() :]
        rc, chk_json, chk_str, _, _, _ = run_check_and_test(vitro_bin, buggy)
        if rc != 0 and chk_json:
            codes = [d.get("code") for d in chk_json.get("diagnostics", [])]
            if "E2004" in codes:
                diag = next(d for d in chk_json["diagnostics"] if d.get("code") == "E2004")
                return {
                    "mutation_type": "E2004_immutable_reassign",
                    "diagnostic_code": "E2004",
                    "buggy_code": buggy,
                    "diagnostic_json": chk_str,
                    "reasoning": (
                        f"The compiler emits `E2004`: {diag.get('message', 'cannot assign to immutable variable')}. "
                        f"Variable `{var_name}` is reassigned later in the block, so its binding must be declared with `let mut {var_name}`."
                    ),
                }
    return None


def mutate_e1001_strip_enum_qual(vitro_bin: str, code: str) -> dict[str, Any] | None:
    """Mutation 4: Strip `Enum::` qualifier -> confirm E1001."""
    enums = set(re.findall(r"^\s*(?:pub\s+)?enum\s+([A-Za-z_][A-Za-z0-9_]*)", code, re.M))
    if not enums:
        return None
    for m in re.finditer(r"\b([A-Z][A-Za-z0-9_]*)::([A-Z][A-Za-z0-9_]*)\b", code):
        enum_name, variant = m.group(1), m.group(2)
        if enum_name not in enums:
            continue
        buggy = code[: m.start()] + variant + code[m.end() :]
        rc, chk_json, chk_str, _, _, _ = run_check_and_test(vitro_bin, buggy)
        if rc != 0 and chk_json:
            codes = [d.get("code") for d in chk_json.get("diagnostics", [])]
            if "E1001" in codes:
                diag = next(d for d in chk_json["diagnostics"] if d.get("code") == "E1001")
                return {
                    "mutation_type": "E1001_unqualified_variant",
                    "diagnostic_code": "E1001",
                    "buggy_code": buggy,
                    "diagnostic_json": chk_str,
                    "reasoning": (
                        f"`vitro check` reports `E1001` ({diag.get('message', 'unknown symbol')}). "
                        f"Vitro 0.0.1 requires enum variants to be explicitly qualified. Replacing bare `{variant}` "
                        f"with `{enum_name}::{variant}` fixes the unresolved symbol and restores exhaustiveness."
                    ),
                }
    return None


def mutate_w3001_unused_effect(vitro_bin: str, code: str) -> dict[str, Any] | None:
    """Mutation 5: Add an unused effect to `effects [...]` -> confirm W3001."""
    cap_spans = find_top_level_blocks(code, "capability")

    # Prefer appending to an existing `effects [...]` clause on a fn
    for m in re.finditer(r"effects\s*\[([^\]]*)\]", code):
        if inside_any_span(m.start(), cap_spans):
            continue
        existing = [e.strip() for e in m.group(1).split(",") if e.strip()]
        for cand in UNUSED_EFFECT_CANDIDATES:
            if cand in existing or cand in code:
                continue
            new_effs = existing + [cand]
            buggy = code[: m.start()] + f"effects [{', '.join(new_effs)}]" + code[m.end() :]
            rc, chk_json, chk_str, _, _, _ = run_check_and_test(vitro_bin, buggy)
            if chk_json and chk_json.get("error_count", 0) == 0 and chk_json.get("warning_count", 0) >= 1:
                codes = [d.get("code") for d in chk_json.get("diagnostics", [])]
                if "W3001" in codes:
                    diag = next(d for d in chk_json["diagnostics"] if d.get("code") == "W3001")
                    return {
                        "mutation_type": "W3001_unused_effect",
                        "diagnostic_code": "W3001",
                        "buggy_code": buggy,
                        "diagnostic_json": chk_str,
                        "reasoning": (
                            f"`vitro check` reports warning `W3001`: {diag.get('message', 'unused effect')}. "
                            f"The effect `{cand}` is declared in `effects [...]` but never exercised in the function body. "
                            f"Removing `{cand}` eliminates the `W3001` warning."
                        ),
                    }

    # Otherwise insert `effects [net.http]` on a pure function header
    test_spans = find_top_level_blocks(code, "test")
    mock_spans = find_top_level_blocks(code, "mock")
    excluded = cap_spans + test_spans + mock_spans
    for m in re.finditer(
        r"^([ \t]*(?:pub\s+)?(?:async\s+)?fn\s+[A-Za-z0-9_]+(?:<[^>]+>)?\s*\([^)]*\)\s*->\s*[^\n{]+?)([ \t]*(?:\brequires\b|\bensures\b|\{))",
        code,
        re.M,
    ):
        if inside_any_span(m.start(), excluded):
            continue
        if "effects" in m.group(1):
            continue
        cand = next((c for c in UNUSED_EFFECT_CANDIDATES if c not in code), "net.http")
        buggy = code[: m.end(1)] + f" effects [{cand}]" + code[m.start(2) :]
        rc, chk_json, chk_str, _, _, _ = run_check_and_test(vitro_bin, buggy)
        if chk_json and chk_json.get("error_count", 0) == 0 and chk_json.get("warning_count", 0) >= 1:
            codes = [d.get("code") for d in chk_json.get("diagnostics", [])]
            if "W3001" in codes:
                diag = next(d for d in chk_json["diagnostics"] if d.get("code") == "W3001")
                return {
                    "mutation_type": "W3001_unused_effect",
                    "diagnostic_code": "W3001",
                    "buggy_code": buggy,
                    "diagnostic_json": chk_str,
                    "reasoning": (
                        f"`vitro check` reports warning `W3001`: {diag.get('message', 'unused effect')}. "
                        f"The pure function unnecessarily declares `effects [{cand}]`. Removing the unused `effects` clause clears `W3001`."
                    ),
                }
    return None


def mutate_test_failure_operator(
    vitro_bin: str,
    code: str,
    tests_count: int,
) -> dict[str, Any] | None:
    """Mutation 6: Mutate arithmetic/comparison operator inside a fn -> confirm `vitro test --json` fails."""
    if tests_count <= 0:
        return None
    fn_spans = find_fn_body_spans(code)
    for body_start, body_end, fn_name in fn_spans:
        body = code[body_start:body_end]
        for old_op, new_op in OP_MUTATIONS:
            start_pos = 0
            while True:
                idx = body.find(old_op, start_pos)
                if idx == -1:
                    break
                start_pos = idx + len(old_op)
                # Avoid mutating `->` or `=>`
                if old_op == " > " and idx > 0 and body[idx - 1] in ("-", "="):
                    continue
                # Avoid mutating inside string literal (rough check: odd quote count before idx on same line)
                line_start = body.rfind("\n", 0, idx) + 1
                if body[line_start:idx].count('"') % 2 == 1:
                    continue
                mut_body = body[:idx] + new_op + body[idx + len(old_op) :]
                buggy = code[:body_start] + mut_body + code[body_end:]
                if buggy == code:
                    continue
                rc_chk, chk_json, _, rc_tst, tst_json, tst_str = run_check_and_test(
                    vitro_bin, buggy, run_test=True
                )
                if (
                    rc_chk == 0
                    and chk_json
                    and chk_json.get("ok")
                    and tst_json
                    and not tst_json.get("ok")
                    and tst_json.get("failed", 0) >= 1
                    and len(tst_str) <= 12000
                ):
                    failing = [
                        r.get("name")
                        for r in tst_json.get("results", [])
                        if not r.get("passed", True)
                    ]
                    fail_summary = ", ".join(f"`{n}`" for n in failing[:3]) or "unit/contract tests"
                    return {
                        "mutation_type": "test_failure_operator",
                        "diagnostic_code": "TEST_FAIL",
                        "buggy_code": buggy,
                        "diagnostic_json": tst_str,
                        "reasoning": (
                            f"`vitro check` passes statically, but `vitro test --json` fails on {fail_summary}. "
                            f"Inspecting `{fn_name}` shows the operator `{new_op.strip()}` produces incorrect behavior/contract violation; "
                            f"restoring `{old_op.strip()}` fixes the logic so all tests pass."
                        ),
                    }
    return None


def mutate_strip_tests(
    vitro_bin: str,
    code: str,
    tests_count: int,
) -> dict[str, Any] | None:
    """Mutation 7: Strip `test "..." { ... }` blocks -> prompt to write unit/mock tests."""
    if tests_count <= 0:
        return None
    test_spans = find_top_level_blocks(code, "test")
    if not test_spans:
        return None

    parts: list[str] = []
    last = 0
    for s, e in sorted(test_spans):
        parts.append(code[last:s])
        last = e
    parts.append(code[last:])
    stripped = "".join(parts).strip() + "\n"
    if stripped == code.strip() + "\n":
        return None

    rc, chk_json, _, _, _, _ = run_check_and_test(vitro_bin, stripped)
    if rc != 0 or not chk_json or not chk_json.get("ok"):
        return None

    test_names = re.findall(r'^\s*test\s+"([^"]+)"', code, re.M)
    has_mocks = "mock " in code
    return {
        "mutation_type": "write_tests",
        "diagnostic_code": "TESTS",
        "buggy_code": stripped,
        "diagnostic_json": "",
        "reasoning": (
            f"The module defines production types and functions without test coverage. "
            f"I will add {len(test_names)} deterministic `test` block(s) "
            f"{'along with capability `mock` blocks ' if has_mocks else ''}"
            f"to verify the core paths and contracts via `vitro test`."
        ),
    }


def _apply_remove_effect_once(code: str) -> tuple[str, str] | None:
    """Return `(mutated_code, removed_effect)` for the first removable effect clause."""
    cap_spans = find_top_level_blocks(code, "capability")
    for m in re.finditer(r"effects\s*\[([^\]]+)\]", code):
        if inside_any_span(m.start(), cap_spans):
            continue
        effs = [e.strip() for e in m.group(1).split(",") if e.strip()]
        if not effs:
            continue
        removed = effs[0]
        remaining = effs[1:]
        if remaining:
            buggy = code[: m.start()] + f"effects [{', '.join(remaining)}]" + code[m.end() :]
        else:
            start = m.start()
            while start > 0 and code[start - 1] in (" ", "\t"):
                start -= 1
            buggy = code[:start] + code[m.end() :]
        if buggy != code:
            return buggy, removed
    return None


def _apply_drop_match_arm_once(code: str) -> str | None:
    """Return `mutated_code` with the last match arm dropped on the first eligible match."""
    for m in re.finditer(r"\bmatch\b[^{;\n]+\{", code):
        open_brace = code.find("{", m.start())
        close_brace = find_matching_brace(code, open_brace)
        if close_brace == -1:
            continue
        inner = code[open_brace + 1 : close_brace]
        arms: list[tuple[int, int]] = []
        i = 0
        n = len(inner)
        depth = 0
        arm_start = 0
        while i < n:
            ch = inner[i]
            if ch == '"':
                i += 1
                while i < n:
                    if inner[i] == "\\":
                        i += 2
                        continue
                    if inner[i] == '"':
                        i += 1
                        break
                    i += 1
                continue
            if ch in "{([":
                depth += 1
            elif ch in "})]":
                depth = max(0, depth - 1)
            elif depth == 0 and ch == ",":
                arm_end = i + 1
                if inner[arm_start:arm_end].strip():
                    arms.append((arm_start, arm_end))
                arm_start = arm_end
            i += 1
        if inner[arm_start:].strip():
            arms.append((arm_start, n))
        if len(arms) < 2:
            continue
        s_off, e_off = arms[-1]
        new_inner = inner[:s_off] + inner[e_off:]
        buggy = code[: open_brace + 1] + new_inner + code[close_brace:]
        if buggy != code:
            return buggy
    return None


def mutate_multi_diagnostic(vitro_bin: str, code: str) -> dict[str, Any] | None:
    """Mutation 8: Combine two distinct compiler diagnostics (E2001+E2002 or E2001+E2004)."""
    eff_res = _apply_remove_effect_once(code)
    if eff_res is None:
        return None
    step1_code, removed_eff = eff_res

    candidates: list[tuple[str, str, str]] = []
    match_mut = _apply_drop_match_arm_once(step1_code)
    if match_mut is not None:
        candidates.append((match_mut, "E2001", "E2002"))

    mut_match = re.search(r"\blet\s+mut\s+([A-Za-z_][A-Za-z0-9_]*)", step1_code)
    if mut_match is not None:
        var_name = mut_match.group(1)
        mut_buggy = step1_code[: mut_match.start()] + f"let {var_name}" + step1_code[mut_match.end() :]
        candidates.append((mut_buggy, "E2001", "E2004"))

    for buggy, code_a, code_b in candidates:
        rc, chk_json, chk_str, _, _, _ = run_check_and_test(vitro_bin, buggy)
        if rc == 0 or not chk_json:
            continue
        diag_codes = {d.get("code") for d in chk_json.get("diagnostics", [])}
        if int(chk_json.get("error_count", 0)) >= 2 and code_a in diag_codes and code_b in diag_codes:
            fix_b = (
                "restore the missing `match` arm so pattern matching is exhaustive"
                if code_b == "E2002"
                else "restore `let mut` on the reassigned local binding"
            )
            return {
                "mutation_type": "multi_diagnostic",
                "diagnostic_code": "MULTI",
                "buggy_code": buggy,
                "diagnostic_json": chk_str,
                "reasoning": (
                    f"`vitro check --json` reports multiple simultaneous errors (`{code_a}` and `{code_b}`). "
                    f"First restore the omitted `{removed_eff}` effect in `effects [...]` to resolve `{code_a}`, "
                    f"and second {fix_b} to clear `{code_b}`."
                ),
            }
    return None


def process_seed(seed: dict[str, Any], vitro_bin: str) -> list[dict[str, Any]]:
    """Run all 8 deterministic mutation operators on one verified seed module."""
    code = seed["code"]
    if is_scenario5_forbidden(code):
        return []

    tests_count = int(seed.get("tests_count", 0))
    seed_id = seed["id"]
    origin = seed.get("source_origin", seed.get("category", "seed"))

    mutations: list[dict[str, Any]] = []
    mutators = [
        lambda: mutate_e2001_remove_effect(vitro_bin, code),
        lambda: mutate_e2002_drop_match_arm(vitro_bin, code),
        lambda: mutate_e2004_remove_mut(vitro_bin, code),
        lambda: mutate_e1001_strip_enum_qual(vitro_bin, code),
        lambda: mutate_w3001_unused_effect(vitro_bin, code),
        lambda: mutate_test_failure_operator(vitro_bin, code, tests_count),
        lambda: mutate_strip_tests(vitro_bin, code, tests_count),
        lambda: mutate_multi_diagnostic(vitro_bin, code),
    ]

    for fn in mutators:
        res = fn()
        if res is None:
            continue
        if is_scenario5_forbidden(res["buggy_code"]) or is_scenario5_forbidden(res["diagnostic_json"]):
            continue

        mtype = res["mutation_type"]
        if mtype == "write_tests":
            prompt = (
                "Write unit/mock tests for this Vitro 0.0.1 module so `vitro check` and `vitro test` pass:\n\n"
                f"```vitro\n{res['buggy_code'].strip()}\n```"
            )
        elif mtype == "test_failure_operator":
            prompt = (
                "Fix the failing test(s) in this Vitro 0.0.1 module without weakening assertions. "
                "Here is the buggy module and the `vitro test --json` failure output:\n\n"
                f"```vitro\n{res['buggy_code'].strip()}\n```\n\n"
                f"```json\n{res['diagnostic_json']}\n```"
            )
        else:
            prompt = (
                f"Fix the `{res['diagnostic_code']}` diagnostic reported by `vitro check --json` in this Vitro 0.0.1 module:\n\n"
                f"```vitro\n{res['buggy_code'].strip()}\n```\n\n"
                f"```json\n{res['diagnostic_json']}\n```"
            )

        mutations.append(
            {
                "seed_id": seed_id,
                "source_origin": origin,
                "mutation_type": mtype,
                "diagnostic_code": res["diagnostic_code"],
                "prompt": prompt,
                "reasoning": res["reasoning"],
                "buggy_code": res["buggy_code"],
                "diagnostic_json": res["diagnostic_json"],
                "fixed_code": code,
            }
        )
    return mutations


def load_jsonl(path: Path) -> list[dict[str, Any]]:
    if not path.exists():
        return []
    items: list[dict[str, Any]] = []
    for line in path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line:
            items.append(json.loads(line))
    return items


def main() -> int:
    parser = argparse.ArgumentParser(description="Generate compiler-verified Vitro bugfix mutations.")
    parser.add_argument("--vitro-bin", default=DEFAULT_VITRO_BIN)
    parser.add_argument(
        "--data-dir",
        type=Path,
        default=DEFAULT_REPO_ROOT / "training" / "data",
    )
    parser.add_argument("--workers", type=int, default=8)
    args = parser.parse_args()

    data_dir = args.data_dir.resolve()
    seeds = load_jsonl(data_dir / "seeds_verified.jsonl")
    synth = load_jsonl(data_dir / "synthesized_verified.jsonl")

    # Normalize synthesized records if schema uses `tests_passed` instead of `tests_count`
    inputs: list[dict[str, Any]] = []
    for s in seeds:
        inputs.append(s)
    for s in synth:
        rec = dict(s)
        if "tests_count" not in rec:
            rec["tests_count"] = int(rec.get("tests_passed", 0))
        if "source_origin" not in rec:
            rec["source_origin"] = f"synthesized/{rec.get('category', 'unknown')}"
        inputs.append(rec)

    all_mutations: list[dict[str, Any]] = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=args.workers) as pool:
        for batch in pool.map(lambda item: process_seed(item, args.vitro_bin), inputs):
            all_mutations.extend(batch)

    counts_by_type: dict[str, int] = {}
    out_path = data_dir / "mutations_verified.jsonl"
    with out_path.open("w", encoding="utf-8") as f:
        for idx, mut in enumerate(all_mutations):
            mut["id"] = f"mut_{idx:05d}"
            mtype = mut["mutation_type"]
            counts_by_type[mtype] = counts_by_type.get(mtype, 0) + 1
            f.write(json.dumps(mut, ensure_ascii=False) + "\n")

    summary = {
        "input_modules": len(inputs),
        "repo_seeds": len(seeds),
        "synthesized_seeds": len(synth),
        "total_mutations": len(all_mutations),
        "breakdown": dict(sorted(counts_by_type.items())),
        "out_path": str(out_path),
    }
    print(json.dumps(summary, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
