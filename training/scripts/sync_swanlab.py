#!/usr/bin/env python3
"""Poll Colab training telemetry via `colab exec` and stream into local SwanLab."""

from __future__ import annotations

import argparse
import json
import math
import signal
import subprocess
import sys
import time
from pathlib import Path
from typing import Any

import swanlab

REMOTE_POLL_TEMPLATE = """
import json, os, subprocess

metrics_path = {remote_metrics!r}
pid_path = {remote_pid!r}
summary_path = {remote_summary!r}

lines = []
if os.path.exists(metrics_path):
    with open(metrics_path, "r", encoding="utf-8") as fh:
        lines = [ln.strip() for ln in fh if ln.strip()]

pid = None
alive = False
if os.path.exists(pid_path):
    raw_pid = open(pid_path, "r", encoding="utf-8").read().strip()
    if raw_pid:
        pid = raw_pid
        try:
            os.kill(int(raw_pid), 0)
            alive = True
        except OSError:
            alive = False

gpu = None
try:
    out = subprocess.check_output(
        [
            "nvidia-smi",
            "--query-gpu=memory.used,memory.total,utilization.gpu,temperature.gpu,power.draw",
            "--format=csv,noheader,nounits",
        ],
        text=True,
    ).strip()
    if out:
        parts = [p.strip() for p in out.splitlines()[0].split(",")]
        if len(parts) >= 5:
            gpu = {{
                "memory_used_mib": float(parts[0]),
                "memory_total_mib": float(parts[1]),
                "util_pct": float(parts[2]),
                "temp_c": float(parts[3]),
                "power_w": float(parts[4]),
            }}
except Exception:
    gpu = None

payload = {{
    "metrics_lines": lines,
    "gpu": gpu,
    "pid": pid,
    "alive": alive,
    "done": os.path.exists(summary_path),
}}
print("SYNC_JSON:" + json.dumps(payload, ensure_ascii=False))
"""

METRIC_KEY_MAP = {
    "loss": "train/loss",
    "grad_norm": "train/grad_norm",
    "learning_rate": "train/learning_rate",
    "epoch": "train/epoch",
    "eval_loss": "eval/loss",
    "eval_runtime": "eval/runtime_s",
    "eval_samples_per_second": "eval/samples_per_s",
    "eval_steps_per_second": "eval/steps_per_s",
    "train_loss": "summary/train_loss",
    "train_runtime": "summary/train_runtime_s",
    "reward": "grpo/reward",
    "reward_std": "grpo/reward_std",
    "rewards/reward_wrapper/mean": "grpo/reward_mean",
    "rewards/reward_wrapper/std": "grpo/reward_std",
    "kl": "grpo/kl",
    "entropy": "grpo/entropy",
    "clip_ratio": "grpo/clip_ratio",
    "completion_length": "grpo/completion_length",
    "completions/mean_length": "grpo/mean_length",
    "completions/clipped_ratio": "grpo/clipped_ratio",
    "frac_reward_zero_std": "grpo/frac_reward_zero_std",
}

NON_METRIC_KEYS = {"timestamp", "step", "epoch"}


def load_config(path: Path) -> dict[str, Any]:
    """Load training config JSON if available."""
    if not path.is_file():
        return {}
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
        return data if isinstance(data, dict) else {}
    except Exception:
        return {}


def poll_remote(
    session: str, remote_metrics: str, remote_pid: str, remote_summary: str
) -> dict[str, Any]:
    """Fetch remote metrics JSONL, GPU telemetry, and process status via `colab exec`."""
    script = REMOTE_POLL_TEMPLATE.format(
        remote_metrics=remote_metrics,
        remote_pid=remote_pid,
        remote_summary=remote_summary,
    )
    proc = subprocess.run(
        ["colab", "exec", "-s", session, "--timeout", "30"],
        input=script,
        capture_output=True,
        text=True,
        timeout=45,
    )
    combined = (proc.stdout or "") + "\n" + (proc.stderr or "")
    for line in reversed(combined.splitlines()):
        if line.startswith("SYNC_JSON:"):
            return json.loads(line[len("SYNC_JSON:") :])
    raise RuntimeError(
        f"colab exec rc={proc.returncode}, missing SYNC_JSON; tail={combined[-400:]!r}"
    )


def _finite_number(val: Any) -> float | None:
    if isinstance(val, bool) or not isinstance(val, (int, float)):
        return None
    f = float(val)
    return f if math.isfinite(f) else None


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Sync Colab training metrics and GPU stats to local SwanLab."
    )
    parser.add_argument("--session", default="vitro-a100")
    parser.add_argument(
        "--config", default="/Users/lkc/Code/vitro/training/config.json"
    )
    parser.add_argument(
        "--remote-metrics",
        default="/content/vitro-train/output/qwen38-27b-sft/metrics.jsonl",
    )
    parser.add_argument("--remote-pid", default="/content/vitro-train/sft.pid")
    parser.add_argument(
        "--remote-summary",
        default="/content/vitro-train/output/qwen38-27b-sft/train_summary.json",
    )
    parser.add_argument(
        "--logdir", default="/Users/lkc/Code/vitro/training/output/swanlog"
    )
    parser.add_argument("--project", default="vitro-qwen38-27b")
    parser.add_argument("--experiment", default="qwen38-27b-sft-a100")
    parser.add_argument("--interval", type=float, default=15.0)
    args = parser.parse_args()

    logdir = Path(args.logdir)
    logdir.mkdir(parents=True, exist_ok=True)
    cfg = load_config(Path(args.config))

    swanlab.init(
        project=args.project,
        name=args.experiment,
        description="Qwen3.8-27B QLoRA SFT on Colab A100-40GB (Vitro 0.0.1)",
        config=cfg,
        mode="local",
        log_dir=str(logdir),
    )

    stop_requested = False

    def _handle_signal(_signum: int, _frame: Any) -> None:
        nonlocal stop_requested
        stop_requested = True

    signal.signal(signal.SIGINT, _handle_signal)
    signal.signal(signal.SIGTERM, _handle_signal)

    seen_key_steps: set[tuple[str, int]] = set()
    prev_train_step: int | None = None
    prev_train_ts: float | None = None
    last_gpu_step: int | None = None
    latest_step = 0
    latest_loss: float | None = None
    latest_sec_per_step: float | None = None
    done_idle_polls = 0

    try:
        while not stop_requested:
            try:
                payload = poll_remote(
                    args.session,
                    args.remote_metrics,
                    args.remote_pid,
                    args.remote_summary,
                )
            except Exception as exc:
                print(f"[sync] poll error: {exc}", flush=True)
                time.sleep(args.interval)
                continue

            step_buckets: dict[int, dict[str, float]] = {}
            for raw_line in payload.get("metrics_lines") or []:
                try:
                    entry = json.loads(raw_line)
                except json.JSONDecodeError:
                    continue
                if not isinstance(entry, dict) or "step" not in entry:
                    continue
                step = int(entry["step"])
                if step < 0:
                    continue

                bucket = step_buckets.setdefault(step, {})
                for src_key, dst_key in METRIC_KEY_MAP.items():
                    num = _finite_number(entry.get(src_key))
                    if num is not None and (dst_key, step) not in seen_key_steps:
                        bucket[dst_key] = num

                for src_key, raw_val in entry.items():
                    if src_key in METRIC_KEY_MAP or src_key in NON_METRIC_KEYS:
                        continue
                    num = _finite_number(raw_val)
                    if num is not None:
                        safe_key = (
                            str(src_key)
                            .strip()
                            .replace(" ", "_")
                            .replace(":", "_")
                        )
                        dst_key = f"grpo/{safe_key}"
                        if (dst_key, step) not in seen_key_steps:
                            bucket[dst_key] = num

                if "loss" in entry:
                    num_loss = _finite_number(entry.get("loss"))
                    if num_loss is not None:
                        latest_loss = num_loss
                    ts = _finite_number(entry.get("timestamp"))
                    if ts is not None and step > (prev_train_step or 0):
                        if prev_train_step is not None and prev_train_ts is not None:
                            d_step = step - prev_train_step
                            d_ts = ts - prev_train_ts
                            if d_step > 0 and d_ts > 0:
                                sec_per_step = d_ts / d_step
                                latest_sec_per_step = sec_per_step
                                if ("perf/sec_per_step", step) not in seen_key_steps:
                                    bucket["perf/sec_per_step"] = round(
                                        sec_per_step, 3
                                    )
                        prev_train_step = step
                        prev_train_ts = ts

                if step > latest_step:
                    latest_step = step

            gpu = payload.get("gpu")
            gpu_step = max(1, latest_step)
            if isinstance(gpu, dict) and (
                last_gpu_step is None or gpu_step > last_gpu_step
            ):
                total_mib = float(gpu.get("memory_total_mib") or 0.0)
                used_mib = float(gpu.get("memory_used_mib") or 0.0)
                gpu_metrics = {
                    "gpu/vram_used_mib": used_mib,
                    "gpu/vram_pct": round(
                        (used_mib / total_mib * 100.0) if total_mib > 0 else 0.0, 2
                    ),
                    "gpu/util_pct": float(gpu.get("util_pct") or 0.0),
                    "gpu/temp_c": float(gpu.get("temp_c") or 0.0),
                    "gpu/power_w": float(gpu.get("power_w") or 0.0),
                }
                bucket = step_buckets.setdefault(gpu_step, {})
                for k, v in gpu_metrics.items():
                    if (k, gpu_step) not in seen_key_steps:
                        bucket[k] = v
                last_gpu_step = gpu_step

            logged_points = 0
            for step in sorted(step_buckets):
                data = step_buckets[step]
                if not data:
                    continue
                swanlab.log(data, step=step)
                for k in data:
                    seen_key_steps.add((k, step))
                logged_points += len(data)

            gpu_desc = "gpu=n/a"
            if isinstance(gpu, dict):
                gpu_desc = (
                    f"gpu={int(gpu['memory_used_mib'])}/{int(gpu['memory_total_mib'])}MiB "
                    f"({int(gpu['util_pct'])}% {int(gpu['temp_c'])}C)"
                )
            loss_desc = f"{latest_loss:.4f}" if latest_loss is not None else "n/a"
            sps_desc = (
                f"{latest_sec_per_step:.2f}s/step"
                if latest_sec_per_step is not None
                else "n/a"
            )
            print(
                f"[sync] step={latest_step} loss={loss_desc} speed={sps_desc} "
                f"{gpu_desc} logged={logged_points} alive={payload.get('alive')} "
                f"done={payload.get('done')}",
                flush=True,
            )

            if payload.get("done") and logged_points == 0:
                done_idle_polls += 1
            else:
                done_idle_polls = 0

            if payload.get("done") and (not payload.get("alive") or done_idle_polls >= 2):
                print("[sync] Training finished cleanly; stopping poller.", flush=True)
                break

            for _ in range(max(1, int(args.interval))):
                if stop_requested:
                    break
                time.sleep(1)
    finally:
        swanlab.finish()

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
