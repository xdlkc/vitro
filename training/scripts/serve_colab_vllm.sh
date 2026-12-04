#!/usr/bin/env bash
set -euo pipefail

# Serve Qwen3.8-27B + Vitro LoRA via vLLM on Colab (127.0.0.1:8000) and tunnel locally.

COLAB_BIN="${COLAB_BIN:-/Users/lkc/.local/bin/colab}"
SESSION="${COLAB_SESSION:-vitro-qwen38-train}"
VLLM_MODEL="${VLLM_MODEL:-Qwen/Qwen3.8-27B}"
LORA_NAME="${LORA_NAME:-vitro}"
LORA_PATH="${LORA_PATH:-/content/vitro-train/output/qwen38-27b-sft/final_lora}"
HOST="${VLLM_HOST:-127.0.0.1}"
PORT="${VLLM_PORT:-8000}"
MAX_MODEL_LEN="${MAX_MODEL_LEN:-8192}"
TOOL_CALL_PARSER="${TOOL_CALL_PARSER:-hermes}"
QUANTIZATION_ARGS="${VLLM_QUANTIZATION_ARGS:-}"

usage() {
  cat <<'EOF'
Usage: serve_colab_vllm.sh <command>

Commands:
  server        Run vLLM OpenAI-compatible server locally on the Colab VM (127.0.0.1:8000)
  remote-start  Launch vLLM server in background on Colab session via colab ssh
  remote-stop   Stop background vLLM server on Colab session
  tunnel        Open local SSH tunnel (127.0.0.1:8000 -> Colab 127.0.0.1:8000)
  ssh-config    Print ~/.ssh/config snippet for ProxyCommand colab ssh --proxy-mode
EOF
}

run_server() {
  export HF_HUB_ENABLE_HF_TRANSFER="${HF_HUB_ENABLE_HF_TRANSFER:-1}"
  local cmd=(
    vllm serve "$VLLM_MODEL"
    --host "$HOST"
    --port "$PORT"
    --max-model-len "$MAX_MODEL_LEN"
    --enable-lora
    --lora-modules "${LORA_NAME}=${LORA_PATH}"
    --enable-auto-tool-choice
    --tool-call-parser "$TOOL_CALL_PARSER"
  )
  if [[ -n "$QUANTIZATION_ARGS" ]]; then
    # shellcheck disable=SC2206
    cmd+=($QUANTIZATION_ARGS)
  fi
  echo "[serve_colab_vllm] Starting: ${cmd[*]}"
  exec "${cmd[@]}"
}

remote_start() {
  echo "[serve_colab_vllm] Launching vLLM on Colab session: $SESSION"
  "$COLAB_BIN" ssh -s "$SESSION" -- bash -s <<EOF
set -euo pipefail
mkdir -p /content/vitro-train/output
export HF_HUB_ENABLE_HF_TRANSFER=1
pkill -f "vllm serve" >/dev/null 2>&1 || true
nohup vllm serve "$VLLM_MODEL" \
  --host "$HOST" \
  --port "$PORT" \
  --max-model-len "$MAX_MODEL_LEN" \
  --enable-lora \
  --lora-modules "${LORA_NAME}=${LORA_PATH}" \
  --enable-auto-tool-choice \
  --tool-call-parser "$TOOL_CALL_PARSER" \
  $QUANTIZATION_ARGS \
  > /content/vitro-train/output/vllm.log 2>&1 < /dev/null &
sleep 2
pgrep -af "vllm serve" || true
echo "Log: /content/vitro-train/output/vllm.log"
EOF
}

remote_stop() {
  "$COLAB_BIN" ssh -s "$SESSION" -- bash -s <<'EOF'
pkill -f "vllm serve" || true
EOF
}

open_tunnel() {
  echo "[serve_colab_vllm] Tunneling 127.0.0.1:${PORT} -> ${SESSION}:127.0.0.1:${PORT}"
  echo "[serve_colab_vllm] Test locally with: curl http://127.0.0.1:${PORT}/v1/models"
  exec ssh \
    -o "ProxyCommand=${COLAB_BIN} ssh --proxy-mode -s ${SESSION}" \
    -o StrictHostKeyChecking=no \
    -o UserKnownHostsFile=/dev/null \
    -o ExitOnForwardFailure=yes \
    -N -L "${PORT}:127.0.0.1:${PORT}" \
    colab
}

print_ssh_config() {
  cat <<EOF
Host ${SESSION}
  HostName colab
  User colab
  ProxyCommand ${COLAB_BIN} ssh --proxy-mode -s ${SESSION}
  StrictHostKeyChecking no
  UserKnownHostsFile /dev/null

# Then run:
#   ssh -N -L ${PORT}:127.0.0.1:${PORT} ${SESSION}
EOF
}

case "${1:-}" in
  server)
    run_server
    ;;
  remote-start)
    remote_start
    ;;
  remote-stop)
    remote_stop
    ;;
  tunnel)
    open_tunnel
    ;;
  ssh-config)
    print_ssh_config
    ;;
  *)
    usage
    exit 1
    ;;
esac
