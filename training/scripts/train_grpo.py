#!/usr/bin/env python3
"""Stage 2 RLVR (GRPO) trainer using vitro check/test/replay rewards."""

from __future__ import annotations

import argparse
import inspect
import json
import os
import sys
import time
from pathlib import Path
from typing import Any

SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

from train_sft import (  # noqa: E402
    LORA_TARGET_MODULES,
    _filter_supported_kwargs,
    load_config,
    resolve_dry_run_path,
    resolve_text_tokenizer,
)
from vitro_reward import resolve_vitro_bin, vitro_reward_func  # noqa: E402

DEFAULT_SYSTEM_PROMPT = (
    "You are an expert Vitro 0.0.1 systems engineer. Write self-contained, "
    "compiler-verified Vitro modules with explicit effects, contracts, capability mocks, "
    "and unit tests inside a ```vitro code block."
)


def _parse_bool(raw: str) -> bool:
    val = raw.strip().lower()
    if val in ("1", "true", "yes", "y", "on"):
        return True
    if val in ("0", "false", "no", "n", "off"):
        return False
    raise argparse.ArgumentTypeError(f"Expected boolean string, got: {raw!r}")


def load_grpo_prompts(path: Path) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    with path.open("r", encoding="utf-8") as fh:
        for line_no, raw in enumerate(fh, start=1):
            line = raw.strip()
            if not line:
                continue
            try:
                obj = json.loads(line)
            except json.JSONDecodeError as exc:
                raise ValueError(f"Invalid JSON at {path}:{line_no}: {exc}") from exc

            if "messages" in obj and isinstance(obj["messages"], list):
                msgs = [m for m in obj["messages"] if m.get("role") != "assistant"]
            elif "prompt" in obj and isinstance(obj["prompt"], list):
                msgs = obj["prompt"]
            elif "prompt" in obj and isinstance(obj["prompt"], str):
                sys_msg = obj.get("system") or DEFAULT_SYSTEM_PROMPT
                msgs = [
                    {"role": "system", "content": sys_msg},
                    {"role": "user", "content": obj["prompt"]},
                ]
            elif "user" in obj:
                sys_msg = obj.get("system") or DEFAULT_SYSTEM_PROMPT
                msgs = [
                    {"role": "system", "content": sys_msg},
                    {"role": "user", "content": str(obj["user"])},
                ]
            else:
                raise ValueError(f"Unsupported prompt schema at {path}:{line_no}")
            rows.append({"messages": msgs, "meta": obj})
    return rows


def format_prompt_for_generation(
    tokenizer_or_processor: Any,
    text_tokenizer: Any,
    messages: list[dict[str, Any]],
    *,
    enable_thinking: bool = False,
) -> str:
    last_err: Exception | None = None
    for candidate in (tokenizer_or_processor, text_tokenizer):
        if not hasattr(candidate, "apply_chat_template"):
            continue
        for extra_kwargs in ({"enable_thinking": enable_thinking}, {}):
            try:
                rendered = candidate.apply_chat_template(
                    messages,
                    tokenize=False,
                    add_generation_prompt=True,
                    **extra_kwargs,
                )
                if isinstance(rendered, str):
                    return rendered
                if isinstance(rendered, list) and rendered and isinstance(rendered[0], int):
                    return text_tokenizer.decode(rendered, skip_special_tokens=False)
            except Exception as exc:  # noqa: BLE001
                last_err = exc
    raise RuntimeError(f"Unable to apply chat template for GRPO prompt: {last_err}")


def fallback_prompt_chatml(messages: list[dict[str, Any]]) -> str:
    parts = [
        f"<|im_start|>{m.get('role', 'user')}\n{m.get('content', '')}<|im_end|>"
        for m in messages
    ]
    parts.append("<|im_start|>assistant\n")
    return "\n".join(parts)


def run_dry_run(cfg: dict[str, Any], config_path: Path, grpo_override: Path | None) -> int:
    grpo_path = grpo_override or resolve_dry_run_path(cfg["grpo_file"], config_path)
    if not grpo_path.is_file():
        print(
            json.dumps(
                {"status": "missing_data", "missing": [str(grpo_path)], "config_valid": True},
                indent=2,
            )
        )
        return 1

    rows = load_grpo_prompts(grpo_path)
    lengths = [len(fallback_prompt_chatml(r["messages"])) for r in rows]
    print(
        json.dumps(
            {
                "status": "ok",
                "grpo_file": str(grpo_path),
                "count": len(rows),
                "avg_prompt_chars": round(sum(lengths) / max(len(lengths), 1), 1),
                "max_prompt_chars": max(lengths) if lengths else 0,
            },
            indent=2,
            ensure_ascii=False,
        )
    )
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Stage 2 GRPO RLVR training for Vitro.")
    parser.add_argument(
        "--config",
        type=Path,
        default=Path("/content/vitro-train/config.json"),
        help="Path to training config.json.",
    )
    parser.add_argument(
        "--sft-adapter",
        type=Path,
        default=None,
        help="Optional SFT LoRA directory (defaults to <output_dir>/final_lora if present).",
    )
    parser.add_argument("--grpo-file", type=Path, default=None, help="Optional GRPO prompts JSONL.")
    parser.add_argument("--max-steps", type=int, default=-1, help="Optional max_steps override.")
    parser.add_argument("--num-generations", type=int, default=None, help="GRPO num_generations.")
    parser.add_argument(
        "--max-completion-length",
        type=int,
        default=None,
        help="Max generated completion tokens per GRPO rollout (defaults to config grpo.max_completion_length or 1536).",
    )
    parser.add_argument("--max-seq-len", type=int, default=None, help="max_seq_length override.")
    parser.add_argument(
        "--save-steps",
        type=int,
        default=None,
        help="Checkpoint save interval in global steps (defaults to config grpo.save_steps or 10).",
    )
    parser.add_argument("--beta", type=float, default=None, help="GRPO KL penalty beta (defaults to config grpo.beta or 0.04).")
    parser.add_argument(
        "--temperature",
        type=float,
        default=0.8,
        help="Rollout sampling temperature (default: 0.8).",
    )
    parser.add_argument(
        "--enable-thinking",
        type=_parse_bool,
        default=False,
        help="Enable <think> mode in chat template (default: false).",
    )
    parser.add_argument(
        "--resume-from-checkpoint",
        type=Path,
        default=None,
        help="Optional GRPO checkpoint directory to resume optimizer/step state exactly.",
    )
    parser.add_argument(
        "--dry-run-data",
        action="store_true",
        help="Validate GRPO prompts locally without GPU.",
    )
    args = parser.parse_args()

    cfg = load_config(args.config)
    if args.dry_run_data:
        return run_dry_run(cfg, args.config, args.grpo_file)

    # Unsloth MUST be imported before transformers and trl so all patches apply.
    from unsloth import FastLanguageModel
    import torch
    from datasets import Dataset
    from transformers import TrainerCallback
    from trl import GRPOConfig, GRPOTrainer

    os.environ.setdefault("HF_HUB_ENABLE_HF_TRANSFER", "1")
    vitro_bin = resolve_vitro_bin(cfg.get("vitro_bin"))
    os.environ["VITRO_BIN"] = vitro_bin

    grpo_cfg = cfg.get("grpo", {})
    max_seq_len = int(args.max_seq_len or cfg.get("max_seq_length", 4096))
    grpo_file = args.grpo_file or Path(cfg["grpo_file"])
    grpo_output_dir = Path(cfg["grpo_output_dir"])
    grpo_output_dir.mkdir(parents=True, exist_ok=True)
    metrics_path = grpo_output_dir / "metrics.jsonl"

    default_sft_dir = Path(cfg["output_dir"]) / "final_lora"
    adapter_dir = args.sft_adapter or default_sft_dir
    has_adapter = adapter_dir.is_dir() and (adapter_dir / "adapter_config.json").is_file()
    model_source = str(adapter_dir) if has_adapter else cfg["base_model"]

    print(f"[train_grpo] Loading model from: {model_source} (enable_thinking={args.enable_thinking})", flush=True)
    model, tokenizer = FastLanguageModel.from_pretrained(
        model_name=model_source,
        max_seq_length=max_seq_len,
        dtype=None,
        load_in_4bit=True,
    )
    text_tokenizer = resolve_text_tokenizer(tokenizer)

    if has_adapter:
        if hasattr(FastLanguageModel, "for_training"):
            FastLanguageModel.for_training(model)
    else:
        model = FastLanguageModel.get_peft_model(
            model,
            r=int(cfg.get("lora_r", 32)),
            target_modules=LORA_TARGET_MODULES,
            lora_alpha=int(cfg.get("lora_alpha", 32)),
            lora_dropout=float(cfg.get("lora_dropout", 0.0)),
            bias="none",
            use_gradient_checkpointing="unsloth",
            random_state=int(cfg.get("seed", 3407)),
        )

    trainable_params = sum(p.numel() for p in model.parameters() if p.requires_grad)
    total_params = sum(p.numel() for p in model.parameters())
    print(f"[train_grpo] Trainable parameters: {trainable_params:,} / {total_params:,}", flush=True)
    if trainable_params <= 0:
        raise RuntimeError("No trainable parameters found on loaded model.")

    prompt_rows = load_grpo_prompts(grpo_file)
    dataset = Dataset.from_list(
        [
            {
                "prompt": format_prompt_for_generation(
                    tokenizer,
                    text_tokenizer,
                    row["messages"],
                    enable_thinking=args.enable_thinking,
                )
            }
            for row in prompt_rows
        ]
    )
    print(f"[train_grpo] Loaded {len(dataset)} GRPO prompts; vitro_bin={vitro_bin}", flush=True)

    class MetricsJsonlCallback(TrainerCallback):
        def __init__(self, path: Path) -> None:
            self.path = path

        def on_log(self, _args, state, _control, logs=None, **_kwargs):
            if not logs:
                return
            entry = {
                "timestamp": time.time(),
                "step": int(state.global_step),
                "epoch": float(state.epoch) if state.epoch is not None else None,
                **{k: v for k, v in logs.items() if isinstance(v, (int, float, str, bool))},
            }
            with self.path.open("a", encoding="utf-8") as fh:
                fh.write(json.dumps(entry, ensure_ascii=False) + "\n")
                fh.flush()

    batch_counter = {"n": 0}

    def reward_wrapper(completions, prompts=None, **kwargs):
        rewards = vitro_reward_func(
            completions,
            prompts=prompts,
            vitro_bin=vitro_bin,
            **kwargs,
        )
        batch_counter["n"] += 1
        if rewards:
            mean_r = sum(rewards) / len(rewards)
            nonzero = sum(1 for r in rewards if r > 0.0)
            print(
                f"[reward_batch #{batch_counter['n']}] n={len(rewards)} mean={mean_r:.4f} "
                f"min={min(rewards):.4f} max={max(rewards):.4f} nonzero={nonzero}/{len(rewards)}",
                flush=True,
            )
        return rewards

    use_bf16 = bool(torch.cuda.is_bf16_supported())
    num_generations = int(args.num_generations or grpo_cfg.get("num_generations", 4))
    max_completion_length = int(args.max_completion_length or grpo_cfg.get("max_completion_length", 1536))
    save_steps = int(args.save_steps or grpo_cfg.get("save_steps", 10))
    beta = float(args.beta if args.beta is not None else grpo_cfg.get("beta", 0.04))

    raw_grpo_args: dict[str, Any] = {
        "output_dir": str(grpo_output_dir),
        "learning_rate": float(grpo_cfg.get("learning_rate", 5e-6)),
        "per_device_train_batch_size": int(grpo_cfg.get("per_device_train_batch_size", 1)),
        "gradient_accumulation_steps": int(grpo_cfg.get("gradient_accumulation_steps", 4)),
        "generation_batch_size": num_generations,
        "num_train_epochs": float(grpo_cfg.get("num_train_epochs", 1)),
        "max_steps": int(args.max_steps),
        "num_generations": num_generations,
        "max_prompt_length": int(grpo_cfg.get("max_prompt_length", 1024)),
        "max_completion_length": max_completion_length,
        "beta": beta,
        "temperature": float(args.temperature),
        "top_p": 0.95,
        "mask_truncated_completions": True,
        "lr_scheduler_type": "cosine",
        "optim": "adamw_8bit",
        "bf16": use_bf16,
        "fp16": not use_bf16,
        "logging_steps": int(grpo_cfg.get("logging_steps", 1)),
        "save_steps": save_steps,
        "save_total_limit": 3,
        "save_only_model": False,
        "report_to": "none",
        "seed": int(cfg.get("seed", 3407)),
    }
    grpo_config = GRPOConfig(**_filter_supported_kwargs(GRPOConfig, raw_grpo_args))

    trainer_params = inspect.signature(GRPOTrainer.__init__).parameters
    trainer_kwargs: dict[str, Any] = {
        "model": model,
        "reward_funcs": [reward_wrapper],
        "args": grpo_config,
        "train_dataset": dataset,
        "callbacks": [MetricsJsonlCallback(metrics_path)],
    }
    has_var_kw = any(p.kind == inspect.Parameter.VAR_KEYWORD for p in trainer_params.values())
    if has_var_kw or "processing_class" in trainer_params:
        trainer_kwargs["processing_class"] = text_tokenizer
    elif "tokenizer" in trainer_params:
        trainer_kwargs["tokenizer"] = text_tokenizer

    trainer = GRPOTrainer(**_filter_supported_kwargs(GRPOTrainer, trainer_kwargs))
    resume_ckpt = (
        str(args.resume_from_checkpoint) if args.resume_from_checkpoint else None
    )
    train_result = trainer.train(resume_from_checkpoint=resume_ckpt)

    final_dir = grpo_output_dir / "final_lora"
    final_dir.mkdir(parents=True, exist_ok=True)
    model.save_pretrained(str(final_dir))
    text_tokenizer.save_pretrained(str(final_dir))

    (grpo_output_dir / "train_summary.json").write_text(
        json.dumps(
            {
                "global_step": int(trainer.state.global_step),
                "metrics": train_result.metrics,
                "final_lora": str(final_dir),
            },
            indent=2,
            ensure_ascii=False,
        ),
        encoding="utf-8",
    )
    print(f"[train_grpo] Saved GRPO LoRA adapter to {final_dir}", flush=True)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
