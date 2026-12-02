# Vitro

[English](./README.md) | 简体中文

> **当前状态：v0.1 原型（已完成 Phase 1 静态前端）** —— Rust 编译器前端（`vitro-syntax`、`vitro-check`、`vitro-cli`）已实现 `vitro check`（含 `--json` 结构化诊断）与 `vitro query`。沙箱执行（`vitro test`、`vitro replay`）与原生代码生成仍处于**规划中**。

**Vitro** 是一门专为 AI Coding Agent 设计的后端与系统编程语言——核心追求**透明的局部可推理性、显式副作用、一等公民契约、毫秒级增量验证以及确定性沙箱回放**。

项目名源自拉丁语 *vitrum*（玻璃）与 *in vitro*（体外受控、可观测的实验）：所有副作用都在函数边界清晰透明地呈现，每一次故障都可以在受控沙箱中确定性复现。

> **定位与非目标（Scope & Non-Goals）**：
> - Vitro 面向高可靠后端服务、存储与网络基础设施、CLI 工具、解析器及系统组件。
> - Vitro **不是**动态胶水脚本语言，**不是** LLM 编排框架，也**不会**为了追求隐式语法糖或元编程黑魔法而牺牲局部可推理性。

---

## 快速开始

需本地已安装 Rust 工具链（`cargo` / `rustc`）：

```bash
# 运行整个工作区的单元测试与 CLI 集成测试
cargo test --workspace

# 静态检查所有后端示例
cargo run -p vitro-cli -- check examples/

# 输出机器原生的结构化 JSON 诊断
cargo run -p vitro-cli -- check --json examples/

# 查询符号签名、副作用集合与契约数量
cargo run -p vitro-cli -- query --json examples/ledger.vt transfer
```

---

## 核心设计原则

1. **极致的局部可推理性（零魔法）**
   没有隐式类型转换，没有隐藏的全局可变状态，没有依赖目录或命名约定的自动装配，也没有难以展开的黑盒宏。函数必须在签名中显式声明所需能力与副作用（`effects [...]`），让 Agent 无需顺着调用链翻阅大量文件，就能准确掌握 I/O、网络或状态变更边界。

2. **一等公民契约与代数类型系统**
   原生提供代数数据类型（`enum` / `struct`）、穷尽 `match` 模式匹配以及显式的 `Option<T>` / `Result<T, E>`（彻底消除 `null`），从编译期消灭大量边界错误。通过精化类型（Refinement Types）和 `requires` / `ensures` 契约将业务不变量直接写入接口——可静态证明的在编译期检查，其余部分将在后续阶段编译为属性测试或运行时断言。

3. **毫秒级 Agent 验证闭环**
   Agent 高度依赖“生成 → 检查 → 修复”的高频迭代，全量重编带来的慢反馈会严重拖垮效率。Vitro 优先支持函数级与模块级的增量静态检查；内存模型默认采用可预测的值语义与局部可变性（`let mut`），仅在性能关键路径允许显式进入底层控制模式。

4. **唯一规范语法与机器原生诊断**
   每种语义只保留一种标准写法，最大限度减少生成歧义与 diff 噪声。编译器不再只输出给人类看的终端排版或冗长的嵌套泛型报错，而是直接输出结构化 JSON 诊断（错误码、精确 AST 节点位置、修复提示与 `add_effect` 等自动修复建议），并提供编译器索引驱动的符号查询接口，从根源减少 API 幻觉。

5. **确定性体外沙箱执行（*In Vitro*，规划于 Phase 2）**
   文件系统、网络、时钟与随机数等所有外部交互默认通过显式声明的 `capability` 句柄注入。任意失败测试或执行轨迹都可以被完整录制，并在隔离沙箱中配合结构化状态快照进行确定性回放。

---

## 语言预览（`.vt`）

节选自 [examples/ledger.vt](./examples/ledger.vt)（可通过 `vitro check` 零错误检查）：

```text
module ledger::transfer

type AccountId = String(len == 16)
type Money = Int(1..=1_000_000_00)
type Timestamp = Int(0..)

enum TransferErr {
  InsufficientFunds { available: Int, requested: Int },
  AccountFrozen(AccountId),
  StorageError(String),
}

capability db {
  fn load_account(id: AccountId) -> Result<Account, TransferErr> effects [db.read]
  fn commit_transfer(
    from: AccountId,
    to: AccountId,
    amount: Money,
    at: Timestamp,
  ) -> Result<Receipt, TransferErr> effects [db.write]
}

fn transfer(
  from: AccountId,
  to: AccountId,
  amount: Money,
) -> Result<Receipt, TransferErr>
  effects [db.read, db.write, clock.now, audit.log]
  requires from != to
  ensures |res| match res {
    Ok(r) => r.amount == amount,
    Err(_) => true,
  }
{
  let src = db.load_account(from)?
  if src.frozen {
    return Err(TransferErr::AccountFrozen(from))
  }
  if src.balance < amount {
    return Err(TransferErr::InsufficientFunds {
      available: src.balance,
      requested: amount,
    })
  }

  let receipt = db.commit_transfer(from, to, amount, clock.now())?
  audit.log("transfer.ok", receipt.id)
  Ok(receipt)
}
```

---

## 验证闭环与 CLI 工具链

Vitro 将编译器与沙箱运行时视为面向 Coding Agent 的结构化反馈引擎：

```mermaid
flowchart LR
  Agent["Agent 编辑（AST 或源码）"] --> Check["类型、副作用与穷尽性检查"]
  Check --> Contracts["契约与属性验证（规划中）"]
  Contracts --> Sandbox["确定性沙箱回放（规划中）"]
  Sandbox -->|"结构化 JSON 诊断与修复建议"| Agent
```

### CLI 子命令

| 命令 | 状态 | 用途 |
| --- | --- | --- |
| `vitro check [--json] <path...>` | 已实现 | 执行静态类型、副作用（`E2001`）、可变性（`E2004`）与穷尽 `match`（`E2002`）检查 |
| `vitro query [--json] <file.vt> [symbol]` | 已实现 | 查询已解析模块中的精确签名、副作用集合、契约数量及字段/变体成员 |
| `vitro test [target]` | 规划中 | 运行单元测试及由 `requires` / `ensures` 契约自动生成的属性测试 |
| `vitro replay <trace>` | 规划中 | 在 *in vitro* 能力沙箱中确定性回放已录制的失败轨迹 |

---

## 路线图

- **Phase 0 —— 语言规范与核心 IR** *（初版规范已起草）*：在 [docs/spec-v0.md](./docs/spec-v0.md) 中确定核心语法、副作用与能力系统、值语义内存模型及契约表示。
- **Phase 1 —— 增量前端与机器诊断协议** *（v0.1 原型已实现）*：实现词法/语法分析器、类型/副作用/穷尽性检查器、JSON 诊断输出以及 `vitro check` / `vitro query` CLI。
- **Phase 2 —— 确定性沙箱与契约引擎** *（规划中）*：构建能力注入 VM 与测试运行器、基于属性的契约验证器及确定性轨迹回放。
- **Phase 3 —— 原生代码生成与后端标准库** *（规划中）*：基于 Cranelift 实现原生机器码后端，并提供稳定、电池齐全的后端标准库（HTTP、JSON、SQL、结构化日志、并发原语）。
- **Phase 4 —— 语义级 / AST 级 Agent 编辑协议** *（规划中）*：提供符号级与语法树节点级的编辑及重构原语，彻底摆脱脆弱的行号文本 diff。

---

## 仓库结构

```text
vitro/
├── Cargo.toml                        # Rust 工作区配置（Edition 2024，零外部依赖）
├── .gitignore                        # Git 忽略规则
├── README.md                         # 英文项目说明
├── README.zh-CN.md                   # 简体中文项目说明（本文件）
├── docs/
│   └── spec-v0.md                    # Phase 0/1 语言规范与静态诊断错误码
├── examples/
│   ├── ledger.vt                     # 账本转账示例（Result、契约、显式副作用）
│   ├── rate_limit.vt                 # 滑动窗口限流器示例（clock/kv 能力、let mut）
│   └── kv_store.vt                   # WAL 日志 KV 状态机示例（枚举穷尽匹配）
└── crates/
    ├── vitro-syntax/                 # 词法分析器、Span 行列索引、AST 与递归下降解析器
    ├── vitro-check/                  # 类型、副作用、穷尽性检查器、JSON 报告与符号查询
    └── vitro-cli/                    # `vitro` CLI 可执行入口（`check`、`query`）
```

详细文件参见 [docs/spec-v0.md](./docs/spec-v0.md)、[Cargo.toml](./Cargo.toml)、[examples/ledger.vt](./examples/ledger.vt)、[examples/rate_limit.vt](./examples/rate_limit.vt)、[examples/kv_store.vt](./examples/kv_store.vt) 与 [README.md](./README.md)。
