# Vitro 0.0.1 模型训练流水线（Qwen3.8-27B + Colab QLoRA / GRPO）

本目录用于构建 Vitro 0.0.1 的编译器驱动数据飞轮与两阶段微调流水线，将基座模型 `unsloth/Qwen3.8-27B-unsloth-bnb-4bit` 微调为高一次通过率、支持结构化推理与修复的 Vitro 代码模型。

## 架构概览

1. **编译器验证数据飞轮（本地生成）**
   - `scripts/extract_seeds.py`：从仓库 `examples/`、`docs/cookbook/` 与测试套件抽取模块，并经 `vitro check` / `vitro test` / `vitro fmt` 验证。
   - `scripts/synthesize_tasks.py`：基于 `scripts/task_specs.json` 批量合成多领域 Vitro 模块，通过多轮编译器-测试器闭环修复后入库。
   - `scripts/mutate_bugfixes.py`：对通过验证的模块注入真实错误（缺 effect、缺失 match 分支、可变性错误、限定名错误、多余 effect 警告、逻辑缺陷、缺失测试），采集真实 JSON 诊断并构造修复样本。
   - `scripts/build_dataset.py`：去重、安全隔离校验后按 ChatML 格式切分为 `data/train.jsonl`、`data/val.jsonl` 与 `data/grpo_prompts.jsonl`（默认保持 >=80% `<think>...</think>` 推理配比）。

2. **Stage 1：Colab QLoRA 监督微调（`scripts/train_sft.py`）**
   - 在 Google Colab GPU（H100 / A100）上通过 `unsloth.FastLanguageModel` 加载 `unsloth/Qwen3.8-27B-unsloth-bnb-4bit`（4-bit NF4，`max_seq_length=4096`）。
   - 配置 LoRA（`r=32, alpha=32`）覆盖 Attention 与 MLP 投影层，使用 `trl.SFTTrainer` + `adamw_8bit` + `cosine` 学习率调度。
   - 每步将指标实时追加并 `flush()` 至 `/content/vitro-train/output/qwen38-27b-sft/metrics.jsonl`，最终权重保存在 `final_lora/`。

3. **Stage 2：编译器密集奖励 RLVR / GRPO（`scripts/vitro_reward.py` + `scripts/train_grpo.py`）**
   - `vitro_reward.py` 剥离 `<think>...</think>` 后提取 ` ```vitro ` 代码块，在临时目录中调用原生 Linux `vitro` 二进制执行 `check` / `test` / `replay`（5 秒超时），输出 `[0.0, 1.0]` 密集奖励：
     - `+0.20`：语法解析无 `E0*` 错误
     - `+0.30`：`vitro check --json` 零错误
     - `+0.40`：`vitro test --json` 至少通过 1 个测试且失败数为 0
     - `+0.10`：`vitro replay --json --source` 对单元测试 trace 重放匹配
     - `-0.05`：每个编译器警告（如 `W3001`）扣分
   - `train_grpo.py` 基于 SFT `final_lora` 与 `grpo_prompts.jsonl` 启动 `trl.GRPOTrainer`（`num_generations=4`），直接对齐编译器与测试通过率。

4. **推理服务与本地 SSH 隧道（`scripts/serve_colab_vllm.sh`）**
   - 在 Colab 上通过 vLLM 启动 OpenAI 兼容服务（`127.0.0.1:8000`），挂载 `--enable-lora --lora-modules vitro=/content/vitro-train/output/qwen38-27b-sft/final_lora` 并开启工具调用。
   - 本地通过 `colab ssh --proxy-mode -s vitro-qwen38-train` 建立 `ssh -N -L 8000:127.0.0.1:8000` 端口转发，即可在本地 `http://127.0.0.1:8000/v1` 直接调用微调后的 Vitro 模型。

## 方式一：Colab Web UI 一键 Notebook（推荐）

当 `colab` CLI 分配 API 不可用或需要浏览器直接交互时，可使用一键笔记本与打包产物：

1. 在 Google Colab 打开 [Vitro_Qwen38_27B_Colab.ipynb](./Vitro_Qwen38_27B_Colab.ipynb)，选择 **Runtime -> Change runtime type -> H100 / A100 GPU**。
2. 将打包好的 `training/vitro_colab_bundle.tar.gz` 上传到 Colab `/content/` 或 Google Drive `MyDrive/vitro-qwen38-train/`（若未提前上传，Cell 4 会自动弹出上传框）。
3. 点击 **Runtime -> Run all**，Notebook 会自动完成：
   - GPU/磁盘检查与可选 Google Drive 挂载（`USE_DRIVE = True` 持久化 `output/`）
   - 解压 `vitro_colab_bundle.tar.gz` 至 `/content/vitro-train/`
   - 安装 `unsloth` / `transformers>=5` / `trl` / `peft` / `bitsandbytes`
   - 从 `vitro-src/` 编译原生 Linux `/content/vitro-train/bin/vitro` 并运行 `vitro_reward.py` 自测
   - 执行 Stage 1 QLoRA SFT 并进行推理 + `vitro check --json` 验证
   - （可选 `RUN_GRPO = True`）执行 Stage 2 GRPO，以及导出 `/content/vitro-qwen38-27b-sft-lora.tar.gz`（或启动 vLLM）

## 方式二：`colab` CLI 自动化流水线

```bash
# 1. 本地校验 reward 打分器与数据格式
python3 training/scripts/vitro_reward.py --vitro-bin /Users/lkc/.vitro/bin/vitro
python3 training/scripts/train_sft.py --config training/config.json --dry-run-data

# 2. 上传配置、脚本与数据到 Colab 并启动 SFT
bash training/scripts/launch_colab.sh upload
bash training/scripts/launch_colab.sh sft
bash training/scripts/launch_colab.sh tail sft

# 3. 启动 Stage 2 GRPO
bash training/scripts/launch_colab.sh grpo
bash training/scripts/launch_colab.sh tail grpo

# 4. 下载训练产物
bash training/scripts/launch_colab.sh download sft

# 5. 启动 Colab vLLM 服务并建立本地 8000 端口隧道
bash training/scripts/serve_colab_vllm.sh remote-start
bash training/scripts/serve_colab_vllm.sh tunnel
```

## 关键文件与目录

| 路径 | 用途 |
| :--- | :--- |
| `Vitro_Qwen38_27B_Colab.ipynb` | Colab Web UI 一键训练笔记本（10 个单元，含 Drive 持久化、SFT、校验、GRPO 与导出） |
| `config.json` | 模型名、Colab `/content/vitro-train` 路径与 QLoRA / GRPO 超参 |
| `scripts/train_sft.py` | Stage 1 SFT 训练入口（支持 `--dry-run-data`） |
| `scripts/vitro_reward.py` | 编译器 / 测试 / trace 重放密集奖励函数与自测入口 |
| `scripts/train_grpo.py` | Stage 2 GRPO RLVR 训练入口 |
| `scripts/launch_colab.sh` | Colab 目录初始化、上传、后台训练与日志追踪封装 |
| `scripts/serve_colab_vllm.sh` | Colab vLLM LoRA 服务与 `ProxyCommand` SSH 隧道脚本 |

## V2 系统级训练数据与评测套件（`data_v2/` + `config_v2.json`）

V2 数据集在保留 V1 `data/` 完整可复现的同时，全面覆盖 Vitro 系统级标准库与并发原语（`Bytes`/`ByteBuf`、`bits`、`crypto` AEAD/JWT/HMAC、`proto`/`grpc`/`ws`、`compress` LZ4/CRC32、`regex`、`time`、`otel`、`CancelToken`/`AtomicInt`/`RwCell`/`recv_timeout`、`tcp`/`tls` 异步、`fs` 二进制持久写、`sys` 信号、`ffi` 沙箱与多错诊断 `multi_diagnostic`）：

- **种子与合成题库**：`extract_seeds.py` 新增 `crates/vitro-cli/tests/cli_tests.rs` 与旗舰示例 `mini_redis.vt` / `k8s_reconciler.vt` / `cloud_gateway.vt`；`scripts/task_specs_v2.json` 新增 100 道系统级 V2 合成任务。
- **独立高难 GRPO 题集**：`scripts/grpo_specs_v2.json` 提供 120 道与 SFT `train.jsonl` / `val.jsonl` **0% 重叠**的跨能力组合题，导出至 `data_v2/grpo_prompts_hard.jsonl`，并配合 `config_v2.json` 中收紧的 GRPO 超参（`lr=1.5e-6`, `beta=0.08`, `num_generations=6`）防止简单样本上的 reward 塌缩与 KL 漂移。
- **12 题 Holdout 评测**：`scripts/eval_sft.py --suite all` 在 V1 6 题基础上新增 6 道严格隔离的 V2 系统题（`codec::wal_frame`、`auth::vault_envelope`、`rpc::frame_router`、`ingest::log_sanitizer`、`worker::pool_state`、`edge::plugin_tracer`）。
- **本地验证命令**：
  ```bash
  python3 training/scripts/train_sft.py --config training/config_v2.json --dry-run-data
  python3 training/scripts/train_grpo.py --config training/config_v2.json --dry-run-data
  python3 training/scripts/eval_sft.py --list-tasks --suite all
  ```
