# Vitro 需求与演进路线图

本板块记录 Vitro 语言与工具链从早期原型走向 `0.0.1` 完整工程版本的演进脉络、每次迭代的需求动机与交付边界，以及面向下一阶段的发展规划。

> 详细迭代记录请查看：[0.0.1 迭代全记录](./0.0.1-iterations.md) · 架构设计见 [架构设计总览](../architecture/README.md) · 当前语言规范见 [spec-v2.md](../architecture/spec-v2.md)

---

## 1. 历史演进总览（`v0.1` → `v1.0` → `0.0.1`）

```mermaid
flowchart LR
  V0["v0.1 原型前端"] --> V1["v1.0 单文件完整内核与 VM/AOT"]
  V1 --> V2["v2.0 多文件模块、泛型与闭包"]
  V2 --> R001["0.0.1 基线: Cargo CLI 与零 rustc Bundle"]
  R001 --> CONC["0.0.1 并发扩展: Task / Channel / parallel_map"]
  CONC --> TRAIT["0.0.1 Trait 接口与 async/await 反应堆"]
  TRAIT --> P02["0.0.1 P0-P2: 生产级 I/O、CoW 字节码 VM、dyn Trait 与 LSP"]
```

| 阶段 | 核心定位 | 标志性突破 |
| --- | --- | --- |
| **`v0.1` 原型** | 确立语言定位与静态前端 | 制定四项核心原则（纯 `std` Rust 自举、值语义零生命周期、显式 `effects` 与 `capability`、结构化 JSON 诊断），交付词法/语法分析与前端检查原型及 3 个黄金示例。 |
| **`v1.0` 内核** | 跑通「检查 → 沙箱测试 → 回放 → 编辑 → 编译」闭环 | 新增 `while`/`for`/索引、`mock` 与 `test` 块、确定性沙箱解释器、`SplitMix64` 契约模糊测试、`vitro replay`、AOT 原生编译、`vitro-edit` AST 编辑协议与 8 子命令 CLI。 |
| **`v2.0` 模块与抽象** | 从单文件脚本升级为多文件工程 | 引入 `vitro.toml`、`import`/`pub` 可见性边界、泛型 `<T>`、一等公民 `Fn` 与闭包、保留注释格式化、`env`/`fs`/`json`/`hash`/`http` 标准库及 `examples/task_hub` + Cookbook 1–10 章。 |
| **`0.0.1` 独立工具链与生产能力** | 对标工程化后端与高频 Agent 协作 | 先后落地 Cargo 对齐 19 子命令 CLI 与零 `rustc` Bundle、多核结构化并发、Trait/约束泛型/`async`/`await`、P0（JSON Codec/HTTPS/SQLite/PG）、P1（`Arc::make_mut` CoW + 栈式字节码 VM）与 P2（默认方法/关联类型/`dyn Trait`/`vitro lsp`）。 |

---

## 2. 当前版本边界（`0.0.1` 实事求是声明）

在规划下一阶段需求前，先明确当前 `0.0.1` 已稳定可用与尚未覆盖的边界：

- **已稳定交付**：纯 `std` 零外部依赖编译器与字节码 VM、零 `rustc` Bundle 构建、`--backend native` 原生 AOT、多文件包与本地路径依赖 + `vitro.lock`、结构化并发（`Task`/`Channel`/`parallel_map`）、Trait（含默认方法、关联类型、`dyn Trait`）、`async`/`await` 与 `async_io` 反应堆、JSON Codec / HTTPS / SQLite / PostgreSQL v3、确定性 `mock`/Trace 回放、`vitro edit` 与内置 `vitro lsp`。
- **尚未覆盖（当前边界）**：
  1. **仅支持本地路径依赖**：`vitro.toml` 当前通过 `{ path = "..." }` 与 `vitro.lock` 管理本地包，尚无远程包仓库与语义版本求解器；
  2. **原生后端仍经由 Rust/`rustc` 降级**：`--backend native` 依赖本机 `rustc` 编译生成的 Rust 代码，大工程冷编译耗时（数百毫秒）仍高于直接机器码生成；
  3. **语言底层交互与生态规模**：暂未开放通用 C FFI ABI 与 `unsafe` 底层内存块，标准库与外部生态仍处于早期自举阶段。

---

## 3. 未来演进路线（Post-`0.0.1` 规划）

| 优先级 | 方向 | 核心目标与预期收益 |
| --- | --- | --- |
| **R1** | **精简 Agent 工具协议输出与退出码契约** | 根据 Cookbook 第 11 章场景 5（`pi + glm-5.3-flash`）真实实测暴露的摩擦点，为 `vitro edit --json` 增加精简 diff/摘要输出模式并区分“编辑已落盘但存在待修诊断”的退出码，显著降低 AI Agent 轮次与 Token 消耗。 |
| **R2** | **包注册表与版本管理生态** | 在现有 `vitro.toml` / `vitro.lock`（`sha256:` 校验和）基础上，设计集中式/联邦包索引协议、版本约束解析（SemVer）与签名校验，支撑跨团队复用。 |
| **R3** | **去 `rustc` 直接原生后端（Cranelift / LLVM）** | 用直接 IR/机器码后端替代 `--backend native` 对 `rustc` 的调用，把原生 AOT 编译延迟压低至与 VM 同量级，并彻底移除生产构建对 Rust 工具链的运行时依赖。 |
| **R4** | **受控 C FFI 与系统互操作** | 在不破坏显式 `effects` 边界的前提下，设计带有显式能力标识（如 `effects [ffi.unsafe]`）的 C ABI 外部函数绑定机制，便于对接成熟加密硬件库、数据库原生驱动与系统库。 |
| **R5** | **标准库、LSP 与调试体验深化** | 扩充正则、压缩、增量编译缓存、LSP 重命名/引用查找/语义高亮，以及更丰富的内置基准与示例模板库。 |
