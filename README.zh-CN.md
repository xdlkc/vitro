# Vitro

[English](./README.md) | 简体中文

> **当前状态：v1.0 已完成** —— 完整实现 Rust 编译器前端、确定性沙箱 VM、带种子属性契约测试器、轨迹回放、原生 AOT 二进制构建、规范格式化器以及 AST 级语义编辑协议；全部 6 个工作区 crate 均基于纯 `std`（`edition = "2024"`，零外部依赖）。

**Vitro** 是一门专为 AI Coding Agent 设计的后端与系统编程语言——核心追求**透明的局部可推理性、显式副作用、一等公民契约、毫秒级增量验证、确定性沙箱回放以及极速原生编译**。

项目名源自拉丁语 *vitrum*（玻璃）与 *in vitro*（体外受控、可观测的实验）：所有副作用都在函数边界清晰透明地呈现，每一次故障都可以在受控沙箱中确定性复现。

> **定位与非目标（Scope & Non-Goals）**：
> - Vitro 面向高可靠后端服务、存储与网络基础设施、CLI 工具、解析器及系统组件。
> - Vitro **不是**动态胶水脚本语言，**不是** LLM 编排框架，也**不会**为了追求隐式语法糖或元编程黑魔法而牺牲局部可推理性。

---

## 快速开始

需本地已安装 Rust 工具链（`cargo` / `rustc`，Edition 2024）：

```bash
# 1. 运行整个工作区的单元测试与端到端 CLI 测试
cargo test --workspace

# 2. 静态检查全部示例（类型、副作用边界与穷尽性）
cargo run -p vitro-cli -- check examples/

# 3. 查询符号签名与影响面引用关系
cargo run -p vitro-cli -- query --json examples/ledger.vt transfer
cargo run -p vitro-cli -- query --impact examples/ledger.vt TransferErr

# 4. 运行单元测试 + 24 轮确定性种子契约属性测试
cargo run -p vitro-cli -- test examples/

# 5. 在确定性 VM 中运行完整后端服务示例
cargo run -p vitro-cli -- run examples/hello_service.vt

# 6. 编译为独立原生可执行文件并运行
cargo run -p vitro-cli -- build examples/hello_service.vt -o target/hello_service
./target/hello_service

# 7. 检查规范格式，或预览 AST 语义编辑（dry-run）
cargo run -p vitro-cli -- fmt --check examples/
cargo run -p vitro-cli -- edit --json add-effect --dry-run examples/hello_service.vt main io.write
```

---

## 核心设计原则

1. **极致的局部可推理性（零魔法）**
   没有隐式类型转换，没有隐藏的全局可变状态，没有依赖目录或命名约定的自动装配，也没有难以展开的黑盒宏。函数必须在签名中显式声明所需能力与副作用（`effects [...]`），让 Agent 无需顺着调用链翻阅大量文件，就能准确掌握 I/O、网络或状态变更边界。

2. **一等公民契约与代数类型系统**
   原生提供代数数据类型（`enum` / `struct`）、穷尽 `match` 模式匹配以及显式的 `Option<T>` / `Result<T, E>`（彻底消除 `null`），从编译期消灭大量边界错误。精化类型（如 `type Money = Int(1..=1_000_000_00)`）和 `requires` / `ensures` 契约不仅在静态检查时保留语义，更会在 `vitro test` 中通过 `SplitMix64` 自动进行属性模糊测试，并在 VM 与原生 AOT 二进制中严格执行运行时校验。

3. **确定性体外沙箱与轨迹回放（*In Vitro*）**
   所有外部交互——`io`、`sys_clock`、`fs`、`log`、`json`、`http` 与自定义 `capability` 句柄——均可通过模块级或测试内联 `mock` 块确定性覆写，并录制为结构化 JSON 轨迹（`--trace-dir`），通过 `vitro replay` 离线复现且完全不触发真实 I/O。

4. **唯一规范语法、AST 语义编辑与机器原生诊断**
   `vitro fmt` 保证每种语法结构拥有唯一幂等规范形式（`format(format(x)) == format(x)`）。结构化 JSON 诊断（`--json`）提供错误码（`E0001`–`E2004`、`W3001`）、精确 AST 位置、提示及 `add_effect` 修复建议；`vitro edit` 则支持基于 AST 的语义改写（`add-effect`、`replace-fn`、`add-variant`），并在修改后自动格式化与重检。

5. **零依赖原生 AOT 编译**
   `vitro build` 可将通过静态检查的 `.vt` 模块转译为自包含 Rust 源码（可通过 `--emit-rust` 查看），并调用 `rustc --edition 2024 -O` 编译为独立原生可执行文件。

---

## 语言预览（`.vt`）

节选自 [examples/hello_service.vt](./examples/hello_service.vt)（同时兼容 `vitro run`、`vitro build` 与 `vitro test`）：

```text
module service::hello

type ServiceName = String(len >= 1)
type Weight = Int(1..=100)

struct Request {
  id: Int,
  route: String,
  weight: Weight,
}

enum RouteOutcome {
  Served { route: String, cost: Int },
  Skipped(String),
  Rejected { code: Int, reason: String },
}

fn evaluate_request(service: ServiceName, req: Request) -> RouteOutcome
  requires req.id >= 0
  ensures |out| match out {
    RouteOutcome::Served { cost, .. } => cost > 0,
    RouteOutcome::Skipped(_) => true,
    RouteOutcome::Rejected { code, .. } => code >= 400,
  }
{
  let clean_route = req.route.trim().to_lower()
  if !clean_route.starts_with("/") {
    return RouteOutcome::Rejected {
      code: 400,
      reason: "invalid route in " + service,
    }
  }
  if clean_route == "/healthz" {
    return RouteOutcome::Skipped("healthcheck")
  }
  RouteOutcome::Served {
    route: clean_route,
    cost: req.weight * 2,
  }
}
```

---

## 验证闭环与 CLI 工具链

```mermaid
flowchart LR
  Agent["Agent 语义编辑（vitro edit / fmt）"] --> Check["静态检查（vitro check）"]
  Check --> Query["符号与影响面查询（vitro query）"]
  Query --> Test["VM 单元测试与属性验证（vitro test）"]
  Test --> Replay["确定性轨迹回放（vitro replay）"]
  Replay --> Build["原生二进制构建（vitro build）"]
  Build -->|"结构化 JSON 诊断与轨迹"| Agent
```

### CLI 子命令

| 命令 | 用途 |
| --- | --- |
| `vitro check [--json] <path...>` | 执行静态类型、副作用（`E2001`）、可变性（`E2004`）、循环控制（`E2003`）与穷尽 `match`（`E2002`）检查 |
| `vitro query [--json] [--impact] <file.vt> [symbol]` | 查询符号精确签名、副作用集合、契约数量、成员列表及调用/类型引用影响面 |
| `vitro run [--json] <file.vt>` | 先执行静态检查，再在确定性 VM 中运行 `fn main()` |
| `vitro test [--json] [--trace-dir <dir>] <path...>` | 执行带 `mock` 覆写的 `test` 用例及 24 轮 `SplitMix64` 契约属性测试 |
| `vitro replay [--json] [--source <file.vt>] <trace.json>` | 离线确定性回放录制的能力轨迹，并检测执行行为偏移 |
| `vitro build [--emit-rust] [-o <output>] <file.vt>` | 静态检查后 AOT 编译为独立原生可执行文件（或输出生成 Rust 源码） |
| `vitro fmt [--check] <path...>` | 将 `.vt` 文件格式化为规范写法，或使用 `--check` 在 CI 中校验格式 |
| `vitro edit [--json] <add-effect\|replace-fn\|add-variant> [--dry-run] ...` | 执行 AST 级语义编辑并自动完成规范格式化与重检 |

---

## 内建类型、纯函数与标准能力

- **类型**：`Int`、`Float`、`Bool`、`String`、`Unit`、`Option<T>`、`Result<T, E>`、`List<T>`、`Map<K, V>`、`Range`
- **纯函数与方法**：
  - `assert(cond, msg)`、`to_string(x)`、`min(a, b)`、`max(a, b)`
  - `String`：`+`、`.len()`、`.contains(s)`、`.starts_with(s)`、`.trim()`、`.to_upper()`、`.to_lower()`
  - `List<T>`：`xs[i]`、`.len()`、`.is_empty()`、`.get(i)`、`.push(v)`
  - `Map<K, V>`：`Map::new()`、`m[k]`、`.get(k)`、`.set(k, v)`、`.remove(k)`、`.contains_key(k)`、`.len()`
- **标准能力**（隐式内置注册，可被显式 `capability` 声明扩展或覆写）：
  - `io.println`（`io.write`）
  - `sys_clock.now_ms`（`clock.now`）
  - `fs.read_text`、`fs.exists`（`fs.read`），`fs.write_text`（`fs.write`）
  - `log.info`、`log.warn`（`log.write`）
  - `json.stringify_str`、`json.stringify_int`、`json.pair`、`json.object`（纯函数，0 副作用）
  - `http.get`、`http.respond_once`（`net.http`）

---

## 仓库结构

```text
vitro/
├── Cargo.toml                        # Rust 工作区配置（Edition 2024，Resolver 3，零外部依赖）
├── .gitignore                        # Git 忽略规则
├── README.md                         # 英文项目说明
├── README.zh-CN.md                   # 简体中文项目说明（本文件）
├── docs/
│   ├── spec-v0.md                    # 初版 Phase 0/1 语言规范
│   └── spec-v1.md                    # 完整 Vitro v1.0 语言与工具链规范
├── examples/
│   ├── hello_service.vt              # 完整可运行后端服务示例（兼容 VM、原生编译与测试）
│   ├── ledger.vt                     # 账本转账示例（Result、契约、Mock 与单元测试）
│   ├── rate_limit.vt                 # 滑动窗口限流器示例（clock/kv 能力、Mock 与测试）
│   └── kv_store.vt                   # WAL 日志 KV 状态机示例（枚举穷尽匹配、Mock 与测试）
└── crates/
    ├── vitro-syntax/                 # 词法分析器、Span 行列索引、AST、递归下降解析器与格式化器
    ├── vitro-check/                  # 类型、副作用、循环与穷尽性检查器、JSON 报告与影响面查询
    ├── vitro-vm/                     # 确定性 VM、SplitMix64 契约模糊测试器、轨迹录制与回放
    ├── vitro-codegen/                # Rust 代码生成与调用 rustc 生成原生 AOT 可执行文件
    ├── vitro-edit/                   # AST 级语义编辑原语（`add-effect`、`replace-fn`、`add-variant`）
    └── vitro-cli/                    # `vitro` CLI 入口（`check`、`query`、`run`、`test`、`replay`、`build`、`fmt`、`edit`）
```

详细文件参见 [docs/spec-v1.md](./docs/spec-v1.md)、[docs/spec-v0.md](./docs/spec-v0.md)、[Cargo.toml](./Cargo.toml)、[examples/hello_service.vt](./examples/hello_service.vt)、[examples/ledger.vt](./examples/ledger.vt)、[examples/rate_limit.vt](./examples/rate_limit.vt)、[examples/kv_store.vt](./examples/kv_store.vt) 与 [README.md](./README.md)。
