#!/usr/bin/env bash
set -euo pipefail

# Reproducible wrapper to sync data/scripts to Colab and launch/monitor SFT or GRPO.

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TRAIN_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
COLAB_BIN="${COLAB_BIN:-/Users/lkc/.local/bin/colab}"
SESSION="${COLAB_SESSION:-vitro-qwen38-train}"
REMOTE_ROOT="/content/vitro-train"

usage() {
  cat <<'EOF'
Usage: launch_colab.sh <command> [args...]

Commands:
  setup               Create /content/vitro-train directories on Colab
  upload              Upload config.json, training scripts, and JSONL datasets
  sft [extra-args]    Launch Stage 1 SFT training in background on Colab
  grpo [extra-args]   Launch Stage 2 GRPO training in background on Colab
  tail [sft|grpo]     Tail remote training log, metrics.jsonl, and nvidia-smi
  download [sft|grpo] Download final_lora and metrics.jsonl to local training/output/
EOF
}

ensure_dirs() {
  "$COLAB_BIN" ssh -s "$SESSION" -- bash -s <<'EOF'
set -euo pipefail
mkdir -p /content/vitro-train/{bin,data,scripts,output,vitro-src}
EOF
}

upload_assets() {
  ensure_dirs
  echo "[launch_colab] Uploading config.json and scripts to ${SESSION}:${REMOTE_ROOT}"
  "$COLAB_BIN" upload -s "$SESSION" "${TRAIN_DIR}/config.json" "${REMOTE_ROOT}/config.json"
  for script in vitro_reward.py train_sft.py train_grpo.py serve_colab_vllm.sh; do
    if [[ -f "${SCRIPT_DIR}/${script}" ]]; then
      "$COLAB_BIN" upload -s "$SESSION" "${SCRIPT_DIR}/${script}" "${REMOTE_ROOT}/scripts/${script}"
    fi
  done

  for data_file in train.jsonl val.jsonl grpo_prompts.jsonl; do
    if [[ -f "${TRAIN_DIR}/data/${data_file}" ]]; then
      "$COLAB_BIN" upload -s "$SESSION" "${TRAIN_DIR}/data/${data_file}" "${REMOTE_ROOT}/data/${data_file}"
    else
      echo "[launch_colab] Warning: missing local ${TRAIN_DIR}/data/${data_file}, skipping" >&2
    fi
  done
}

launch_stage() {
  local stage="$1"
  shift
  local extra_args=("$@")
  local script_name
  local log_file
  if [[ "$stage" == "sft" ]]; then
    script_name="train_sft.py"
    log_file="${REMOTE_ROOT}/output/sft.log"
  elif [[ "$stage" == "grpo" ]]; then
    script_name="train_grpo.py"
    log_file="${REMOTE_ROOT}/output/grpo.log"
  else
    echo "Unknown stage: $stage" >&2
    exit 1
  fi

  local joined_args=""
  if [[ ${#extra_args[@]} -gt 0 ]]; then
    joined_args=$(printf ' %q' "${extra_args[@]}")
  fi

  echo "[launch_colab] Launching ${script_name} on ${SESSION}..."
  "$COLAB_BIN" ssh -s "$SESSION" -- bash -s <<EOF
set -euo pipefail
mkdir -p "${REMOTE_ROOT}/output"
export HF_HUB_ENABLE_HF_TRANSFER=1
export VITRO_BIN="${REMOTE_ROOT}/bin/vitro"
nohup python3 "${REMOTE_ROOT}/scripts/${script_name}" --config "${REMOTE_ROOT}/config.json"${joined_args} \
  > "${log_file}" 2>&1 < /dev/null &
sleep 2
pgrep -af "${script_name}" || true
echo "Log file: ${log_file}"
EOF
}

tail_stage() {
  local stage="${1:-sft}"
  local log_file="${REMOTE_ROOT}/output/${stage}.log"
  local metrics_file
  if [[ "$stage" == "grpo" ]]; then
    metrics_file="${REMOTE_ROOT}/output/qwen38-27b-grpo/metrics.jsonl"
  else
    metrics_file="${REMOTE_ROOT}/output/qwen38-27b-sft/metrics.jsonl"
  fi

  "$COLAB_BIN" ssh -s "$SESSION" -- bash -s <<EOF
set -euo pipefail
echo "=== GPU ==="
nvidia-smi --query-gpu=name,memory.used,memory.total,utilization.gpu --format=csv,noheader || true
echo "=== PROCESS ==="
pgrep -af "train_(sft|grpo)\.py" || echo "(no active training process)"
echo "=== LOG (${log_file}) ==="
tail -n 40 "${log_file}" 2>/dev/null || echo "(no log yet)"
echo "=== METRICS (${metrics_file}) ==="
tail -n 10 "${metrics_file}" 2>/dev/null || echo "(no metrics yet)"
EOF
}

download_stage() {
  local stage="${1:-sft}"
  local remote_out
  local local_out
  if [[ "$stage" == "grpo" ]]; then
    remote_out="${REMOTE_ROOT}/output/qwen38-27b-grpo"
    local_out="${TRAIN_DIR}/output/qwen38-27b-grpo"
  else
    remote_out="${REMOTE_ROOT}/output/qwen38-27b-sft"
    local_out="${TRAIN_DIR}/output/qwen38-27b-sft"
  fi
  mkdir -p "${local_out}/final_lora"

  "$COLAB_BIN" ssh -s "$SESSION" -- bash -s <<EOF
set -euo pipefail
tar -C "${remote_out}" -czf "/tmp/${stage}_artifacts.tar.gz" final_lora metrics.jsonl train_summary.json
EOF
  "$COLAB_BIN" download -s "$SESSION" "/tmp/${stage}_artifacts.tar.gz" "${local_out}/${stage}_artifacts.tar.gz"
  tar -C "${local_out}" -xzf "${local_out}/${stage}_artifacts.tar.gz"
  echo "[launch_colab] Downloaded ${stage} artifacts to ${local_out}"
}

case "${1:-}" in
  setup)
    ensure_dirs
    ;;
  upload)
    upload_assets
    ;;
  sft)
    shift
    launch_stage sft "$@"
    ;;
  grpo)
    shift
    launch_stage grpo "$@"
    ;;
  tail)
    shift || true
    tail_stage "${1:-sft}"
    ;;
  download)
    shift || true
    download_stage "${1:-sft}"
    ;;
  *)
    usage
    exit 1
    ;;
esac
