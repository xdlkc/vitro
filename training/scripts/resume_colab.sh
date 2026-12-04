#!/usr/bin/env bash
# Launch or resume Stage 2 GRPO / Stage 1 SFT on Google Colab from local archives.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
TRAIN_DIR="$REPO_ROOT/training"

SESSION="vitro-resume"
MODE="resume-grpo"
MAX_STEPS="50"
GPU_TYPE="A100"
CKPT_BUNDLE="$TRAIN_DIR/output/qwen38-27b-grpo-resumable-ckpt.tar.gz"
LORA_BUNDLE="$TRAIN_DIR/output/qwen38-27b-grpo-final_lora.tar.gz"
HF_REPO=""
HF_REVISION="main"
DATA_BUNDLE="$TRAIN_DIR/vitro_colab_bundle.tar.gz"
NUM_GENERATIONS="4"
MAX_COMPLETION_LENGTH="1536"
SAVE_STEPS="10"
ENABLE_THINKING="false"

usage() {
  cat <<'EOF'
Usage: resume_colab.sh [OPTIONS]

Modes:
  --mode resume-grpo       Restore full checkpoint (optimizer/scheduler/step) and continue GRPO
  --mode warm-start-grpo   Start fresh GRPO steps from an existing LoRA adapter archive
  --mode warm-start-sft    Warm-start SFT (e.g. on a V2 dataset) from an existing LoRA adapter

Options:
  --session NAME                 Colab CLI session name (default: vitro-resume)
  --gpu TYPE                     GPU type for colab new if session doesn't exist (default: A100)
  --max-steps N                  Total global_step target (for resume-grpo) or new steps (default: 50)
  --ckpt-bundle PATH             Resumable checkpoint tarball
  --lora-bundle PATH             LoRA adapter tarball (used for warm-start-* modes)
  --hf-repo REPO_ID              Pull LoRA adapter from Hugging Face Hub instead of uploading tarball
  --hf-revision REV              Hugging Face Hub revision/branch (default: main)
  --data-bundle PATH             Dataset/code bundle (default: training/vitro_colab_bundle.tar.gz)
  --num-generations N            GRPO generations per prompt (default: 4)
  --max-completion-length N      GRPO max completion tokens (default: 1536)
  --save-steps N                 Checkpoint save interval (default: 10)
  --enable-thinking true|false   Thinking mode for GRPO (default: false)
  -h, --help                     Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --session) SESSION="$2"; shift 2 ;;
    --mode) MODE="$2"; shift 2 ;;
    --max-steps) MAX_STEPS="$2"; shift 2 ;;
    --gpu) GPU_TYPE="$2"; shift 2 ;;
    --ckpt-bundle) CKPT_BUNDLE="$2"; shift 2 ;;
    --lora-bundle) LORA_BUNDLE="$2"; shift 2 ;;
    --hf-repo) HF_REPO="$2"; shift 2 ;;
    --hf-revision) HF_REVISION="$2"; shift 2 ;;
    --data-bundle) DATA_BUNDLE="$2"; shift 2 ;;
    --num-generations) NUM_GENERATIONS="$2"; shift 2 ;;
    --max-completion-length) MAX_COMPLETION_LENGTH="$2"; shift 2 ;;
    --save-steps) SAVE_STEPS="$2"; shift 2 ;;
    --enable-thinking) ENABLE_THINKING="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "Unknown option: $1" >&2; usage; exit 1 ;;
  esac
done

[[ -f "$DATA_BUNDLE" ]] || { echo "Missing data bundle: $DATA_BUNDLE" >&2; exit 1; }
if [[ "$MODE" == "resume-grpo" ]]; then
  [[ -z "$HF_REPO" ]] || { echo "--hf-repo is only supported for warm-start-grpo or warm-start-sft" >&2; exit 1; }
  [[ -f "$CKPT_BUNDLE" ]] || { echo "Missing checkpoint bundle: $CKPT_BUNDLE" >&2; exit 1; }
elif [[ "$MODE" == "warm-start-grpo" || "$MODE" == "warm-start-sft" ]]; then
  if [[ -z "$HF_REPO" ]]; then
    [[ -f "$LORA_BUNDLE" ]] || { echo "Missing LoRA bundle: $LORA_BUNDLE" >&2; exit 1; }
  fi
else
  echo "Invalid --mode: $MODE" >&2
  exit 1
fi

if ! colab status -s "$SESSION" >/dev/null 2>&1; then
  echo "[resume_colab] Creating Colab session '$SESSION' (--gpu $GPU_TYPE)..."
  colab new -s "$SESSION" --gpu "$GPU_TYPE"
fi

echo "[resume_colab] Uploading code/data bundle and latest scripts to '$SESSION'..."
colab upload -s "$SESSION" "$DATA_BUNDLE" /content/vitro_colab_bundle.tar.gz
colab upload -s "$SESSION" "$SCRIPT_DIR/train_sft.py" /content/vitro-train-train_sft.py
colab upload -s "$SESSION" "$SCRIPT_DIR/train_grpo.py" /content/vitro-train-train_grpo.py

if [[ "$MODE" == "resume-grpo" ]]; then
  echo "[resume_colab] Uploading resumable checkpoint bundle..."
  colab upload -s "$SESSION" "$CKPT_BUNDLE" /content/vitro_resumable_ckpt.tar.gz
elif [[ -n "$HF_REPO" ]]; then
  echo "[resume_colab] Will pull LoRA adapter directly from Hugging Face Hub: $HF_REPO ($HF_REVISION)"
else
  echo "[resume_colab] Uploading LoRA warm-start bundle..."
  colab upload -s "$SESSION" "$LORA_BUNDLE" /content/vitro_warmstart_lora.tar.gz
fi

COLAB_EXEC_ARGS=(exec -s "$SESSION" --timeout 900)
if [[ -n "$HF_REPO" ]]; then
  RESOLVED_HF_TOKEN="${HF_TOKEN:-}"
  if [[ -z "$RESOLVED_HF_TOKEN" && -f "$HOME/.cache/huggingface/token" ]]; then
    RESOLVED_HF_TOKEN="$(tr -d '\r\n' < "$HOME/.cache/huggingface/token")"
  fi
  if [[ -n "$RESOLVED_HF_TOKEN" ]]; then
    COLAB_EXEC_ARGS+=(--env "HF_TOKEN=$RESOLVED_HF_TOKEN")
  fi
fi

echo "[resume_colab] Unpacking, verifying ML deps, building vitro CLI, and starting $MODE..."
colab "${COLAB_EXEC_ARGS[@]}" <<PY
import glob, os, shutil, subprocess

os.makedirs("/content/vitro-train/bin", exist_ok=True)
os.makedirs("/content/vitro-train/output", exist_ok=True)
subprocess.run(["tar", "-xzf", "/content/vitro_colab_bundle.tar.gz", "-C", "/content/vitro-train"], check=True)
shutil.move("/content/vitro-train-train_sft.py", "/content/vitro-train/scripts/train_sft.py")
shutil.move("/content/vitro-train-train_grpo.py", "/content/vitro-train/scripts/train_grpo.py")

if "$MODE" == "resume-grpo":
    out_grpo = "/content/vitro-train/output/qwen38-27b-grpo"
    os.makedirs(out_grpo, exist_ok=True)
    subprocess.run(["tar", "-xzf", "/content/vitro_resumable_ckpt.tar.gz", "-C", out_grpo], check=True)
    ckpts = sorted(glob.glob(os.path.join(out_grpo, "checkpoint-*")), key=lambda p: int(p.rsplit("-", 1)[-1]))
    assert ckpts, "No checkpoint-* directory extracted from checkpoint bundle"
    ckpt_dir = ckpts[-1]
    print("Restored checkpoint:", ckpt_dir, flush=True)
elif "$HF_REPO":
    from huggingface_hub import snapshot_download
    warm_dir = "/content/vitro-train/output/warmstart_adapter"
    os.makedirs(warm_dir, exist_ok=True)
    snapshot_download(
        repo_id="$HF_REPO",
        revision="$HF_REVISION",
        local_dir=warm_dir,
        token=os.environ.get("HF_TOKEN") or None,
    )
    adapter_dir = warm_dir if os.path.isfile(os.path.join(warm_dir, "adapter_config.json")) else os.path.join(warm_dir, "final_lora")
    assert os.path.isfile(os.path.join(adapter_dir, "adapter_config.json")), f"Missing adapter_config.json under {warm_dir}"
    print("Downloaded LoRA adapter from HF Hub:", "$HF_REPO", "->", adapter_dir, flush=True)
else:
    warm_dir = "/content/vitro-train/output/warmstart_adapter"
    os.makedirs(warm_dir, exist_ok=True)
    subprocess.run(["tar", "-xzf", "/content/vitro_warmstart_lora.tar.gz", "-C", warm_dir], check=True)
    adapter_dir = warm_dir if os.path.isfile(os.path.join(warm_dir, "adapter_config.json")) else os.path.join(warm_dir, "final_lora")
    assert os.path.isfile(os.path.join(adapter_dir, "adapter_config.json")), f"Missing adapter_config.json under {warm_dir}"
    print("Restored LoRA adapter:", adapter_dir, flush=True)

try:
    import unsloth, trl, transformers  # noqa: F401
except Exception:
    subprocess.run(
        ["pip", "-q", "install", "-U", "unsloth", "transformers>=5.0.0", "trl", "peft", "bitsandbytes", "datasets", "accelerate", "hf_transfer", "huggingface_hub"],
        check=True,
    )

if not os.path.isfile("/content/vitro-train/bin/vitro"):
    cmd = """
    set -euo pipefail
    export PATH="$HOME/.cargo/bin:$PATH"
    if ! command -v cargo >/dev/null 2>&1; then
      curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
      export PATH="$HOME/.cargo/bin:$PATH"
    fi
    cd /content/vitro-train/vitro-src
    cargo build --release -p vitro-cli
    cp target/release/vitro /content/vitro-train/bin/vitro
    """
    subprocess.run(["bash", "-lc", cmd], check=True)

env = os.environ.copy()
env["HF_XET_HIGH_PERFORMANCE"] = "1"
env["HF_HUB_ENABLE_HF_TRANSFER"] = "1"
env["PYTORCH_CUDA_ALLOC_CONF"] = "expandable_segments:True"
env["PYTHONUNBUFFERED"] = "1"

if "$MODE" == "resume-grpo":
    cmd = [
        "python3", "/content/vitro-train/scripts/train_grpo.py",
        "--config", "/content/vitro-train/config.json",
        "--resume-from-checkpoint", ckpt_dir,
        "--max-steps", "$MAX_STEPS",
        "--num-generations", "$NUM_GENERATIONS",
        "--max-completion-length", "$MAX_COMPLETION_LENGTH",
        "--save-steps", "$SAVE_STEPS",
        "--enable-thinking", "$ENABLE_THINKING",
    ]
    log_path = "/content/vitro-train/grpo.log"
    pid_path = "/content/vitro-train/grpo.pid"
elif "$MODE" == "warm-start-grpo":
    cmd = [
        "python3", "/content/vitro-train/scripts/train_grpo.py",
        "--config", "/content/vitro-train/config.json",
        "--sft-adapter", adapter_dir,
        "--max-steps", "$MAX_STEPS",
        "--num-generations", "$NUM_GENERATIONS",
        "--max-completion-length", "$MAX_COMPLETION_LENGTH",
        "--save-steps", "$SAVE_STEPS",
        "--enable-thinking", "$ENABLE_THINKING",
    ]
    log_path = "/content/vitro-train/grpo.log"
    pid_path = "/content/vitro-train/grpo.pid"
else:
    cmd = [
        "python3", "/content/vitro-train/scripts/train_sft.py",
        "--config", "/content/vitro-train/config.json",
        "--init-adapter", adapter_dir,
    ]
    log_path = "/content/vitro-train/sft.log"
    pid_path = "/content/vitro-train/sft.pid"

log_f = open(log_path, "w")
proc = subprocess.Popen(cmd, stdout=log_f, stderr=subprocess.STDOUT, env=env, start_new_session=True)
open(pid_path, "w").write(str(proc.pid))
print("LAUNCHED_PID:", proc.pid, "LOG:", log_path, flush=True)
PY
