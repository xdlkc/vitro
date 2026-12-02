# Vitro

[English](./README.md) | 简体中文

> **当前状态：Vitro 0.0.1** —— 提供完整的 Cargo 对齐独立工具链（19 个子命令，含内置 `vitro lsp`）、`vitro.toml` `[dependencies]` 与 `vitro.lock`、基于栈式字节码 VM 与 `Arc::make_mut` 写时复制（CoW）集合的零 `rustc` 默认打包后端（`--backend bundle`）与可选原生 AOT 编译（`--backend native`）、`target/debug` 与 `target/release` 构建目录布局、多文件 `import`/`pub` 模块系统、泛型与 Trait 接口（`trait`/`impl`/默认方法/关联类型/`dyn Trait`）、一等公民 `Fn` 闭包、结构化并发（`Task<T>`、`Channel<T>`、`task.parallel_map`、并发 `http.serve`）、异步 I/O（`async`/`await`、`Future<T>`、`async_io`）、结构化 JSON 编解码（`encode`/`decode::<T>`）、HTTPS `http.request`、嵌入式 SQLite 与纯 `std` PostgreSQL v3、控制流与不可达分析（`W3002`）、保留注释格式化器、带种子属性契约测试器、轨迹回放以及 AST 级语义编辑协议；底层自举编译器由 6 个纯 `std` Rust crate 实现（`edition = "2024"`，零外部依赖）。

**Vitro** 是一门专为 AI Coding Agent 设计的后端与系统编程语言——核心追求**透明的局部可推理性、显式副作用、一等公民契约、毫秒级增量验证、确定性沙箱回放以及极速独立打包或原生编译**。

项目名源自拉丁语 *vitrum*（玻璃）与 *in vitro*（体外受控、可观测的实验）：所有副作用都在函数边界清晰透明地呈现，每一次故障都可以在受控沙箱中确定性复现。

> **定位与非目标（Scope & Non-Goals）**：
> - Vitro 面向高可靠后端服务、存储与网络基础设施、CLI 工具、解析器及系统组件。
> - Rust **仅作为编译器与 VM 工具链的自举宿主语言**；安装完成后，`vitro` 是独立的 Cargo 对齐工具链，其默认 `vitro build`（`--backend bundle`）在构建与运行阶段均**不依赖 `rustc`**。
> - Vitro **不是**动态胶水脚本语言，**不是** LLM 编排框架，也**不会**为了追求隐式语法糖或元编程黑魔法而牺牲局部可推理性。

---

## 文档与实战教材

- **[《Vitro 实战指南》（中文教程）](./docs/cookbook/README.md)** —— 共 14 章，涵盖基础语法、代数类型、泛型与闭包、显式副作用、精化契约、*In Vitro* 沙箱回放、多文件工程与标准库、打包与原生构建、`task_hub` 综合实战、[第 11 章：后端语言深度横评与实测基准报告](./docs/cookbook/11-backend-benchmark-comparison.md)、[第 12 章：结构化并发、多核并行与消息通道](./docs/cookbook/12-concurrency.md)、[第 13 章：Trait 接口、约束泛型与 `async`/`await` 异步 I/O](./docs/cookbook/13-traits-and-async-io.md) 与 [第 14 章：生产级 I/O、CoW 虚拟机、`dyn Trait` 与 `vitro lsp`](./docs/cookbook/14-production-io-cow-and-lsp.md)。
- **[Vitro 0.0.1 语言规范](./docs/spec-v2.md)** —— 完整定义 `0.0.1` 的多文件工程（`vitro.toml` `[dependencies]`、`vitro.lock`、`import`/`pub`）、泛型与 Trait 接口（默认方法、关联类型、`dyn Trait`）、`Fn` 闭包、`Task<T>`/`Channel<T>`/`task.parallel_map` 并发原语、`async`/`await`/`Future<T>`/`async_io`、结构化 `json`/`http`/`sqlite`/`pg`、CoW 栈式字节码 VM、控制流分析（`W3002`）、保留注释格式化以及 19 个 CLI 子命令（含 `vitro lsp`）。
- 历史版本规范：[Vitro v1.0 语言规范](./docs/spec-v1.md) | [Vitro v0.1 语言规范](./docs/spec-v0.md)。

---

## 快速开始

### 1. 一次性安装 `vitro`

从源码首次自举安装 `vitro` 需本地具备 Rust 工具链（`cargo` / `rustc`，Edition 2024）：

```bash
export PATH="$HOME/.cargo/bin:$PATH"

# 运行工作区单元测试与端到端测试
cargo test --workspace

# 安装独立的 vitro CLI 并部署到 $HOME/.vitro/bin
cargo install --path crates/vitro-cli --force
mkdir -p "$HOME/.vitro/bin" && cp "$HOME/.cargo/bin/vitro" "$HOME/.vitro/bin/vitro"
export PATH="$HOME/.vitro/bin:$PATH"

vitro --version
# vitro 0.0.1
```

安装完成后，日常 Vitro 开发全部直接使用 `vitro` 命令本身（无需再套用 `cargo run`），且默认的 `vitro build` 完全不需要调用 `rustc`。

### 2. Cargo 对齐工程工作流

```bash
# 1. 创建可运行的多文件工程（vitro.toml version = "0.0.1" + src/ + .gitignore）
vitro new target/my_app
vitro check target/my_app

# 或在已有目录中就地初始化（例如 mkdir -p dir && vitro init dir）
mkdir -p target/existing_app && vitro init target/existing_app

# 2. 添加本地路径依赖（自动更新 vitro.toml [dependencies] 并生成 vitro.lock）
cd target/my_app
vitro add shared_lib --path ../existing_app
vitro tree
vitro metadata --json
cd ../..

# 3. 静态检查全部示例（同时覆盖独立 .vt 文件与多文件 `examples/task_hub` 工程）
vitro check examples/

# 4. 查询符号签名、影响面引用关系，并生成 Markdown API 文档（target/doc/）
vitro query --json examples/ledger.vt transfer
vitro query --impact examples/task_hub/src/models.vt Task
vitro doc examples/task_hub

# 5. 运行单元测试 + 24 轮确定性种子契约属性测试
vitro test examples/

# 6. 在确定性 VM 中运行多文件工程（支持通过 `-- <args...>` 透传参数给 env.args()）
vitro run examples/task_hub -- --env prod

# 7. 默认打包构建（--backend bundle，零 rustc 依赖）-> 输出至 target/debug/ 与 target/release/
vitro build examples/task_hub
./examples/task_hub/target/debug/task_hub

# 可选：显式指定 --backend native 调用 rustc -O 生成原生 AOT 二进制
vitro build --release --backend native examples/task_hub
./examples/task_hub/target/release/task_hub

# 8. 检查保留注释的规范格式、预览 AST 语义编辑（dry-run）或清理 target/
vitro fmt --check examples/
vitro edit --json add-effect --dry-run examples/hello_service.vt main io.write
vitro clean target/my_app
```

---

## 核心设计原则

1. **极致的局部可推理性（零魔法）**
   没有隐式类型转换，没有隐藏的全局可变状态，没有依赖目录或命名约定的自动装配，也没有难以展开的黑盒宏。函数必须在签名中显式声明所需能力与副作用（`effects [...]`），让 Agent 无需顺着调用链翻阅大量文件，就能准确掌握 I/O、网络或状态变更边界。

2. **多文件包管理、路径依赖与可见性（`0.0.1`）**
   通过 [vitro.toml](./examples/task_hub/vitro.toml)（`version = "0.0.1"`）、`[dependencies]`（`dep = { path = "../dep" }`）、确定性 `vitro.lock`（记录 `sha256:` 内容校验和）、`import`（模块导入、具名导入 `{A, B}`、通配导入 `*`）与 `pub` 可见性边界（`E1003` 循环导入检测、`E1004` 私有符号访问拦截）清晰组织工程。支持在 `struct` / `enum` / `type` / `fn` 上使用 `<T>` 自定义泛型、一等公民 `Fn(A) -> B` 函数值以及 `List.{map, filter, fold, join}` 管道，同时完全免除手动生命周期标注。

3. **一等公民契约、控制流分析与代数类型**
   原生提供代数数据类型（`enum` / `struct`）、穷尽 `match` 模式匹配以及显式的 `Option<T>` / `Result<T, E>`（彻底消除 `null`），并配合全路径确定返回检查与不可达代码警告（`W3002`）消灭分支与控制流漏洞。精化类型（如 `type Money = Int(1..=1_000_000_00)`）和 `requires` / `ensures` 契约会在 `vitro test` 中通过 `SplitMix64` 自动进行属性模糊测试，并在 VM/Bundle 与原生 AOT 二进制中严格执行运行时校验。

4. **确定性体外沙箱与轨迹回放（*In Vitro*）**
   所有外部交互——`io`、`sys_clock`、`fs`、`log`、`json`、`http`、`env`、`hash`、`task` 与自定义 `capability` 句柄——均可通过模块级或测试内联 `mock` 块确定性覆写，并录制为结构化 JSON 轨迹（`--trace-dir`），通过 `vitro replay` 离线复现且完全不触发真实 I/O。

5. **零 `rustc` 打包可执行文件与可选原生 AOT 编译**
   `vitro fmt` 在完整保留 `//` 单行与行尾注释的同时保证唯一幂等规范形式（`format(format(x)) == format(x)`）。结构化 JSON 诊断（`--json`）提供错误码（`E0001`、`E1001`–`E1004`、`E2001`–`E2004`、`W3001`–`W3002`）、精确位置与 `add_effect` 修复建议；`vitro edit` 支持基于 AST 的语义改写。`vitro build` 默认使用 `--backend bundle` 生成自包含可执行 Bundle（输出到 `target/debug/<pkg>` 或 `--release` 下的 `target/release/<pkg>`，通过 `vitro __exec` 运行，构建与运行均无需 `rustc`）；需要极致机器码性能时可显式指定 `--backend native`（支持 `--emit-rust` 预览生成源码）。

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

## 验证闭环与 Cargo 对齐 CLI

```mermaid
flowchart LR
  New["工程初始化（vitro new / init）"] --> Deps["依赖管理（vitro add / remove / tree）"]
  Deps --> Agent["语义编辑与格式（vitro edit / fmt）"]
  Agent --> Check["静态检查（vitro check）"]
  Check --> Query["查询与文档（vitro query / doc / metadata）"]
  Query --> Test["VM 与契约测试（vitro test）"]
  Test --> Replay["确定性轨迹回放（vitro replay）"]
  Replay --> Build["打包或原生构建（vitro build / install）"]
  Build -->|"结构化 JSON 诊断与轨迹"| Agent
```

### CLI 子命令（共 19 个 Cargo 对齐与开发辅助子命令）

在包含 `vitro.toml` 的目录中执行检查、构建或查询类命令时，省略路径参数默认作用于当前目录 `.`。

| 命令 | 用途 |
| --- | --- |
| `vitro new <dir>` | 一键创建包含 `vitro.toml`（`0.0.1`）、`src/models.vt`、`src/main.vt` 与 `.gitignore` 的多文件工程 |
| `vitro init [dir]` | 在已有目录（默认 `.`）初始化 `vitro.toml`（`0.0.1`）与 `src/main.vt`（不覆盖已存在的 `src/main.vt`） |
| `vitro add <name> --path <dir>` | 校验目标目录存在 `vitro.toml`，写入当前工程 `[dependencies]` 并重新生成 `vitro.lock` |
| `vitro remove <name>` | 从 `./vitro.toml` 移除指定依赖并同步更新 `vitro.lock` |
| `vitro check [--json] [path...]` | 执行类型、泛型、闭包、副作用（`E2001`）、可变性（`E2004`）、控制流分析（`E2003`/`W3002`）、可见性（`E1003`/`E1004`）与穷尽 `match`（`E2002`）检查 |
| `vitro build [--release] [--backend bundle\|native] [--emit-rust] [-o <output>] [path]` | 静态检查后构建至 `target/debug/<pkg>` 或 `target/release/<pkg>`（默认 `bundle` 无需 `rustc`；`native` 通过 `rustc -O` 编译） |
| `vitro run [--release] [--json] [path] [-- <args...>]` | 静态检查后在确定性 VM 中运行 `fn main()`，并将 `-- <args...>` 透传给 `env.args()` |
| `vitro test [--json] [--trace-dir <dir>] [path...]` | 执行带 `mock` 覆写的 `test` 用例及 24 轮 `SplitMix64` 契约属性测试 |
| `vitro replay [--json] [--source <path>] <trace.json>` | 离线确定性回放录制的能力轨迹，并检测执行行为偏移 |
| `vitro fmt [--check] [path...]` | 将 `.vt` 文件格式化为保留 `//` 注释的规范写法，或使用 `--check` 在 CI 中校验格式 |
| `vitro query [--json] [--impact] [path] [symbol]` | 查询符号精确签名、副作用集合、契约数量、成员列表及调用/类型引用影响面 |
| `vitro edit [--json] <add-effect\|replace-fn\|add-variant> [--dry-run] <file.vt> <target> <value>` | 执行保留注释的 AST 级语义编辑，并自动完成规范格式化与重检 |
| `vitro doc [-o <dir>] [path]` | 提取 `pub` 导出项、前置注释、签名、副作用与契约，生成 Markdown API 文档至 `target/doc/`（或 `-o <dir>`） |
| `vitro tree [--json] [path]` | 输出包依赖与模块导入树（类似 `cargo tree`） |
| `vitro metadata [--json] [path]` | 输出包清单、依赖、已解析模块与入口元信息（类似 `cargo metadata`） |
| `vitro clean [path]` | 清理工程 `target/` 构建输出目录（类似 `cargo clean`） |
| `vitro install [--backend bundle\|native] [--root <dir>] [path]` | 构建并安装可执行产物到 `<root>/bin/<name>`（默认 `$HOME/.vitro`） |
| `vitro uninstall [--root <dir>] <name>` | 从 `<root>/bin/<name>` 卸载已安装二进制（默认 `$HOME/.vitro`） |
| `vitro lsp [--stdio]` | 启动纯 `std` JSON-RPC 2.0 stdio 语言服务器协议（LSP）服务端 |

### 工程清单、锁文件与 `target/` 目录布局

- **`vitro.toml`**：声明 `[package]`（`name`、默认 `"0.0.1"` 的 `version`、默认 `"src/main.vt"` 的 `entry`）以及可选 `[dependencies]`（`dep = { path = "../dep" }` 或 `dep = "../dep"`），按 `src/<submod>.vt`、`src/lib.vt`、`src/main.vt` 传递解析依赖。
- **`vitro.lock`**：由 `vitro add` / `vitro remove` 自动维护，包含 `version = 1` 与多个 `[[package]]` 块，记录依赖的 `name`、`version`、`path` 及基于全部 `.vt` 文件生成的确定性 `checksum = "sha256:..."`。
- **`target/`**：构建产物与 Cargo 保持一致——默认调试构建输出 `target/debug/<pkg>`，`--release` 输出 `target/release/<pkg>`，`vitro doc` 输出到 `target/doc/`。

---

## 内建类型、纯函数与标准能力

- **类型**：`Int`、`Float`、`Bool`、`String`、`Unit`、`Option<T>`、`Result<T, E>`、`List<T>`、`Map<K, V>`、`Range`、`Fn(P1, ...) -> R`、`Task<T>`、`Channel<T>`、`Future<T>`、`dyn Trait`
- **纯函数与方法**：
  - `assert(cond, msg)`、`to_string(x)`、`min(a, b)`、`max(a, b)`、`parse_int(s)`
  - `String`：`+`、`.len()`、`.contains(s)`、`.starts_with(s)`、`.trim()`、`.to_upper()`、`.to_lower()`、`.split(sep)`、`.replace(from, to)`
  - `List<T>`（`Arc::make_mut` CoW）：`xs[i]`、`.len()`、`.is_empty()`、`.get(i)`、`.push(v)`、`.map(f)`、`.filter(pred)`、`.fold(init, f)`、`.join(sep)`（限 `List<String>`）
  - `Map<K, V>`（`Arc::make_mut` CoW）：`Map::new()`、`m[k]`、`.get(k)`、`.set(k, v)`、`.remove(k)`、`.contains_key(k)`、`.len()`
  - `Task<T>` / `Channel<T>` / `Future<T>`：`task.join() -> Result<T, String>`、`Channel::new()`、`.send(v)`、`.recv()`、`.try_recv()`、`.close()`、`fut.await`、`fut.is_ready()`
- **标准能力**（隐式内置注册，可被显式 `capability` 声明扩展或覆写）：
  - `io.println`（`io.write`）
  - `sys_clock.now_ms`（`clock.now`）
  - `fs.read_text`、`fs.exists`（`fs.read`），`fs.write_text`（`fs.write`）
  - `log.info`、`log.warn`（`log.write`）
  - `env.args`、`env.get`（`env.read`）
  - `task.sleep_ms`（`clock.sleep`）、`task.spawn`、`task.parallel_map`（`task.spawn`）
  - `async_io.sleep_ms`、`yield_now`、`read_text`、`write_text`、`http_get`、`http_post`、`http_request`、`http_serve`、`join_all`、`race`、`block_on`（`async.io`）
  - `json.encode`、`json.encode_pretty`、`json.decode::<T>`、`json.stringify_str`、`json.stringify_int`、`json.pair`、`json.object`、`json.parse_object`、`json.parse_list`、`json.get_str`、`json.get_int`、`json.get_bool`、`json.get_float`、`json.get_path`（纯函数，0 副作用）
  - `hash.sha256`（纯函数，0 副作用）
  - `http.get`、`http.post`、`http.request`、`http.respond_once`、`http.serve(port, max_requests, handler)`（支持 HTTPS 与每连接独立 OS 线程并发处理）
  - `sqlite.query`、`sqlite.query_params`（`db.read`），`sqlite.exec`、`sqlite.exec_params`（`db.write`）
  - `pg.query`、`pg.query_params`（`db.read`），`pg.exec`、`pg.exec_params`（`db.write`，纯 `std` Wire Protocol v3.0）

---

## 仓库结构

```text
vitro/
├── Cargo.toml                        # Rust 自举工作区配置（version = "0.0.1"，Edition 2024，零外部依赖）
├── .gitignore                        # Git 忽略规则
├── README.md                         # 英文项目说明
├── README.zh-CN.md                   # 简体中文项目说明（本文件）
├── docs/
│   ├── spec-v0.md                    # 初版 Phase 0/1 语言规范
│   ├── spec-v1.md                    # Vitro v1.0 语言与工具链规范
│   ├── spec-v2.md                    # Vitro 0.0.1 语言与工具链规范
│   └── cookbook/                     # 中文实战教材与可运行示例
├── skills/
│   └── vitro/SKILL.md                # 面向 AI Coding Agent 的便携 Vitro 0.0.1 Skill
├── examples/
│   ├── hello_service.vt              # 完整可运行单文件服务示例（兼容 VM、Bundle/原生构建与测试）
│   ├── ledger.vt                     # 账本转账示例（Result、契约、Mock 与单元测试）
│   ├── rate_limit.vt                 # 滑动窗口限流器示例（clock/kv 能力、Mock 与测试）
│   ├── kv_store.vt                   # WAL 日志 KV 状态机示例（枚举穷尽匹配、Mock 与测试）
│   ├── concurrent_pipeline.vt        # 多核并发管线示例（`task.parallel_map`、`task.spawn`、`Channel<T>`）
│   ├── traits_and_async.vt           # Trait 接口、约束泛型（`<T: ...>`）、`async fn`/`.await` 与 `async_io` 示例
│   ├── p0_p2_showcase.vt             # P0–P2 综合示例（JSON 编解码、SQLite、CoW 集合、默认方法、关联类型与 `dyn Trait`）
│   └── task_hub/                     # 旗舰多文件工程示例（vitro.toml + models/store/service/main）
└── crates/
    ├── vitro-syntax/                 # 词法分析器、Span 行列索引、AST、解析器与保留注释格式化器
    ├── vitro-check/                  # 项目与依赖加载器、锁文件、类型/CFA/副作用/可见性检查器与查询
    ├── vitro-vm/                     # 多模块栈式字节码 VM、CoW 集合、零 Rust Bundle 运行时与轨迹回放
    ├── vitro-codegen/                # 多模块 Rust 代码生成（CoW、Trait、dyn Trait）与可选原生 AOT 编译
    ├── vitro-edit/                   # 保留注释的 AST 级语义编辑原语（`add-effect`、`replace-fn`、`add-variant`）
    └── vitro-cli/                    # 独立 Cargo 对齐 `vitro` CLI（19 个子命令含 `vitro lsp` + `__exec` Bundle 执行器）
```

详细文档参见 [skills/vitro/SKILL.md](./skills/vitro/SKILL.md)、[docs/cookbook/README.md](./docs/cookbook/README.md)、[docs/cookbook/14-production-io-cow-and-lsp.md](./docs/cookbook/14-production-io-cow-and-lsp.md)、[docs/spec-v2.md](./docs/spec-v2.md)、[docs/spec-v1.md](./docs/spec-v1.md)、[docs/spec-v0.md](./docs/spec-v0.md)、[examples/task_hub/vitro.toml](./examples/task_hub/vitro.toml)、[Cargo.toml](./Cargo.toml)、[examples/hello_service.vt](./examples/hello_service.vt)、[examples/ledger.vt](./examples/ledger.vt)、[examples/rate_limit.vt](./examples/rate_limit.vt)、[examples/kv_store.vt](./examples/kv_store.vt)、[examples/concurrent_pipeline.vt](./examples/concurrent_pipeline.vt)、[examples/traits_and_async.vt](./examples/traits_and_async.vt)、[examples/p0_p2_showcase.vt](./examples/p0_p2_showcase.vt) 与 [README.md](./README.md)。
