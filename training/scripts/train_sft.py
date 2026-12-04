#!/usr/bin/env python3
"""Stage 1 QLoRA SFT trainer for Qwen3.8-27B on Vitro 0.0.1."""

from __future__ import annotations

import argparse
import inspect
import json
import os
import sys
import time
from pathlib import Path
from typing import Any

LORA_TARGET_MODULES = [
    "q_proj",
    "k_proj",
    "v_proj",
    "o_proj",
    "gate_proj",
    "up_proj",
    "down_proj",
]


def load_config(path: Path) -> dict[str, Any]:
    with path.open("r", encoding="utf-8") as fh:
        return json.load(fh)


def load_jsonl(path: Path) -> list[dict[str, Any]]:
    records: list[dict[str, Any]] = []
    with path.open("r", encoding="utf-8") as fh:
        for line_no, raw in enumerate(fh, start=1):
            line = raw.strip()
            if not line:
                continue
            try:
                obj = json.loads(line)
            except json.JSONDecodeError as exc:
                raise ValueError(f"Invalid JSON at {path}:{line_no}: {exc}") from exc
            if "messages" not in obj or not isinstance(obj["messages"], list):
                raise ValueError(f"Missing 'messages' list at {path}:{line_no}")
            records.append(obj)
    return records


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


def format_chat_messages(
    tokenizer_or_processor: Any, text_tokenizer: Any, messages: list[dict[str, Any]]
) -> str:
    """Format ChatML messages cleanly across transformers v5 processors and tokenizers."""
    last_err: Exception | None = None
    for candidate in (tokenizer_or_processor, text_tokenizer):
        if not hasattr(candidate, "apply_chat_template"):
            continue
        try:
            rendered = candidate.apply_chat_template(
                messages,
                tokenize=False,
                add_generation_prompt=False,
            )
            if isinstance(rendered, str):
                return rendered
            if isinstance(rendered, list) and rendered and isinstance(rendered[0], int):
                return text_tokenizer.decode(rendered, skip_special_tokens=False)
        except Exception as exc:  # noqa: BLE001
            last_err = exc
    raise RuntimeError(f"Failed to apply chat template: {last_err}")


def fallback_chatml(messages: list[dict[str, Any]]) -> str:
    """Render ChatML text locally when --dry-run-data runs without a loaded tokenizer."""
    parts: list[str] = []
    for msg in messages:
        role = msg.get("role", "user")
        content = msg.get("content", "")
        parts.append(f"<|im_start|>{role}\n{content}<|im_end|>")
    return "\n".join(parts) + "\n"


def resolve_dry_run_path(configured: str, config_path: Path) -> Path:
    p = Path(configured)
    if p.exists():
        return p
    cfg_dir = config_path.resolve().parent
    sibling_dir_candidate = cfg_dir / p.parent.name / p.name
    if sibling_dir_candidate.exists():
        return sibling_dir_candidate
    local_candidate = cfg_dir / "data" / p.name
    if local_candidate.exists():
        return local_candidate
    return p


def run_dry_run(
    cfg: dict[str, Any],
    config_path: Path,
    train_override: Path | None,
    val_override: Path | None,
    max_seq_len: int,
) -> int:
    train_path = train_override or resolve_dry_run_path(cfg["train_file"], config_path)
    val_path = val_override or resolve_dry_run_path(cfg["val_file"], config_path)

    missing = [str(p) for p in (train_path, val_path) if not p.is_file()]
    if missing:
        print(
            json.dumps(
                {
                    "status": "missing_data",
                    "missing": missing,
                    "config_valid": True,
                },
                indent=2,
            )
        )
        return 1

    train_rows = load_jsonl(train_path)
    val_rows = load_jsonl(val_path)

    def summarize(rows: list[dict[str, Any]]) -> dict[str, Any]:
        think_count = 0
        lengths: list[int] = []
        for row in rows:
            msgs = row["messages"]
            roles = [m.get("role") for m in msgs]
            if "assistant" not in roles or "user" not in roles:
                raise ValueError(f"Sample missing user/assistant role: {roles}")
            assistant_text = "\n".join(
                str(m.get("content", "")) for m in msgs if m.get("role") == "assistant"
            )
            if "<think>" in assistant_text and "</think>" in assistant_text:
                think_count += 1
            lengths.append(len(fallback_chatml(msgs)))
        avg_chars = round(sum(lengths) / max(len(lengths), 1), 1)
        return {
            "count": len(rows),
            "think_ratio": round(think_count / max(len(rows), 1), 4),
            "avg_chars": avg_chars,
            "max_chars": max(lengths) if lengths else 0,
        }

    summary = {
        "status": "ok",
        "base_model": cfg["base_model"],
        "max_seq_length": max_seq_len,
        "train_file": str(train_path),
        "val_file": str(val_path),
        "train": summarize(train_rows),
        "val": summarize(val_rows),
    }
    print(json.dumps(summary, indent=2, ensure_ascii=False))
    return 0


def _filter_supported_kwargs(cls: Any, kwargs: dict[str, Any]) -> dict[str, Any]:
    sig = inspect.signature(cls.__init__)
    params = sig.parameters
    if any(p.kind == inspect.Parameter.VAR_KEYWORD for p in params.values()):
        return kwargs
    return {k: v for k, v in kwargs.items() if k in params}


def main() -> int:
    parser = argparse.ArgumentParser(description="Train Qwen3.8-27B QLoRA SFT on Vitro.")
    parser.add_argument(
        "--config",
        type=Path,
        default=Path("/content/vitro-train/config.json"),
        help="Path to training config.json.",
    )
    parser.add_argument("--max-steps", type=int, default=-1, help="Optional max_steps override.")
    parser.add_argument("--batch-size", type=int, default=None, help="Per-device batch size override.")
    parser.add_argument("--max-seq-len", type=int, default=None, help="max_seq_length override.")
    parser.add_argument("--train-file", type=Path, default=None, help="Optional train JSONL override.")
    parser.add_argument("--val-file", type=Path, default=None, help="Optional val JSONL override.")
    parser.add_argument(
        "--init-adapter",
        type=Path,
        default=None,
        help="Optional existing LoRA adapter directory to warm-start SFT training.",
    )
    parser.add_argument(
        "--resume-from-checkpoint",
        type=Path,
        default=None,
        help="Optional Trainer checkpoint directory to resume SFT training exactly.",
    )
    parser.add_argument(
        "--dry-run-data",
        action="store_true",
        help="Validate config and JSONL dataset formatting locally without GPU.",
    )
    args = parser.parse_args()

    cfg = load_config(args.config)
    max_seq_len = int(args.max_seq_len or cfg.get("max_seq_length", 4096))

    if args.dry_run_data:
        return run_dry_run(cfg, args.config, args.train_file, args.val_file, max_seq_len)

    # Defer GPU-only imports so --dry-run-data works without torch/unsloth.
    from unsloth import FastLanguageModel
    import torch
    from datasets import Dataset
    from transformers import TrainerCallback
    from trl import SFTConfig, SFTTrainer

    os.environ.setdefault("HF_HUB_ENABLE_HF_TRANSFER", "1")

    train_path = args.train_file or Path(cfg["train_file"])
    val_path = args.val_file or Path(cfg["val_file"])
    output_dir = Path(cfg["output_dir"])
    output_dir.mkdir(parents=True, exist_ok=True)
    metrics_path = output_dir / "metrics.jsonl"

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

    has_init_adapter = (
        args.init_adapter is not None
        and args.init_adapter.is_dir()
        and (args.init_adapter / "adapter_config.json").is_file()
    )
    model_source = str(args.init_adapter) if has_init_adapter else cfg["base_model"]
    print(f"[train_sft] Loading model: {model_source} (max_seq_len={max_seq_len})")
    model, tokenizer = FastLanguageModel.from_pretrained(
        model_name=model_source,
        max_seq_length=max_seq_len,
        dtype=None,
        load_in_4bit=True,
    )
    text_tokenizer = resolve_text_tokenizer(tokenizer)

    if has_init_adapter:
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

    train_rows = load_jsonl(train_path)
    val_rows = load_jsonl(val_path)
    print(f"[train_sft] Loaded {len(train_rows)} train and {len(val_rows)} val examples")

    train_ds = Dataset.from_list(
        [
            {"text": format_chat_messages(tokenizer, text_tokenizer, row["messages"])}
            for row in train_rows
        ]
    )
    val_ds = Dataset.from_list(
        [
            {"text": format_chat_messages(tokenizer, text_tokenizer, row["messages"])}
            for row in val_rows
        ]
    )

    use_bf16 = bool(torch.cuda.is_bf16_supported())
    batch_size = int(args.batch_size or cfg.get("per_device_train_batch_size", 2))
    grad_accum = int(cfg.get("gradient_accumulation_steps", 4))
    eval_steps = int(cfg.get("eval_steps", 25))
    save_steps = int(cfg.get("save_steps", 50))
    logging_steps = int(cfg.get("logging_steps", 1))

    sft_config_params = inspect.signature(SFTConfig.__init__).parameters
    raw_sft_args: dict[str, Any] = {
        "output_dir": str(output_dir),
        "per_device_train_batch_size": batch_size,
        "per_device_eval_batch_size": max(1, batch_size),
        "gradient_accumulation_steps": grad_accum,
        "learning_rate": float(cfg.get("learning_rate", 1.5e-4)),
        "num_train_epochs": float(cfg.get("num_train_epochs", 3)),
        "max_steps": int(args.max_steps),
        "warmup_ratio": float(cfg.get("warmup_ratio", 0.05)),
        "lr_scheduler_type": "cosine",
        "optim": "adamw_8bit",
        "weight_decay": 0.01,
        "bf16": use_bf16,
        "fp16": not use_bf16,
        "logging_steps": logging_steps,
        "eval_steps": eval_steps,
        "save_steps": save_steps,
        "save_total_limit": 3,
        "save_only_model": False,
        "report_to": "none",
        "seed": int(cfg.get("seed", 3407)),
        "dataset_text_field": "text",
        "packing": False,
    }
    if "eval_strategy" in sft_config_params:
        raw_sft_args["eval_strategy"] = "steps"
    elif "evaluation_strategy" in sft_config_params:
        raw_sft_args["evaluation_strategy"] = "steps"

    if "max_seq_length" in sft_config_params:
        raw_sft_args["max_seq_length"] = max_seq_len
    elif "max_length" in sft_config_params:
        raw_sft_args["max_length"] = max_seq_len

    # Handle transformers/trl versions that prefer warmup_steps over warmup_ratio.
    if "warmup_ratio" not in sft_config_params and "warmup_steps" in sft_config_params:
        approx_steps = max(
            1,
            int(
                (len(train_rows) * float(cfg.get("num_train_epochs", 3)))
                / max(1, batch_size * grad_accum)
                * float(cfg.get("warmup_ratio", 0.05))
            ),
        )
        raw_sft_args["warmup_steps"] = approx_steps

    sft_config = SFTConfig(**_filter_supported_kwargs(SFTConfig, raw_sft_args))

    trainer_params = inspect.signature(SFTTrainer.__init__).parameters
    trainer_kwargs: dict[str, Any] = {
        "model": model,
        "args": sft_config,
        "train_dataset": train_ds,
        "eval_dataset": val_ds,
        "callbacks": [MetricsJsonlCallback(metrics_path)],
    }
    if "processing_class" in trainer_params:
        trainer_kwargs["processing_class"] = text_tokenizer
    elif "tokenizer" in trainer_params:
        trainer_kwargs["tokenizer"] = text_tokenizer
    if "dataset_text_field" in trainer_params:
        trainer_kwargs["dataset_text_field"] = "text"
    if "max_seq_length" in trainer_params:
        trainer_kwargs["max_seq_length"] = max_seq_len

    trainer = SFTTrainer(**_filter_supported_kwargs(SFTTrainer, trainer_kwargs))
    resume_ckpt = (
        str(args.resume_from_checkpoint) if args.resume_from_checkpoint else None
    )
    train_result = trainer.train(resume_from_checkpoint=resume_ckpt)

    final_lora_dir = output_dir / "final_lora"
    final_lora_dir.mkdir(parents=True, exist_ok=True)
    model.save_pretrained(str(final_lora_dir))
    text_tokenizer.save_pretrained(str(final_lora_dir))

    summary_path = output_dir / "train_summary.json"
    summary_path.write_text(
        json.dumps(
            {
                "global_step": int(trainer.state.global_step),
                "metrics": train_result.metrics,
                "final_lora": str(final_lora_dir),
            },
            indent=2,
            ensure_ascii=False,
        ),
        encoding="utf-8",
    )
    print(f"[train_sft] Saved final LoRA adapter to {final_lora_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
