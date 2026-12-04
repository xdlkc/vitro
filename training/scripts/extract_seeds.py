#!/usr/bin/env python3
"""Extract, format, and compiler-verify Vitro 0.0.1 seed modules from the repository."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

DEFAULT_REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_VITRO_BIN = "/Users/lkc/.vitro/bin/vitro"
LOOM_HUB_URL = "http://127.0.0.1:4319/v1/chat/completions"

RUST_SEED_FILES = [
    "crates/vitro-check/tests/checker_tests.rs",
    "crates/vitro-vm/tests/integration_tests.rs",
    "crates/vitro-cli/tests/cli_tests.rs",
    "crates/vitro-edit/src/lib.rs",
    "crates/vitro-codegen/src/lib.rs",
]

PROMPT_TEMPLATES_WITH_TESTS = [
    (
        "Write a complete, self-contained Vitro 0.0.1 module `{module}`{domain_phrase}. "
        "{details_phrase} Include explicit `effects [...]` clauses, `mock` capability blocks "
        "where external capabilities are needed, and unit tests (`test \"...\"`) verifying the behavior."
    ),
    (
        "Implement the Vitro 0.0.1 module `{module}`{domain_phrase}. "
        "{details_phrase} Ensure exhaustive `match` handling, value semantics, explicit capability "
        "declarations/effects, and passing `test` blocks."
    ),
    (
        "Author a clean Vitro 0.0.1 single-file program for `{module}`{domain_phrase}. "
        "{details_phrase} Make sure `vitro check` passes with zero errors or warnings and all tests pass."
    ),
    (
        "Design a Vitro 0.0.1 module named `{module}`{domain_phrase}. "
        "{details_phrase} Provide deterministic mocks and unit tests covering the core paths."
    ),
]

PROMPT_TEMPLATES_NO_TESTS = [
    (
        "Write a clean, type-checked Vitro 0.0.1 module `{module}`{domain_phrase}. "
        "{details_phrase} Include explicit `effects [...]` clauses where side effects occur and ensure `vitro check` passes with zero diagnostics."
    ),
    (
        "Implement the Vitro 0.0.1 module `{module}`{domain_phrase}. "
        "{details_phrase} Ensure exhaustive `match` handling, value semantics, and zero compiler errors or warnings."
    ),
    (
        "Author a standalone Vitro 0.0.1 module for `{module}`{domain_phrase}. "
        "{details_phrase} Make sure all types, contracts, and effect annotations pass `vitro check`."
    ),
]


V2_HOLDOUT_MODULES = (
    "codec::wal_frame",
    "auth::vault_envelope",
    "rpc::frame_router",
    "ingest::log_sanitizer",
    "worker::pool_state",
    "edge::plugin_tracer",
)


def is_scenario5_forbidden(text: str) -> bool:
    """Block Scenario 5 and V2 evaluation holdout patterns."""
    if "order::refund" in text or "process_refund" in text:
        return True
    if "OrderState" in text and "Refunded" in text:
        return True
    if any(mod in text for mod in V2_HOLDOUT_MODULES):
        return True
    return False


def normalize_hash(code: str) -> str:
    """Compute a normalized SHA-256 hash for deduplication."""
    normalized = "\n".join(line.rstrip() for line in code.strip().splitlines())
    return hashlib.sha256(normalized.encode("utf-8")).hexdigest()


def clean_env() -> dict[str, str]:
    """Minimal deterministic environment for invoking vitro."""
    return {
        "PATH": "/Users/lkc/.vitro/bin:/usr/bin:/bin",
        "HOME": os.environ.get("HOME", "/tmp"),
        "LANG": "C.UTF-8",
    }


def run_vitro(
    vitro_bin: str,
    args: list[str],
    cwd: str,
    timeout: int = 10,
) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        [vitro_bin, *args],
        cwd=cwd,
        env=clean_env(),
        capture_output=True,
        text=True,
        timeout=timeout,
    )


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


def validate_and_format_module(
    vitro_bin: str,
    source: str,
    require_zero_warnings: bool = True,
) -> tuple[bool, str, int]:
    """Format with `vitro fmt`, then verify `vitro check --json` and `vitro test --json`."""
    if is_scenario5_forbidden(source):
        return False, "", 0

    with tempfile.TemporaryDirectory(prefix="vitro_seed_") as tmpdir:
        vt_path = Path(tmpdir) / "seed.vt"
        vt_path.write_text(source.strip() + "\n", encoding="utf-8")

        try:
            fmt_res = run_vitro(vitro_bin, ["fmt", str(vt_path)], cwd=tmpdir, timeout=15)
            if fmt_res.returncode != 0:
                return False, "", 0

            formatted = vt_path.read_text(encoding="utf-8").strip() + "\n"
            if is_scenario5_forbidden(formatted):
                return False, "", 0

            chk_res = run_vitro(vitro_bin, ["check", "--json", str(vt_path)], cwd=tmpdir, timeout=15)
            chk_json = parse_json_output(chk_res.stdout)
            if chk_res.returncode != 0 or not chk_json or not chk_json.get("ok"):
                return False, "", 0
            if chk_json.get("error_count", 0) != 0:
                return False, "", 0
            if require_zero_warnings and chk_json.get("warning_count", 0) != 0:
                return False, "", 0

            tst_res = run_vitro(vitro_bin, ["test", "--json", str(vt_path)], cwd=tmpdir, timeout=15)
            tst_json = parse_json_output(tst_res.stdout)
            if tst_res.returncode != 0 or not tst_json or not tst_json.get("ok"):
                return False, "", 0
            if tst_json.get("failed", 0) != 0:
                return False, "", 0

            tests_count = int(tst_json.get("total", 0))
            return True, formatted, tests_count
        except (subprocess.TimeoutExpired, OSError):
            return False, "", 0


def extract_rust_string_literals(text: str) -> list[str]:
    """Lex Rust source to extract raw and regular string literals cleanly."""
    results: list[str] = []
    n = len(text)
    i = 0
    while i < n:
        ch = text[i]

        # Line comment
        if ch == "/" and i + 1 < n and text[i + 1] == "/":
            nl = text.find("\n", i + 2)
            i = n if nl == -1 else nl + 1
            continue

        # Block comment (supports nesting in Rust)
        if ch == "/" and i + 1 < n and text[i + 1] == "*":
            depth = 1
            i += 2
            while i < n and depth > 0:
                if text[i] == "/" and i + 1 < n and text[i + 1] == "*":
                    depth += 1
                    i += 2
                elif text[i] == "*" and i + 1 < n and text[i + 1] == "/":
                    depth -= 1
                    i += 2
                else:
                    i += 1
            continue

        # Raw string r#"..."# or br#"..."#
        if ch == "r" and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            j = i + 1
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if j < n and text[j] == '"':
                start = j + 1
                end_pat = '"' + ("#" * hashes)
                end = text.find(end_pat, start)
                if end != -1:
                    results.append(text[start:end])
                    i = end + len(end_pat)
                    continue

        # Char literal or lifetime `'a` / `'\''` / `'"'`
        if ch == "'":
            if i + 2 < n and text[i + 1] == "\\":
                # Escaped char literal like '\'' or '\n' or '\x7f'
                end_q = text.find("'", i + 3)
                if end_q != -1 and end_q - i <= 8:
                    i = end_q + 1
                    continue
            elif i + 2 < n and text[i + 2] == "'":
                i += 3
                continue
            i += 1
            continue

        # Regular string literal
        if ch == '"':
            j = i + 1
            buf: list[str] = []
            closed = False
            while j < n:
                c = text[j]
                if c == "\\":
                    if j + 1 < n:
                        nxt = text[j + 1]
                        if nxt == "n":
                            buf.append("\n")
                        elif nxt == "t":
                            buf.append("\t")
                        elif nxt == "r":
                            buf.append("\r")
                        elif nxt == '"':
                            buf.append('"')
                        elif nxt == "\\":
                            buf.append("\\")
                        else:
                            buf.append(nxt)
                        j += 2
                        continue
                if c == '"':
                    closed = True
                    break
                buf.append(c)
                j += 1
            if closed:
                results.append("".join(buf))
                i = j + 1
                continue

        i += 1
    return results


def parse_module_metadata(code: str) -> dict[str, Any]:
    """Extract structural signals from formatted Vitro code for prompt synthesis."""
    mod_match = re.search(r"^\s*module\s+([A-Za-z0-9_:]+)", code, re.M)
    module_name = mod_match.group(1) if mod_match else "app::module"

    structs = re.findall(r"^\s*(?:pub\s+)?struct\s+([A-Za-z0-9_]+)", code, re.M)
    enums = re.findall(r"^\s*(?:pub\s+)?enum\s+([A-Za-z0-9_]+)", code, re.M)
    traits = re.findall(r"^\s*(?:pub\s+)?trait\s+([A-Za-z0-9_]+)", code, re.M)
    types = re.findall(r"^\s*(?:pub\s+)?type\s+([A-Za-z0-9_]+)", code, re.M)
    caps = re.findall(r"^\s*capability\s+([A-Za-z0-9_]+)", code, re.M)
    mocks = re.findall(r"^\s*mock\s+([A-Za-z0-9_]+)", code, re.M)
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
    has_contracts = bool(re.search(r"\b(?:requires|ensures)\b", code))
    has_async = bool(re.search(r"\basync\s+fn\b|\.await\b|\basync_io\b", code))
    has_concurrency = bool(re.search(r"\btask\.(?:spawn|parallel_map)\b|Channel::new", code))
    has_dyn = bool(re.search(r"\bdyn\s+[A-Za-z0-9_]+", code))

    return {
        "module_name": module_name,
        "structs": structs[:6],
        "enums": enums[:6],
        "traits": traits[:4],
        "types": types[:6],
        "capabilities": caps[:4],
        "mocks": mocks[:4],
        "functions": [f for f in fns if f != "main"][:6],
        "has_main": "main" in fns,
        "tests": tests[:4],
        "effects": effects[:6],
        "has_contracts": has_contracts,
        "has_async": has_async,
        "has_concurrency": has_concurrency,
        "has_dyn": has_dyn,
    }


def synthesize_structured_prompt(code: str, source_origin: str, index: int) -> str:
    """Generate a realistic, deterministic engineering prompt from module AST signals."""
    meta = parse_module_metadata(code)
    module_name = meta["module_name"]

    domain_parts: list[str] = []
    human_mod = module_name.replace("::", " ").replace("_", " ")
    if source_origin.startswith("examples/"):
        domain_parts.append(f"implementing `{human_mod}`")
    elif meta["structs"] or meta["enums"]:
        core_types = ", ".join(meta["structs"][:3] + meta["enums"][:3])
        domain_parts.append(f"modeling {core_types}")
    elif meta["functions"]:
        domain_parts.append(f"providing {', '.join(f'`{f}`' for f in meta['functions'][:3])}")
    domain_phrase = (" " + " ".join(domain_parts)) if domain_parts else ""

    details: list[str] = []
    if meta["types"]:
        details.append(f"Define refined/alias types ({', '.join(meta['types'][:4])}).")
    if meta["structs"]:
        details.append(f"Include structs {', '.join(f'`{s}`' for s in meta['structs'][:4])}.")
    if meta["enums"]:
        details.append(f"Define algebraic enums {', '.join(f'`{e}`' for e in meta['enums'][:4])} with exhaustive `match` branches.")
    if meta["traits"]:
        trait_desc = f"Implement traits {', '.join(f'`{t}`' for t in meta['traits'][:3])}"
        if meta["has_dyn"]:
            trait_desc += " including `dyn Trait` dispatch"
        details.append(trait_desc + ".")
    if meta["capabilities"]:
        details.append(f"Declare capabilities {', '.join(f'`{c}`' for c in meta['capabilities'])} and deterministic `mock` blocks.")
    if meta["functions"]:
        details.append(f"Implement functions {', '.join(f'`{f}`' for f in meta['functions'][:5])}.")
    if meta["has_main"]:
        details.append("Include a runnable `main` entry point.")
    if meta["effects"]:
        details.append(f"Track effects `[{', '.join(meta['effects'])}]`.")
    if meta["has_contracts"]:
        details.append("Enforce `requires`/`ensures` contracts.")
    if meta["has_async"]:
        details.append("Use `async fn` / `.await` / `async_io` safely.")
    if meta["has_concurrency"]:
        details.append("Use structured concurrency (`Task`/`Channel`/`task.parallel_map`).")
    if meta["tests"]:
        details.append(f"Cover tests such as \"{meta['tests'][0]}\".")

    details_phrase = " ".join(details) if details else "Implement clean typed functions."
    templates = PROMPT_TEMPLATES_WITH_TESTS if meta["tests"] else PROMPT_TEMPLATES_NO_TESTS
    tpl = templates[index % len(templates)]
    return tpl.format(
        module=module_name,
        domain_phrase=domain_phrase,
        details_phrase=details_phrase,
    ).strip()


def load_loom_hub_credentials() -> tuple[str, str] | None:
    models_path = Path.home() / ".pi" / "agent" / "models.json"
    if not models_path.exists():
        return None
    try:
        data = json.loads(models_path.read_text(encoding="utf-8"))
        hub = data.get("providers", {}).get("hub", {})
        api_key = hub.get("apiKey")
        base_url = hub.get("baseUrl", "http://127.0.0.1:4319/v1").rstrip("/")
        if api_key:
            return f"{base_url}/chat/completions", str(api_key)
    except Exception:
        return None
    return None


def maybe_synthesize_llm_prompt(code: str, fallback: str, creds: tuple[str, str] | None) -> str:
    if not creds:
        return fallback
    url, api_key = creds
    for model in ("glm/glm-5.3-flash", "deepseek/deepseek-flash"):
        payload = {
            "model": model,
            "temperature": 0.3,
            "max_tokens": 160,
            "messages": [
                {
                    "role": "system",
                    "content": (
                        "You write concise, realistic software engineering task prompts (2-3 sentences) "
                        "asking an engineer to implement the given Vitro 0.0.1 module. Mention the module "
                        "name, key types/functions/effects/contracts, and testing requirements. Output ONLY the prompt."
                    ),
                },
                {"role": "user", "content": f"```vitro\n{code[:3500]}\n```"},
            ],
        }
        req = urllib.request.Request(
            url,
            data=json.dumps(payload).encode("utf-8"),
            headers={
                "Content-Type": "application/json",
                "Authorization": f"Bearer {api_key}",
            },
            method="POST",
        )
        try:
            with urllib.request.urlopen(req, timeout=8) as resp:
                data = json.loads(resp.read().decode("utf-8"))
                content = (
                    data.get("choices", [{}])[0]
                    .get("message", {})
                    .get("content", "")
                    .strip()
                )
                if content and not is_scenario5_forbidden(content) and len(content) >= 30:
                    return content
        except (urllib.error.URLError, TimeoutError, json.JSONDecodeError, KeyError, IndexError):
            continue
    return fallback


def collect_candidates(repo_root: Path) -> list[tuple[str, str]]:
    """Collect raw (source_origin, code_candidate) pairs in priority order."""
    candidates: list[tuple[str, str]] = []

    # 1. examples/*.vt
    for vt_file in sorted((repo_root / "examples").glob("*.vt")):
        rel = vt_file.relative_to(repo_root).as_posix()
        candidates.append((rel, vt_file.read_text(encoding="utf-8")))

    # 2. docs/cookbook/*.md ```vitro blocks
    for md_file in sorted((repo_root / "docs" / "cookbook").glob("*.md")):
        rel = md_file.relative_to(repo_root).as_posix()
        text = md_file.read_text(encoding="utf-8")
        blocks = re.findall(r"```vitro\s*\n(.*?)```", text, re.S)
        for idx, block in enumerate(blocks):
            if re.search(r"^\s*module\s+[A-Za-z_]", block, re.M):
                candidates.append((f"{rel}#block-{idx}", block))

    # 3. Rust test/src string modules
    for rel_path in RUST_SEED_FILES:
        rust_path = repo_root / rel_path
        if not rust_path.exists():
            continue
        text = rust_path.read_text(encoding="utf-8")
        for idx, lit in enumerate(extract_rust_string_literals(text)):
            if "{{" in lit or "}}" in lit:
                continue
            if len(lit.strip()) < 40:
                continue
            if re.search(r"^\s*module\s+[A-Za-z_]", lit, re.M):
                candidates.append((f"{rel_path}#lit-{idx}", lit))

    return candidates


def extract_multifile_task_hub(repo_root: Path, vitro_bin: str) -> dict[str, Any] | None:
    """Validate and package examples/task_hub as a multi-file seed bundle."""
    bundle_dir = repo_root / "examples" / "task_hub"
    if not bundle_dir.exists():
        return None

    with tempfile.TemporaryDirectory(prefix="vitro_task_hub_") as tmpdir:
        tmp_bundle = Path(tmpdir) / "task_hub"
        shutil.copytree(bundle_dir, tmp_bundle)

        chk_res = run_vitro(vitro_bin, ["check", "--json", str(tmp_bundle)], cwd=tmpdir)
        chk_json = parse_json_output(chk_res.stdout)
        if chk_res.returncode != 0 or not chk_json or not chk_json.get("ok"):
            return None
        if chk_json.get("error_count", 0) != 0 or chk_json.get("warning_count", 0) != 0:
            return None

        tst_res = run_vitro(vitro_bin, ["test", "--json", str(tmp_bundle)], cwd=tmpdir)
        tst_json = parse_json_output(tst_res.stdout)
        if tst_res.returncode != 0 or not tst_json or not tst_json.get("ok"):
            return None
        if tst_json.get("failed", 0) != 0:
            return None

        files: list[dict[str, str]] = []
        toml_path = tmp_bundle / "vitro.toml"
        if toml_path.exists():
            files.append({"path": "vitro.toml", "content": toml_path.read_text(encoding="utf-8")})

        for vt_path in sorted((tmp_bundle / "src").glob("*.vt")):
            run_vitro(vitro_bin, ["fmt", str(vt_path)], cwd=tmpdir)
            content = vt_path.read_text(encoding="utf-8").strip() + "\n"
            if is_scenario5_forbidden(content):
                return None
            files.append(
                {
                    "path": vt_path.relative_to(tmp_bundle).as_posix(),
                    "content": content,
                }
            )

        prompt = (
            "Build the multi-file Vitro 0.0.1 package `task_hub` (`vitro.toml` plus `src/models.vt`, "
            "`src/store.vt`, `src/service.vt`, and `src/main.vt`). Define refined types (`Title`, `Priority`), "
            "`TaskStatus` enum, generic `Page<T>`, `audit_sink` capability with SHA-256 task digesting and "
            "JSON parsing, pagination/filtering/summary formatting in `service`, a `main` entry point emitting "
            "JSON + structured logs, and deterministic unit tests with `mock audit_sink`."
        )
        return {
            "id": "multifile_task_hub",
            "source_origin": "examples/task_hub",
            "prompt": prompt,
            "files": files,
            "tests_count": int(tst_json.get("total", 0)),
        }


def main() -> int:
    parser = argparse.ArgumentParser(description="Extract compiler-verified Vitro 0.0.1 seed modules.")
    parser.add_argument("--repo-root", type=Path, default=DEFAULT_REPO_ROOT)
    parser.add_argument("--vitro-bin", default=DEFAULT_VITRO_BIN)
    parser.add_argument(
        "--out-dir",
        type=Path,
        default=DEFAULT_REPO_ROOT / "training" / "data",
    )
    parser.add_argument(
        "--use-llm",
        action="store_true",
        help="Use Loom Hub (glm-5.3-flash / deepseek-flash) to polish natural-language prompts.",
    )
    parser.add_argument(
        "--no-llm",
        action="store_true",
        help="Disable LLM prompt enrichment and use fast deterministic prompt synthesis (default).",
    )
    parser.add_argument(
        "--allow-warnings",
        action="store_true",
        help="Include modules with check warnings (default requires warning_count == 0).",
    )
    args = parser.parse_args()

    repo_root = args.repo_root.resolve()
    out_dir = args.out_dir.resolve()
    out_dir.mkdir(parents=True, exist_ok=True)

    use_llm = args.use_llm and not args.no_llm
    creds = load_loom_hub_credentials() if use_llm else None

    candidates = collect_candidates(repo_root)
    seen_hashes: set[str] = set()
    seeds: list[dict[str, Any]] = []
    rejected = 0
    deduped = 0

    for idx, (origin, raw_code) in enumerate(candidates):
        if is_scenario5_forbidden(raw_code):
            rejected += 1
            continue
        ok, formatted, tests_count = validate_and_format_module(
            args.vitro_bin,
            raw_code,
            require_zero_warnings=not args.allow_warnings,
        )
        if not ok:
            rejected += 1
            continue

        h = normalize_hash(formatted)
        if h in seen_hashes:
            deduped += 1
            continue
        seen_hashes.add(h)

        prompt = synthesize_structured_prompt(formatted, origin, len(seeds))
        if use_llm and creds:
            prompt = maybe_synthesize_llm_prompt(formatted, prompt, creds)

        seed_id = f"seed_{len(seeds):04d}"
        seeds.append(
            {
                "id": seed_id,
                "source_origin": origin,
                "prompt": prompt,
                "code": formatted,
                "tests_count": tests_count,
            }
        )

    seeds_path = out_dir / "seeds_verified.jsonl"
    with seeds_path.open("w", encoding="utf-8") as f:
        for rec in seeds:
            f.write(json.dumps(rec, ensure_ascii=False) + "\n")

    multifile_path = out_dir / "multifile_seeds.jsonl"
    multifile_records: list[dict[str, Any]] = []
    task_hub = extract_multifile_task_hub(repo_root, args.vitro_bin)
    if task_hub is not None:
        multifile_records.append(task_hub)
    with multifile_path.open("w", encoding="utf-8") as f:
        for rec in multifile_records:
            f.write(json.dumps(rec, ensure_ascii=False) + "\n")

    summary = {
        "candidates_scanned": len(candidates),
        "seeds_verified": len(seeds),
        "seeds_with_tests": sum(1 for s in seeds if s["tests_count"] > 0),
        "multifile_seeds": len(multifile_records),
        "rejected": rejected,
        "deduped": deduped,
        "seeds_path": str(seeds_path),
        "multifile_path": str(multifile_path),
    }
    print(json.dumps(summary, indent=2))
    return 0


if __name__ == "__main__":
    sys.exit(main())
