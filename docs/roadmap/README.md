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
  P02 --> SYS["0.0.1 系统级跃迁: 云原生标准库、kqueue/epoll、DAP/审计/剖析与 V2 训练"]
```

| 阶段 | 核心定位 | 标志性突破 |
| --- | --- | --- |
| **`v0.1` 原型** | 确立语言定位与静态前端 | 制定四项核心原则（纯 `std` Rust 自举、值语义零生命周期、显式 `effects` 与 `capability`、结构化 JSON 诊断），交付词法/语法分析与前端检查原型及 3 个黄金示例。 |
| **`v1.0` 内核** | 跑通「检查 → 沙箱测试 → 回放 → 编辑 → 编译」闭环 | 新增 `while`/`for`/索引、`mock` 与 `test` 块、确定性沙箱解释器、`SplitMix64` 契约模糊测试、`vitro replay`、AOT 原生编译、`vitro-edit` AST 编辑协议与 8 子命令 CLI。 |
| **`v2.0` 模块与抽象** | 从单文件脚本升级为多文件工程 | 引入 `vitro.toml`、`import`/`pub` 可见性边界、泛型 `<T>`、一等 `Fn` 与闭包、保留注释格式化、`env`/`fs`/`json`/`hash`/`http` 标准库及 `examples/task_hub` 综合工程（`spec-v2.md`）。 |
| **`0.0.1` 独立工具链与生产能力** | 对标工程化后端与高频 Agent 协作 | 先后落地 Cargo 对齐 CLI 与零 `rustc` Bundle、多核结构化并发、Trait/约束泛型/`async`/`await`、P0（JSON Codec/HTTPS/SQLite/PG）、P1（`Arc::make_mut` CoW + 栈式字节码 VM）与 P2（默认方法/关联类型/`dyn Trait`/`vitro lsp`）。 |
| **`0.0.1` 云原生系统栈与训练飞轮** | 覆盖系统级 I/O、可观测/安全审计与模型协同 | 交付 `Bytes`/`ByteBuf`/`bits`、`CancelToken`/`AtomicInt`/`RwCell`、`kqueue`/`epoll` 异步 TCP 反应堆、`crypto`/`tls`/`proto`/`compress`/`regex`/`time`/`otel`/二进制 `fs`/`sys` 与显式 `ffi.unsafe`；完善 22 子命令（`audit`/`profile`/`debug --dap`/`edit batch`/`check --cache`/远程包缓存）、`libvitro_prelude.rlib` 预编译缓存与 V2 QLoRA/GRPO 飞轮。 |

---

## 2. 当前版本边界（`0.0.1` 实事求是声明）

在规划下一阶段需求前，先明确当前 `0.0.1` 已稳定可用与尚未覆盖的边界：

- **已稳定交付**：纯 `std` 零外部依赖编译器与栈式字节码 VM、零 `rustc` Bundle 构建、`--backend native` 增量原生 AOT（含共享预编译 `libvitro_prelude.rlib` 缓存）、多文件包与本地路径 / `url` / `registry` 依赖（含 SHA-256 校验与 `$VITRO_CACHE_DIR/registry/` 缓存）+ `vitro.lock`、结构化并发（`Task`/`Channel`/`recv_timeout`/`parallel_map`/`CancelToken`/`AtomicInt`/`RwCell`）、Trait（含默认方法、关联类型、`dyn Trait`）、`async`/`await` 与 `kqueue`/`epoll` 非阻塞反应堆、云原生系统标准库（`Bytes`/`ByteBuf`/`bits`/`crypto`/`tls`/`proto`/`compress`/`regex`/`time`/`otel`/二进制 `fs`/`sys`/`ffi.unsafe`/JSON Codec/HTTPS/SQLite/PostgreSQL v3）、确定性 `mock`/Trace 回放、22 子命令工具链（含 `audit`/`profile`/`debug --dap`/`check --cache`/`edit batch` 精简 JSON 与 exit-0 契约及 `vitro lsp`）以及 V2 QLoRA/GRPO 训练飞轮。
- **尚未覆盖（当前边界）**：
  1. **包依赖尚未包含完整 SemVer 约束求解器与官方托管公共注册表**：当前已支持 `url`/`registry` 拉取、SHA-256 校验与本地内容寻址缓存，但多版本冲突自动求解与公共托管注册表服务尚未上线；
  2. **原生后端仍经由 Rust/`rustc` 降级**：尽管已通过预编译 `libvitro_prelude.rlib` 与 `-C incremental` 显著提速，冷构建仍依赖本机 `rustc` 工具链，尚未切换到直接机器码后端；
  3. **LSP 跨文件重构与模型推理能力持续打磨**：内置 LSP 尚缺跨文件重命名与全工程引用查找；V2 微调模型在复杂跨能力系统题上的生成稳定性仍有提升空间。

---

## 3. 未来演进路线（Post-`0.0.1` 规划）

| 优先级 | 方向 | 核心目标与预期收益 |
| --- | --- | --- |
| **R1** | **去 `rustc` 直接原生后端（Cranelift / LLVM）** | 用直接 IR/机器码后端替代 `--backend native` 对 `rustc` 的调用，把原生 AOT 编译延迟压低至与 VM 同量级，并彻底移除生产构建对 Rust 工具链的运行时依赖。 |
| **R2** | **完整 SemVer 约束求解器与官方公共注册表服务** | 在现有 `vitro.toml`、`vitro.lock` 与 `url`/`registry` 内容寻址缓存之上，构建完整语义版本（SemVer）冲突求解器、签名校验与集中式/联邦托管注册表服务端。 |
| **R3** | **LSP 跨文件重命名与全工程引用查找** | 为 `vitro lsp` 补齐 `textDocument/rename`、全工程 `textDocument/references`、语义高亮与跨模块诊断关联，支撑中大型团队 IDE 重构体验。 |
| **R4** | **V3 / Qwen4 模型训练迭代** | 基于 `config_v2.json` 规划的下一代基座（如 `Qwen4-35B-A3B`）迭代 V3 数据飞轮与 RLVR 奖励策略，重点突破多能力组合、协议编解码与复杂系统级测试一次通过率。 |
