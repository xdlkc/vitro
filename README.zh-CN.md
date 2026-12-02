# Vitro

[English](./README.md) | 简体中文

> **当前状态：v2 已完成** —— 全面实现多文件 `vitro.toml` 模块系统（`import` / `pub`）、用户自定义泛型（`<T>`）、一等公民 `Fn` 闭包、控制流与不可达分析（`W3002`）、保留注释的规范格式化器、确定性沙箱 VM、带种子属性契约测试器、轨迹回放、原生 AOT 二进制构建以及 AST 级语义编辑协议；全部 6 个工作区 crate 均基于纯 `std`（`edition = "2024"`，零外部依赖）。

**Vitro** 是一门专为 AI Coding Agent 设计的后端与系统编程语言——核心追求**透明的局部可推理性、显式副作用、一等公民契约、毫秒级增量验证、确定性沙箱回放以及极速原生编译**。

项目名源自拉丁语 *vitrum*（玻璃）与 *in vitro*（体外受控、可观测的实验）：所有副作用都在函数边界清晰透明地呈现，每一次故障都可以在受控沙箱中确定性复现。

> **定位与非目标（Scope & Non-Goals）**：
> - Vitro 面向高可靠后端服务、存储与网络基础设施、CLI 工具、解析器及系统组件。
> - Vitro **不是**动态胶水脚本语言，**不是** LLM 编排框架，也**不会**为了追求隐式语法糖或元编程黑魔法而牺牲局部可推理性。

---

## 文档与实战教材

- **[《Vitro 实战指南》（10 章中文教程）](./docs/cookbook/README.md)** —— 涵盖基础语法、代数类型、泛型与闭包、显式副作用、精化契约、*In Vitro* 沙箱回放、多文件工程与标准库、原生构建以及 `task_hub` 综合实战。
- **[Vitro v2 语言规范](./docs/spec-v2.md)** —— 完整定义 v2 多文件工程（`vitro.toml`、`import`/`pub`）、泛型、闭包、控制流分析（`W3002`）、保留注释格式化、v2 标准库与 `vitro new`。
- 历史版本规范：[Vitro v1.0 语言规范](./docs/spec-v1.md) | [Vitro v0.1 语言规范](./docs/spec-v0.md)。

---

## 快速开始

需本地已安装 Rust 工具链（`cargo` / `rustc`，Edition 2024）：

```bash
# 1. 运行整个工作区的单元测试与端到端 CLI 测试
cargo test --workspace

# 2. 使用 vitro new 初始化一个可运行的多文件 Vitro 工程
cargo run -p vitro-cli -- new target/my_app
cargo run -p vitro-cli -- check target/my_app

# 3. 静态检查全部示例（同时覆盖独立 .vt 文件与多文件 `examples/task_hub` 工程）
cargo run -p vitro-cli -- check examples/

# 4. 查询符号签名与影响面引用关系
cargo run -p vitro-cli -- query --json examples/ledger.vt transfer
cargo run -p vitro-cli -- query --impact examples/task_hub/src/models.vt Task

# 5. 运行单元测试 + 24 轮确定性种子契约属性测试
cargo run -p vitro-cli -- test examples/

# 6. 在确定性 VM 中运行多文件 Task Hub 后端服务示例
cargo run -p vitro-cli -- run examples/task_hub

# 7. 编译为独立原生可执行文件并运行
cargo run -p vitro-cli -- build examples/task_hub -o target/task_hub
./target/task_hub

# 8. 检查保留注释的规范格式，或预览 AST 语义编辑（dry-run）
cargo run -p vitro-cli -- fmt --check examples/
cargo run -p vitro-cli -- edit --json add-effect --dry-run examples/hello_service.vt main io.write
```

---

## 核心设计原则

1. **极致的局部可推理性（零魔法）**
   没有隐式类型转换，没有隐藏的全局可变状态，没有依赖目录或命名约定的自动装配，也没有难以展开的黑盒宏。函数必须在签名中显式声明所需能力与副作用（`effects [...]`），让 Agent 无需顺着调用链翻阅大量文件，就能准确掌握 I/O、网络或状态变更边界。

2. **多文件模块、泛型与一等公民闭包（v2）**
   通过 [vitro.toml](./examples/task_hub/vitro.toml)、`import`（模块导入、具名导入 `{A, B}`、通配导入 `*`）与 `pub` 可见性边界（`E1003` 循环导入检测、`E1004` 私有符号访问拦截）清晰组织多文件工程。支持在 `struct` / `enum` / `type` / `fn` 上使用 `<T>` 自定义泛型、一等公民 `Fn(A) -> B` 函数值以及 `List.{map, filter, fold, join}` 管道，同时完全免除手动生命周期标注。

3. **一等公民契约、控制流分析与代数类型**
   原生提供代数数据类型（`enum` / `struct`）、穷尽 `match` 模式匹配以及显式的 `Option<T>` / `Result<T, E>`（彻底消除 `null`），并配合全路径确定返回检查与不可达代码警告（`W3002`）消灭分支与控制流漏洞。精化类型（如 `type Money = Int(1..=1_000_000_00)`）和 `requires` / `ensures` 契约会在 `vitro test` 中通过 `SplitMix64` 自动进行属性模糊测试，并在 VM 与原生 AOT 二进制中严格执行运行时校验。

4. **确定性体外沙箱与轨迹回放（*In Vitro*）**
   所有外部交互——`io`、`sys_clock`、`fs`、`log`、`json`、`http`、`env`、`hash`、`task` 与自定义 `capability` 句柄——均可通过模块级或测试内联 `mock` 块确定性覆写，并录制为结构化 JSON 轨迹（`--trace-dir`），通过 `vitro replay` 离线复现且完全不触发真实 I/O。

5. **保留注释的规范语法、AST 语义编辑与原生构建**
   `vitro fmt` 在完整保留 `//` 单行与行尾注释的同时保证唯一幂等规范形式（`format(format(x)) == format(x)`）。结构化 JSON 诊断（`--json`）提供错误码（`E0001`、`E1001`–`E1004`、`E2001`–`E2004`、`W3001`–`W3002`）、精确位置与 `add_effect` 修复建议；`vitro edit` 支持基于 AST 的语义改写；`vitro build` 则可将单文件或整个多文件工程直接编译为独立原生可执行文件（支持 `--emit-rust`）。

---

## 语言预览（`.vt`）

节选自 [examples/task_hub/src/service.vt](./examples/task_hub/src/service.vt)（展示跨模块导入、前后置契约、闭包过滤映射与泛型分页结构 `Page<Task>`）：

```text
module service

import models::{Page, Task, make_page, status_label}
import store::{audit_sink, parse_task, record_audit}

pub fn filter_priority(tasks: List<Task>, min_priority: Int) -> List<Task>
  requires min_priority >= 1 && min_priority <= 5
{
  tasks.filter(|t| t.priority >= min_priority)
}

pub fn format_summaries(tasks: List<Task>) -> List<String> {
  tasks.map(|t| "#" + to_string(t.id) + " " + t.title + " [" + status_label(t.status) + "]")
}

pub fn paginate_priority(
  tasks: List<Task>,
  min_priority: Int,
  page_num: Int,
) -> Page<Task>
  requires min_priority >= 1 && min_priority <= 5 && page_num >= 1
  ensures |p| p.page == page_num && p.total >= 0
{
  let matched = filter_priority(tasks, min_priority)
  make_page(matched, matched.len(), page_num)
}
```

---

## 验证闭环与 CLI 工具链

```mermaid
flowchart LR
  New["工程初始化（vitro new）"] --> Agent["Agent 语义编辑（vitro edit / fmt）"]
  Agent --> Check["静态检查（vitro check）"]
  Check --> Query["符号与影响面查询（vitro query）"]
  Query --> Test["VM 单元测试与属性验证（vitro test）"]
  Test --> Replay["确定性轨迹回放（vitro replay）"]
  Replay --> Build["原生二进制构建（vitro build）"]
  Build -->|"结构化 JSON 诊断与轨迹"| Agent
```

### CLI 子命令（共 9 个子命令）

| 命令 | 用途 |
| --- | --- |
| `vitro check [--json] <path...>` | 执行类型、泛型、闭包、副作用（`E2001`）、可变性（`E2004`）、控制流分析（`E2003`/`W3002`）、可见性（`E1003`/`E1004`）与穷尽 `match`（`E2002`）检查 |
| `vitro query [--json] [--impact] <path> [symbol]` | 查询符号精确签名、副作用集合、契约数量、成员列表及调用/类型引用影响面 |
| `vitro run [--json] <path>` | 先执行静态检查，再在确定性 VM 中运行入口 `fn main()`（兼容 `.vt` 文件、`vitro.toml` 与工程目录） |
| `vitro test [--json] [--trace-dir <dir>] <path...>` | 执行带 `mock` 覆写的 `test` 用例及 24 轮 `SplitMix64` 契约属性测试 |
| `vitro replay [--json] [--source <path>] <trace.json>` | 离线确定性回放录制的能力轨迹，并检测执行行为偏移 |
| `vitro build [--emit-rust] [-o <output>] <path>` | 静态检查后 AOT 编译单文件或多文件工程为独立原生可执行文件（或输出生成 Rust 源码） |
| `vitro fmt [--check] <path...>` | 将 `.vt` 文件格式化为保留 `//` 注释的规范写法，或使用 `--check` 在 CI 中校验格式 |
| `vitro edit [--json] <add-effect\|replace-fn\|add-variant> [--dry-run] <file.vt> <target> <value>` | 执行保留注释的 AST 级语义编辑，并自动完成规范格式化与重检 |
| `vitro new <dir>` | 一键创建包含 `vitro.toml`、`src/models.vt` 与 `src/main.vt` 的可运行多文件 Vitro 工程 |

---

## 内建类型、纯函数与标准能力

- **类型**：`Int`、`Float`、`Bool`、`String`、`Unit`、`Option<T>`、`Result<T, E>`、`List<T>`、`Map<K, V>`、`Range`、`Fn(P1, ...) -> R`
- **纯函数与方法**：
  - `assert(cond, msg)`、`to_string(x)`、`min(a, b)`、`max(a, b)`、`parse_int(s)`
  - `String`：`+`、`.len()`、`.contains(s)`、`.starts_with(s)`、`.trim()`、`.to_upper()`、`.to_lower()`、`.split(sep)`、`.replace(from, to)`
  - `List<T>`：`xs[i]`、`.len()`、`.is_empty()`、`.get(i)`、`.push(v)`、`.map(f)`、`.filter(pred)`、`.fold(init, f)`、`.join(sep)`（限 `List<String>`）
  - `Map<K, V>`：`Map::new()`、`m[k]`、`.get(k)`、`.set(k, v)`、`.remove(k)`、`.contains_key(k)`、`.len()`
- **标准能力**（隐式内置注册，可被显式 `capability` 声明扩展或覆写）：
  - `io.println`（`io.write`）
  - `sys_clock.now_ms`（`clock.now`）
  - `fs.read_text`、`fs.exists`（`fs.read`），`fs.write_text`（`fs.write`）
  - `log.info`、`log.warn`（`log.write`）
  - `env.args`、`env.get`（`env.read`）
  - `task.sleep_ms`（`clock.sleep`）
  - `json.stringify_str`、`json.stringify_int`、`json.pair`、`json.object`、`json.parse_object`、`json.get_str`、`json.get_int`（纯函数，0 副作用）
  - `hash.sha256`（纯函数，0 副作用）
  - `http.get`、`http.respond_once`、`http.serve(port, max_requests, handler)`（`net.http`）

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
│   ├── spec-v1.md                    # Vitro v1.0 语言与工具链规范
│   ├── spec-v2.md                    # Vitro v2 语言规范（多文件、泛型、闭包、CFA、标准库）
│   └── cookbook/                     # 10 章中文实战教材与可运行示例
├── examples/
│   ├── hello_service.vt              # 完整可运行单文件服务示例（兼容 VM、原生编译与测试）
│   ├── ledger.vt                     # 账本转账示例（Result、契约、Mock 与单元测试）
│   ├── rate_limit.vt                 # 滑动窗口限流器示例（clock/kv 能力、Mock 与测试）
│   ├── kv_store.vt                   # WAL 日志 KV 状态机示例（枚举穷尽匹配、Mock 与测试）
│   └── task_hub/                     # 旗舰多文件工程示例（vitro.toml + models/store/service/main）
└── crates/
    ├── vitro-syntax/                 # 词法分析器、Span 行列索引、AST、解析器与保留注释格式化器
    ├── vitro-check/                  # 项目加载器、类型/泛型/闭包/CFA/副作用/可见性检查器与查询
    ├── vitro-vm/                     # 多模块确定性 VM、SplitMix64 契约模糊测试器、轨迹录制与回放
    ├── vitro-codegen/                # 多模块 Rust 代码生成与调用 rustc 生成原生 AOT 可执行文件
    ├── vitro-edit/                   # 保留注释的 AST 级语义编辑原语（`add-effect`、`replace-fn`、`add-variant`）
    └── vitro-cli/                    # `vitro` CLI 入口（`check`、`query`、`run`、`test`、`replay`、`build`、`fmt`、`edit`、`new`）
```

详细文档参见 [docs/cookbook/README.md](./docs/cookbook/README.md)、[docs/spec-v2.md](./docs/spec-v2.md)、[docs/spec-v1.md](./docs/spec-v1.md)、[docs/spec-v0.md](./docs/spec-v0.md)、[examples/task_hub/vitro.toml](./examples/task_hub/vitro.toml)、[Cargo.toml](./Cargo.toml)、[examples/hello_service.vt](./examples/hello_service.vt)、[examples/ledger.vt](./examples/ledger.vt)、[examples/rate_limit.vt](./examples/rate_limit.vt)、[examples/kv_store.vt](./examples/kv_store.vt) 与 [README.md](./README.md)。
