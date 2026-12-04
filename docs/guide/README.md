# Vitro 用户文档（User Guide）

欢迎查阅 **Vitro 0.0.1** 用户文档！本目录面向需要快速上手、查阅 CLI 命令、检索内建类型与标准库能力以及集成 AI Coding Agent 工具链的开发者，提供可直接查表使用的实用参考。

> 相关文档：[仓库文档总览](../README.md) · [《Vitro 实战指南》（Cookbook）](../cookbook/README.md) · [Vitro 0.0.1 语言规范](../architecture/spec-v2.md) · [AI Agent Skill](../../skills/vitro/SKILL.md)

---

## 文档导航

| 文档 | 内容定位 | 适用场景 |
| --- | --- | --- |
| **[安装与 60 秒快速开始](./README.md)**（本页） | 源码自举安装、独立 `vitro` 环境配置、Cargo 对齐工程 60 秒全流程 | 首次搭建开发环境并跑通第一个项目 |
| **[CLI 命令与工程结构参考](./cli-reference.md)** | 22 个 CLI 子命令完整用法、退出码、`vitro.toml`、`vitro.lock` 与 `target/` 目录布局 | 日常构建、依赖管理、打包与脚本编排 |
| **[内建类型、纯函数与标准能力参考](./stdlib-and-types.md)** | 核心内建类型（含 `Bytes`/`ByteBuf`/`CancelToken`/`AtomicInt`/`RwCell<T>`）、纯函数与标准能力（含 `crypto`/`tls`/`proto`/`compress`/`regex`/`time`/`otel`/`tcp`/`ffi` 等）签名与副作用 | 编写业务逻辑时快速查表确认 API 与 `effects [...]` |
| **[AI Coding Agent 集成指南](./agent-integration.md)** | `skills/vitro/SKILL.md`、`--json` 诊断与错误码、`vitro query --impact`、`vitro edit`、`vitro replay` 与 `vitro lsp` | 让 AI Coding Agent 高效、安全地读写与验证 `.vt` 代码 |

---

## 1. 一次性安装 `vitro`

从源码首次自举安装 `vitro` 需本地具备 Rust 工具链（`cargo` / `rustc`，Rust Edition 2024；编译器与虚拟机底层由 6 个纯 `std` crate 构成，零外部 crate 依赖）。在仓库根目录执行：

```bash
export PATH="$HOME/.cargo/bin:$PATH"

# 运行工作区单元测试与端到端测试（可选，用于校验本机自举环境）
cargo test --workspace

# 编译并安装独立的 vitro CLI 到 $HOME/.cargo/bin/vitro，同时部署一份到 $HOME/.vitro/bin/vitro
cargo install --path crates/vitro-cli --force
mkdir -p "$HOME/.vitro/bin" && cp "$HOME/.cargo/bin/vitro" "$HOME/.vitro/bin/vitro"
export PATH="$HOME/.vitro/bin:$PATH"

vitro --version
# vitro 0.0.1
```

> [!TIP]
> 建议将 `export PATH="$HOME/.vitro/bin:$PATH"` 写入你的 Shell 启动配置（如 `~/.zshrc` 或 `~/.bashrc`）。安装完成后，日常 Vitro 开发全部直接使用 `vitro` 命令本身（无需再套用 `cargo run`），且默认的 `vitro build`（`--backend bundle`）在构建与运行阶段均**不依赖 `rustc`**；同时默认执行 `vitro build` 产出的 Bundle 可执行文件会自动按 `$VITRO_BIN` → `PATH` 中的 `vitro` → `$HOME/.vitro/bin/vitro` 的顺序定位运行时。

---

## 2. 60 秒 Cargo 对齐快速开始

如果你用过 Cargo，下面这组命令可以让你在 1 分钟内走通从工程脚手架、依赖管理、静态检查、查询与测试到打包构建与清理的完整工作流：

```bash
# 1. 创建可运行的多文件工程（生成 vitro.toml version = "0.0.1"、src/models.vt、src/main.vt 与 .gitignore）
vitro new target/my_app
vitro check target/my_app

# 或在已有目录中就地初始化（保留已存在的 src/main.vt）
mkdir -p target/existing_app && vitro init target/existing_app

# 2. 添加本地路径依赖（自动更新 vitro.toml [dependencies] 并生成 vitro.lock）
cd target/my_app
vitro add shared_lib --path ../existing_app
vitro tree
vitro metadata --json
cd ../..

# 3. 静态检查全部仓库示例（同时覆盖独立 .vt 文件与多文件 examples/task_hub 工程）
vitro check examples/

# 4. 运行单元测试 + 24 轮确定性种子（SplitMix64）契约属性测试
vitro test examples/

# 5. 在确定性 VM 中运行多文件工程（支持通过 `-- <args...>` 透传参数给 env.args()）
vitro run examples/task_hub -- --env prod

# 6. 默认打包构建（--backend bundle，零 rustc 依赖）-> 输出至 target/debug/ 与 target/release/
vitro build examples/task_hub
./examples/task_hub/target/debug/task_hub

# 可选：显式指定 --backend native 调用 rustc -O 生成原生 AOT 二进制
vitro build --release --backend native examples/task_hub
./examples/task_hub/target/release/task_hub

# 7. 检查保留注释的规范格式或清理 target/
vitro fmt --check examples/
vitro clean target/my_app
```

---

## 3. 核心开发闭环速览

```mermaid
flowchart LR
  Init["初始化工程 (vitro new / init)"] --> Deps["管理依赖 (vitro add / remove / tree)"]
  Deps --> Edit["编辑与格式化 (vitro edit / fmt)"]
  Edit --> Check["静态检查 (vitro check)"]
  Check --> Test["沙箱测试与模糊测试 (vitro test)"]
  Test --> Replay["离线轨迹回放 (vitro replay)"]
  Replay --> Build["打包或原生构建 (vitro build / install)"]
  Build -->|"JSON 诊断与影响面查询"| Edit
```

1. **只靠静态检查即可发现绝大多数缺陷**：`vitro check` 在毫秒级完成语法、类型、泛型推导、Trait 约束、`let mut` 可变性（`E2004`）、显式副作用（`E2001`）、穷尽 `match`（`E2002`）与全路径确定返回分析（`E2003` / `W3002`）。
2. **在确定性沙箱里先测后构建**：`vitro test` 自动执行显式 `test "..."` 用例（支持内联 `mock`）以及针对 `requires` / `ensures` / 精化类型的 24 轮 `SplitMix64` 属性模糊测试，并可通过 `--trace-dir` 录制 JSON 轨迹供 `vitro replay` 离线重放。
3. **双后端按需切换**：开发与日常部署用默认 `--backend bundle` 零 `rustc` 秒级打包；高吞吐多核计算或独立分发无依赖二进制时切换 `--backend native`（Rust Edition 2024 AOT）。

---

## 4. 下一步阅读建议

- 需要查某个子命令的精确参数或 `vitro.toml` / `vitro.lock` 格式，请看 **[CLI 命令与工程结构参考](./cli-reference.md)**。
- 需要查内建类型、纯方法或 `json` / `http` / `async_io` / `sqlite` / `pg` 的参数与副作用声明，请看 **[内建类型、纯函数与标准能力参考](./stdlib-and-types.md)**。
- 需要为 Cursor / Claude Code / Antigravity 等配置 Vitro 工作流与自动化修复闭环，请看 **[AI Coding Agent 集成指南](./agent-integration.md)**。
- 如果希望通过循序渐进的主题式实战案例系统学习语言特性，请直接阅读 **[《Vitro 实战指南》（Cookbook）](../cookbook/README.md)**（共 13 章，涵盖基础语法与泛型 Trait、并发与异步反应堆、系统标准库与 FFI、DAP/审计/剖析工具链、多语言基准评测以及综合系统服务剖析）。
