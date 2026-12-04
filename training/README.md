# Vitro 0.0.1 模型训练流水线（Qwen3.8-27B + Colab QLoRA / GRPO）

本目录用于构建 Vitro `0.0.1` 的编译器驱动数据飞轮与两阶段微调流水线（SFT + RLVR/GRPO），将基座模型 `unsloth/Qwen3.8-27B-unsloth-bnb-4bit` 微调为高一次通过率、支持结构化推理、多能力系统编程与诊断修复的 Vitro 代码模型。

---

## 1. 架构概览

1. **编译器验证数据飞轮（本地生成）**
   - `scripts/extract_seeds.py`：从仓库 `examples/`（含 `mini_redis.vt`、`k8s_reconciler.vt`、`cloud_gateway.vt`）、`docs/cookbook/` 与集成测试（含 `crates/vitro-cli/tests/cli_tests.rs`）抽取模块，经 `vitro check` / `vitro test` / `vitro fmt` 验证后入库。
   - `scripts/synthesize_tasks.py`：基于 `scripts/task_specs.json`（V1）与 `scripts/task_specs_v2.json`（V2，新增系统级任务）批量合成多领域 Vitro 模块，通过多轮编译器-测试器闭环修复后保留高质量样本。
   - `scripts/mutate_bugfixes.py`：对通过验证的模块注入真实错误（`E1001` 未限定变体、`E2001` 缺 effect、`E2002` 非穷尽 match、`E2004` 不可变重赋值、`W3001` 冗余 effect、测试失败操作符、补全单元测试及 V2 `multi_diagnostic` 多错组合），采集真实 JSON 诊断构造修复样本。
   - `scripts/build_dataset.py`：去重、隔离防火墙校验（`scenario5_firewall_passed` 与 `v2_holdout_firewall_passed`）后按 ChatML 格式切分为 `train.jsonl`、`val.jsonl` 与 `grpo_prompts.jsonl`（保持 ~82% `<think>...</think>` 推理配比）；V2 另导出 `scripts/grpo_specs_v2.json` 生成的 120 道零重叠高难 GRPO 题 `data_v2/grpo_prompts_hard.jsonl`。

2. **Stage 1：Colab QLoRA 监督微调（`scripts/train_sft.py`）**
   - 在 Google Colab GPU（H100 / A100）上通过 `unsloth.FastLanguageModel` 加载 `unsloth/Qwen3.8-27B-unsloth-bnb-4bit`（4-bit NF4，`max_seq_length=4096`，`seed=3407`）。
   - 配置 LoRA（`r=32`, `alpha=32`, `lora_dropout=0.0`）覆盖 Attention 与 MLP 投影层（`q/k/v/o/gate/up/down_proj`），使用 `trl.SFTTrainer` + `adamw_8bit` + `cosine` 学习率调度。
   - 每步将指标实时追加并 `flush()` 至 `metrics.jsonl`，最终权重保存在 `final_lora/`。

3. **Stage 2：编译器密集奖励 RLVR / GRPO（`scripts/vitro_reward.py` + `scripts/train_grpo.py`）**
   - `vitro_reward.py` 剥离 `<think>...</think>` 后提取 ```` ```vitro ```` 代码块，在临时目录中调用原生 Linux `vitro` 二进制执行 `check` / `test` / `replay`（默认超时 5s；评测脚本为 10s），输出 `[0.0, 1.0]` 密集奖励：
     - `+0.20`：语法解析无 `E0*` 错误
     - `+0.30`：`vitro check --json` 零错误
     - `+0.40`：`vitro test --json` 至少通过 1 个测试且失败数为 0
     - `+0.10`：`vitro replay --json --source` 对单元测试 trace 重放匹配
     - `-0.05`：每个编译器警告（如 `W3001`）扣分
   - `train_grpo.py` 基于 SFT `final_lora` 启动 `trl.GRPOTrainer`（V1 与 V2 均配置 `num_generations=4`、`max_prompt_length=1024`、`max_completion_length=2048`、`per_device_train_batch_size=1`、`gradient_accumulation_steps=4`），直接对齐编译器与测试通过率。

4. **推理服务与本地 SSH 隧道（`scripts/serve_colab_vllm.sh`）**
   - 在 Colab 上通过 vLLM 启动 OpenAI 兼容服务（`127.0.0.1:8000`），挂载 `--enable-lora` 适配器（基础模型 `Qwen/Qwen3.8-27B`）并开启工具调用。
   - 本地通过 `colab ssh --proxy-mode` 建立 `ssh -N -L 8000:127.0.0.1:8000` 端口转发，即可在 `http://127.0.0.1:8000/v1` 调用微调后的 Vitro 模型。

---

## 2. V1 与 V2 数据集与超参对照

### 数据集统计（实测自 `data/dataset_stats.json` 与 `data_v2/dataset_stats.json`）

| 指标 | V1（`data/`） | V2（`data_v2/`） |
| --- | --- | --- |
| 总样本数（`train` / `val`） | `909`（`864` / `45`） | `1,737`（`1,650` / `87`） |
| GRPO 提示集 | `908`（`grpo_prompts.jsonl`） | `1,736`（`grpo_prompts.jsonl`）+ `120` 高难零重叠题（`grpo_prompts_hard.jsonl`，`grpo_hard_sft_overlap=0`） |
| 样本来源（seeds / multifile / synth / mutations） | `81` / `1` / `100` / `727` | `119` / `1` / `199` / `1,418` |
| 推理配比（`overall_think_ratio`） | `0.8196`（train `0.8194`, val `0.8222`） | `0.8198`（train `0.8200`, val `0.8161`） |
| 隔离防火墙 | `scenario5_firewall_passed=true` | `scenario5_firewall_passed=true`, `v2_holdout_firewall_passed=true` |

V2 在保留 V1 全量能力的基础上，新增 `multi_diagnostic`（133 条）以及系统级 API 覆盖（`Bytes`: 405、`bits.`: 137、`ByteBuf`: 134、`crypto.`: 119、`compress.`: 92、`tcp.`: 88、`otel.`: 86、`regex.`: 76、`proto.`: 75、`sys.`: 72、`AtomicInt`: 71、`ffi.`: 69、`time.`: 57、`read_bytes`: 52、`CancelToken`: 51、`append_bytes`: 42、`RwCell`: 38、`recv_timeout`: 36、`tls.`: 25、`with_timeout`: 25、`select_index`: 20）。

### 训练配置对比（`config.json` vs `config_v2.json`）

| 参数 | `config.json`（V1） | `config_v2.json`（V2） |
| --- | --- | --- |
| `colab_session` | `vitro-qwen38-train` | `vitro-v2-train` |
| SFT 学习率 / Epoch | `1.5e-4` / `3` epochs | `1.2e-4` / `3` epochs |
| SFT Batch（`per_device` × `grad_accum`） | `2` × `4`（有效 `8`） | `2` × `4`（有效 `8`） |
| GRPO `learning_rate` / `beta` | `5e-6` /（TRL 默认） | `1.5e-6` / `0.08` |
| GRPO `num_generations` | `4` | `4` |
| GRPO 序列预算（prompt / completion） | `1024` / `2048` | `1024` / `2048` |
| 下一代基座演进备注 | — | `unsloth/Qwen4-35B-A3B-unsloth-bnb-4bit`（待 Unsloth 支持 4-bit QLoRA + Engram offload） |

---

## 3. V1 与 V2 实测评测基准（`training/output/eval_results*.json`）

以下所有指标均直接来自 `training/output/` 下保存的确定性评测结果（`do_sample=false`）：

### V1 Holdout 基准（6 题，`--suite v1`）

| 评测文件 | 模型阶段 | 推理参数 | `parse_rate` | `check_rate` | `test_rate` | `replay_rate` | `mean_reward` | `scenario5_score` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `eval_results.json` | V1 Stage 1 SFT | `enable_thinking=True`, `max_new_tokens=2048` | `0.3333` | `0.3333` | `0.1667` | `0.1667` | `0.2500` | `0.0000` |
| `eval_results_nothink.json` | **V1 Stage 1 SFT（推荐）** | `enable_thinking=False`, `max_new_tokens=3584` | **`1.0000`** | **`1.0000`** | **`0.8333`** | **`0.8333`** | **`0.9167`** | **`1.0000`** |
| `eval_results_grpo.json` | V1 Stage 2 GRPO（step-25） | `enable_thinking=False`, `max_new_tokens=3584` | `1.0000` | `0.5000` | `0.3333` | `0.3333` | `0.5000` | `0.1000` |

> **关键观察**：`eval_results.json` 中启用思考且 `max_new_tokens=2048` 时，长 `<think>` 推理会挤占代码输出预算导致截断；关闭推理前缀并将生成上限设为 `3584`（`eval_results_nothink.json`）后，V1 SFT 达到 `100%` 静态检查通过与 `0.9167` 平均奖励（6 题中 5 题满分 `1.0`，仅 `task3_cow_state_machine_ttl_evict` 为 `0.5`）。

### V1 + V2 联合 Holdout 基准（12 题，`--suite all`，`enable_thinking=False`, `max_new_tokens=3584`）

| 评测文件 | 模型阶段 | `parse_rate` | `check_rate` | `test_rate` | `replay_rate` | `mean_reward` | `v1_mean_reward` | `v2_mean_reward` | `scenario5_score` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `eval_results_v2_sft.json` | **V2 Stage 1 SFT（推荐）** | `0.8333` | `0.5833` | **`0.3333`** | `0.2500` | **`0.4958`** | `0.5000` | **`0.4917`** | `1.0000` |
| `eval_results_v2_grpo.json` | V2 Stage 2 GRPO（step-30） | `0.8333` | `0.5833` | `0.2500` | `0.2500` | `0.4667` | **`0.5833`** | `0.3500` | `1.0000` |

> **结论与权重选择**：V2 GRPO step-30 将 V1 子集均分从 `0.5000` 推高至 `0.5833`，但在 V2 新增系统题上从 `0.4917` 回落至 `0.3500`（如 `task8_v2_crypto_jwt_aead` 从 `0.5` 降至 `0.2`、`task11_v2_sync_cancel_rwcell` 从 `0.9` 降至 `0.5`）。因此 `RESUME_STATE.json` 将 **V2 Stage 1 SFT** 选为获胜 V2 推理适配器并提升至 HF 仓库根目录。

---

## 4. Hugging Face 私有仓库结构与 `RESUME_STATE.json` 续训机制

训练状态与归档校验和统一记录在 `training/output/RESUME_STATE.json`（绝对不要在文档、代码或环境变量输出中提交任何 Hugging Face Token）。

### 私有 HF 仓库布局

1. **V1 仓库：`robotlkc/vitro-qwen38-27b-lora`**（Private，`https://huggingface.co/robotlkc/vitro-qwen38-27b-lora`）
   - 同步托管 V1 SFT/GRPO 适配器，并对应本地 `training/output/` 归档（`qwen38-27b-sft-final_lora.tar.gz`、`qwen38-27b-grpo-final_lora.tar.gz`、`qwen38-27b-grpo-resumable-ckpt.tar.gz` / `checkpoint-25`，`latest_grpo_global_step=25`）。
2. **V2 仓库：`robotlkc/vitro-qwen38-27b-v2-lora`**（Private，`https://huggingface.co/robotlkc/vitro-qwen38-27b-v2-lora`）
   - 本地不保留大体积 V2 权重压缩包，V2 权重与断点全部托管于该私有仓库，目录结构如下：
     - `/`（仓库根目录）：**已提升的 Stage 1 V2 SFT `final_lora`**（获胜 V2 默认推理适配器，12 题 `mean_reward=0.4958`）
     - `sft_final_lora/`：Stage 1 V2 SFT 最终 LoRA 权重备份
     - `grpo_final_lora/`：Stage 2 V2 GRPO（`latest_v2_grpo_global_step=30`）最终 LoRA 权重
     - `grpo_resumable_ckpt/checkpoint-30/`：Stage 2 V2 GRPO 完整可恢复优化器/调度器断点
     - `metadata/`：训练配置、数据集统计与评测元数据

### 基于 `RESUME_STATE.json` 与 `resume_colab.sh` 恢复或热启动训练

`scripts/resume_colab.sh` 支持三种模式，运行时会自动读取本地 `$HF_TOKEN` 或 `~/.cache/huggingface/token` 注入远端 Colab 会话：

- `--mode resume-grpo`：从本地 `grpo-resumable-ckpt.tar.gz`（含优化器与调度器状态）精确断点续训；
- `--mode warm-start-grpo`：从 `--lora-bundle` 或 `--hf-repo` 拉取已有 LoRA 适配器热启动新一轮 GRPO（默认 `num_generations=4`、`enable_thinking=false`）；
- `--mode warm-start-sft`：从已有 V1/V2 LoRA 适配器热启动 SFT 微调（例如喂入新版 `vitro_colab_v2_bundle.tar.gz`）。

`RESUME_STATE.json` 中记录的常用恢复命令示例：

```bash
# 从本地 checkpoint-25 精确续训 V1 GRPO 至 step 100
bash training/scripts/resume_colab.sh --mode resume-grpo --max-steps 100 --gpu A100

# 从 HF 私有 V1 仓库热启动 V2 SFT
bash training/scripts/resume_colab.sh --mode warm-start-sft \
  --hf-repo robotlkc/vitro-qwen38-27b-lora \
  --data-bundle training/vitro_colab_v2_bundle.tar.gz --gpu A100

# 从 HF 私有 V2 仓库（根目录 SFT 获胜权重）热启动新一轮 V2 GRPO
bash training/scripts/resume_colab.sh --mode warm-start-grpo \
  --hf-repo robotlkc/vitro-qwen38-27b-v2-lora \
  --data-bundle training/vitro_colab_v2_bundle.tar.gz \
  --max-steps 60 --gpu A100
```

---

## 5. 快速上手：Colab Notebook 与 CLI 流水线

### 方式一：Colab Web UI 一键 Notebook（`Vitro_Qwen38_27B_Colab.ipynb`）

1. 在 Google Colab 打开 [Vitro_Qwen38_27B_Colab.ipynb](./Vitro_Qwen38_27B_Colab.ipynb)，选择 **Runtime -> Change runtime type -> H100 / A100 GPU**。
2. 上传打包好的 `training/vitro_colab_bundle.tar.gz`（或 V2 数据包）至 Colab `/content/` 或 Google Drive `MyDrive/vitro-qwen38-train/`。
3. 运行全部单元，自动完成依赖安装、原生 Linux `vitro` 编译、`vitro_reward.py` 自测、Stage 1 SFT、可选 Stage 2 GRPO 及权重导出。

### 方式二：本地校验与 `colab` CLI 自动化流水线

```bash
# 1. 本地校验 reward 打分器、V1/V2 数据与 12 题评测列表
python3 training/scripts/vitro_reward.py --vitro-bin /Users/lkc/.vitro/bin/vitro
python3 training/scripts/train_sft.py --config training/config.json --dry-run-data
python3 training/scripts/train_sft.py --config training/config_v2.json --dry-run-data
python3 training/scripts/train_grpo.py --config training/config_v2.json --dry-run-data
python3 training/scripts/eval_sft.py --list-tasks --suite all

# 2. 上传配置、脚本与数据到 Colab 并启动 SFT / GRPO
bash training/scripts/launch_colab.sh upload
bash training/scripts/launch_colab.sh sft
bash training/scripts/launch_colab.sh tail sft
bash training/scripts/launch_colab.sh grpo
bash training/scripts/launch_colab.sh download sft

# 3. 启动 Colab vLLM 服务并建立本地 8000 端口隧道
bash training/scripts/serve_colab_vllm.sh remote-start
bash training/scripts/serve_colab_vllm.sh tunnel
```

---

## 6. 关键文件与目录

| 路径 | 用途 |
| :--- | :--- |
| `Vitro_Qwen38_27B_Colab.ipynb` | Colab Web UI 一键训练笔记本（含 Drive 持久化、SFT、校验、GRPO 与导出） |
| `config.json` / `config_v2.json` | V1 与 V2 模型名、Colab `/content/vitro-train` 路径及 QLoRA / GRPO 超参配置 |
| `data/` / `data_v2/` | V1 与 V2 编译器验证数据集（`train.jsonl`、`val.jsonl`、`grpo_prompts*.jsonl`、`dataset_stats.json`） |
| `output/RESUME_STATE.json` | V1/V2 私有 HF 仓库布局、本地归档 SHA-256、评测摘要与一键续训命令清单 |
| `output/eval_results*.json` | V1（6 题）与 V1+V2（12 题）确定性评测详细输出 |
| `scripts/extract_seeds.py` / `synthesize_tasks.py` / `mutate_bugfixes.py` / `build_dataset.py` | 本地编译器验证数据飞轮生成流水线（配合 `task_specs*.json` 与 `grpo_specs_v2.json`） |
| `scripts/train_sft.py` / `train_grpo.py` / `vitro_reward.py` / `eval_sft.py` | Stage 1 SFT、Stage 2 GRPO、编译器密集奖励打分器与 Holdout 评测脚本 |
| `scripts/launch_colab.sh` / `resume_colab.sh` / `serve_colab_vllm.sh` / `sync_swanlab.py` | Colab 上传/启动/断点续训、vLLM 隧道与 SwanLab 同步工具 |
