# Vitro 文档中心

欢迎查阅 **Vitro `0.0.1`** 文档中心！本目录按研发与使用场景划分为四个核心板块，涵盖**需求迭代**、**架构设计**、**实战指南（Cookbook）**与**用户文档**。

> 返回项目主自述：[中文](../README.zh-CN.md) | [English](../README.md) · 版本变更记录：[CHANGELOG.md](../CHANGELOG.md)

---

## 文档导航总览

| 板块 | 目录 | 面向读者 | 核心内容 |
| --- | --- | --- | --- |
| **需求迭代** | [roadmap/](./roadmap/README.md) | 贡献者、架构师、关注演进方向的开发者 | 版本演进路线、`0.0.1` 各里程碑动机与交付边界、未来规划 |
| **架构设计** | [architecture/](./architecture/README.md) | 编译器/虚拟机开发者、安全审计与工具链集成方 | 6 个纯 `std` Crate 分层、前端检查/缓存/审计、字节码 VM 与原生 AOT 双后端、沙箱、LSP 与 DAP |
| **Cookbook** | [cookbook/](./cookbook/README.md) | 系统与后端工程师、希望系统学习 Vitro 的开发者 | 13 章主题化完整实战教材、多语言基准横评实测与云原生系统服务剖析 |
| **用户文档** | [guide/](./guide/README.md) | 日常使用者与 AI Coding Agent 集成方 | 安装与快速上手、22 子命令 CLI 手册、标准库类型参考与 Agent 工作流 |

---

## 各板块详细索引

### 1. 需求迭代（`roadmap/`）

- [需求与演进路线图](./roadmap/README.md)：从 `v0.1` 原型、`v1.0` 单文件沙箱内核到 `0.0.1` 多文件工程、结构化并发、Trait/异步、P0–P2 与云原生系统级标准库的全景演进，以及后续直接原生后端、SemVer 公共注册表与 LSP 跨文件重构规划。
- [0.0.1 迭代记录](./roadmap/0.0.1-iterations.md)：按真实交付里程碑（含里程碑 7 系统级标准库、`kqueue`/`epoll` 反应堆、DAP/审计/剖析工具链与 V2 模型训练飞轮）记录演进动机、交付范围与已知边界。

### 2. 架构设计（`architecture/`）

- [架构设计总览](./architecture/README.md)：Vitro `0.0.1` 编译器与运行时整体架构、6 个零外部依赖纯 `std` Crate 划分、前端检查/缓存/审计流水线、Bundle 字节码 VM 与 `libvitro_prelude.rlib` 原生 AOT 双后端、确定性能力沙箱与回放、`vitro-edit` 批量语义编辑协议、`vitro lsp` 与 `vitro debug --dap`。
- [Vitro 0.0.1 语言规范（spec-v2）](./architecture/spec-v2.md)：当前核心规范，定义多文件模块与 `vitro.toml` / `vitro.lock`、泛型与闭包、控制流分析（CFA）、Trait 与 `async`/`await`、云原生系统栈与生产级 I/O、CoW 字节码 VM 与 22 子命令工具链。
- [Vitro v1.0 语言规范（spec-v1）](./architecture/spec-v1.md)：单文件完整内核规范，定义精化类型与契约验证、`mock`/`test` 沙箱、轨迹回放与 AST 语义编辑。
- [Vitro v0.1 原型规范（spec-v0）](./architecture/spec-v0.md)：早期 Phase 0/1 核心设计决策、最小语法内核与机器原生 JSON 诊断协议。

### 3. 实战指南（`cookbook/`）

- [《Vitro 实战指南》总目录](./cookbook/README.md)：包含设计理念对照、学习路径及四部分 13 章主题索引。
  - **第一部分・语言内核与安全抽象**：[第 1 章 起步与 CLI 工具链](./cookbook/01-getting-started.md) · [第 2 章 语法、值语义与集合](./cookbook/02-syntax-and-types.md) · [第 3 章 代数类型与匹配](./cookbook/03-algebraic-types-and-matching.md) · [第 4 章 泛型、Trait 接口与闭包](./cookbook/04-generics-traits-and-closures.md)
  - **第二部分・副作用、契约与测试沙箱**：[第 5 章 显式副作用与能力边界](./cookbook/05-effects-and-capabilities.md) · [第 6 章 精化类型与前后置契约](./cookbook/06-contracts-and-refinements.md) · [第 7 章 *In Vitro* 沙箱：Mock 与轨迹回放](./cookbook/07-testing-mocking-and-replay.md)
  - **第三部分・工程、并发与云原生系统库**：[第 8 章 多文件工程、包缓存与生产级数据 I/O](./cookbook/08-modules-packages-and-data-io.md) · [第 9 章 结构化并发与异步反应堆](./cookbook/09-concurrency-and-async-reactor.md) · [第 10 章 云原生系统标准库与显式 FFI 互操作](./cookbook/10-systems-stdlib-and-interop.md)
  - **第四部分・后端性能、工具链与综合实战**：[第 11 章 五语言实测横评](./cookbook/11-backend-benchmark-comparison.md) · [第 12 章 双后端构建、DAP 调试剖析与 Agent 协同](./cookbook/12-toolchain-debug-and-agent-workflow.md) · [第 13 章 综合实战：系统级服务群剖析](./cookbook/13-capstone-systems-services.md)

### 4. 用户文档（`guide/`）

- [用户指南与快速上手](./guide/README.md)：独立安装步骤与 60 秒 Cargo 对齐工作流（以及 13 章 Cookbook 衔接入口）。
- [CLI 命令与工程配置参考](./guide/cli-reference.md)：全部 22 个子命令参数说明（含 `audit`、`profile`、`debug --dap`、`check --cache`、`edit batch`）、`vitro.toml` / `vitro.lock` 与 `target/` 目录结构。
- [内建类型与标准能力参考](./guide/stdlib-and-types.md)：核心内建类型、纯方法与 `Bytes`/`ByteBuf`/`bits`/`crypto`/`tls`/`proto`/`compress`/`regex`/`time`/`otel`/`tcp`/`fs`/`sys`/`ffi`/`http`/`sqlite`/`pg`/`task`/`async_io` 等完整标准能力清单。
- [AI Coding Agent 集成指南](./guide/agent-integration.md)：[SKILL.md](../skills/vitro/SKILL.md)、`--json` 诊断协议、`vitro query --impact`、`vitro edit batch`、`vitro audit`、`vitro replay` 与 `vitro lsp --stdio` 实战配合。
