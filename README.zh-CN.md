# Vitro

[English](./README.md) | 简体中文

**Vitro（`0.0.1`）** 是一门从零为 AI Coding Agent 设计的开源后端与系统编程语言——核心追求**透明的局部可推理性、显式副作用、一等公民契约、毫秒级增量验证以及确定性离线回放**。

项目名源自拉丁语 *vitrum*（玻璃）与 *in vitro*（体外受控、可观测的实验）：所有外部能力都在函数签名边界清晰透明地呈现，每一次故障都可以在受控沙箱中确定性复现。

> **定位与非目标（Scope & Non-Goals）**
> - Vitro 面向高可靠后端服务、存储与网络基础设施、CLI 工具、解析器及系统组件。
> - Rust **仅作为编译器与 VM 工具链的自举宿主语言**；安装完成后，`vitro` 作为独立工具链运行，其默认构建模式（`--backend bundle`）在构建与运行阶段均**不依赖 `rustc`**。
> - Vitro **不是**动态胶水脚本语言，**不是** LLM 编排框架，也**不会**为了隐式语法糖或元编程黑魔法而牺牲局部可推理性。

---

## 为什么要新造一门语言？

主流编程语言诞生于面向人类工程习惯的数十年演进——它们优化代码简写、依赖开发者大脑对大型代码库的长期记忆缓存、约定优于配置的隐式装配，或要求手写精细的底层内存所有权证明。当 AI Coding Agent 以高频率的“读取—修改—验证”闭环介入软件研发时，会直接撞上四堵结构性摩擦墙：

1. **不可见的副作用**：文件读写、网络请求、数据库变更与系统时钟访问往往深埋在多层调用链之中；Agent 若不顺着调用链翻遍几十个文件，根本无法判断修改或调用一个函数是否安全。
2. **非局部的推理成本**：隐式类型转换、`null` 空指针隐患、隐藏的全局可变状态、难以展开的黑盒宏、复杂的所有权/生命周期解谜以及依赖注解的自动装配，都会摧毁“只看当前函数就能准确推理”的能力。
3. **过慢或充满噪音的验证闭环**：传统原生编译工具链在每次微调后动辄带来数秒级反馈延迟；而动态语言则把大量类型错误和边界违规留到运行时才爆发。
4. **不可控的外部依赖**：一旦故障耦合了真实时钟、网络、文件系统或远端数据库，自动复现成本极高，Agent 最终面对的是飘忽不定的错误日志，而非可稳定重现的最小反例。

提示词工程本身无法消除语言层面的歧义。Vitro 选择从语言设计的第一性原理出发，把**面向机器可验证的透明性**作为整个语言与工具链的基石。

---

## Vitro 的核心理念：为 Agent 而生

Vitro 通过五项相互咬合的设计支柱，把“猜上下文”变成“看边界即确定”：

1. **透明的局部可推理性**
   没有隐式类型转换，没有 `null`（由显式 `Option` 与 `Result` 取代），没有隐藏的全局可变状态，也没有黑盒宏展开。阅读单个函数签名，Agent 即可掌握完成局部推理所需的全部事实。

2. **显式副作用与能力边界**
   所有外部交互（涵盖 `io`、`fs`、`tcp`、`tls`、`http`、`db`、`clock`、`env`、`task`、`sys`、`otel` 与 `ffi` 等能力）都必须在函数边界显式声明，并由静态检查器严格校验，配合 `vitro audit` 追踪直接与传递特权副作用调用链，把隐蔽的运行期风险转化为编译器守护的契约。

3. **契约与穷尽性即验证护栏**
   代数数据类型、穷尽 `match` 分支检查、全路径确定返回与不可达代码分析、精化类型以及 `requires`/`ensures` 前后置契约，让业务不变量成为一等公民护栏，并在测试期自动模糊验证、在运行期强制把关。

4. **确定性 *In Vitro* 沙箱与离线回放**
   每一项外部边界能力都可以内联或在模块级被确定性覆写（Mock），录制为结构化 JSON 执行轨迹，并在离线环境下确定性回放——把偶发线上缺陷转化为可稳定回归的测试用例。

5. **毫秒级验证、双后端执行与语义级工具链**
   亚 5 毫秒静态检查（支持 SHA-256 增量 `vitro check --cache`）、`vitro audit` 审计、`vitro profile` VM 剖析与火焰图导出以及零 `rustc` 的 Bundle 执行支撑极速 Agent 试错闭环，同时通过基于预编译 `libvitro_prelude.rlib` 缓存的多模块增量 `--backend native` 编译释放生产多核性能；配合机器可读的 JSON 诊断、影响面查询、AST 语义级安全编辑、内置 LSP 与纯 `std` DAP 调试器（`vitro debug --dap`），将 Agent 与开发者视为工具链的一等公民。

---

## 与主流语言的定位对比

每一门主流语言都在为特定的工程权衡服务。Vitro 刻意占据了一个差异化的位置：在后端与系统开发中，最大化**面向 Agent 的局部可读性、显式边界与确定性回放能力**。

| 对比维度 | Vitro（`0.0.1`） | Rust | Go | Python | Java | TypeScript |
| --- | --- | --- | --- | --- | --- | --- |
| **首要优化目标** | Agent 友好局部推理、显式契约与轨迹回放 | 零成本抽象与极致底层系统控制 | 云原生服务简洁性与极速构建 | 快速原型、脚本与 AI 生态胶水 | 大型企业级 JVM 吞吐与成熟生态 | 全栈 Web 开发体验与渐进式类型 |
| **副作用可见性** | 编译器在函数边界强制校验副作用声明 | 类型签名不追踪副作用 | 类型签名不追踪副作用 | 语言层面不追踪 | 仅受检异常提供局部覆盖 | 语言层面不追踪 |
| **局部推理与认知负担** | 极低：零 `null`、零宏、无需手写 `'a` 生命周期 | 中偏高：生命周期、借用规则与宏展开 | 中低：显式风格，但 `nil` 检查普遍 | 局部直观，但动态类型导致全局推理难 | 中偏高：`null`、注解与依赖注入隐式魔法 | 中等：构建在 JS 运行时语义之上的静态层 |
| **验证速度与运行期执行** | 约 3 ms 检查与打包；支持原生 AOT 生产构建 | 编译检查较重；原生性能处于天花板 | 编译极快；带 GC 的原生二进制 | 零编译启动；类型与边界问题延后到运行期 | 冷启动偏慢；预热后 JIT 长稳吞吐强 | 校验与转译快；依赖 V8 JIT 与 GC |
| **确定性测试与回放** | 内置能力沙箱覆写与离线轨迹回放 | 需依赖外部 crate 与手写 Trait 隔离 | 基于接口与外部 Mock 工具生成 | 猴子补丁灵活，但易与真实行为脱节 | 依赖 Mock 框架与容器测试底座 | 依赖测试框架模块打桩 |
| **并发心智模型** | 值隔离任务、通道与 `async`/`await` | 所有权、`Send`/`Sync` 与 `tokio`/线程 | M:N `goroutine` 调度器与通道 | 受 GIL 限制的多线程或 `asyncio` | OS 线程与虚拟线程 | 单线程事件循环与 Worker |

### 诚实定位与实测观察

- **与 Rust 对比**：当你需要精确的内存布局控制、零拷贝裸指针或操作系统内核级开发时，Rust 依然无可替代。Vitro 有意舍弃手动 `'a` 生命周期参数与过程宏，换取更低的心智负担与快约 10 倍的本地静态检查速度；同时 `--backend native` 在素数计算与 12 核并发计算上仍能追平编译态 Rust（详见[《后端语言深度横评与实测基准报告》](./docs/cookbook/11-backend-benchmark-comparison.md)）。
- **与 Go 对比**：Go 凭借抢占式 M:N `goroutine` 调度器与网络轮询器，在超高扇出云原生网关中表现极佳。Vitro 将 OS 原生 `kqueue`/`epoll` 非阻塞 TCP 反应堆与有界 M:N 工作池引入后端逻辑，同时提供代数和类型、零 `null` 安全、显式副作用边界与内置契约，但在数万级并发协程调度层面尚未对标 Go 的抢占式绿色线程运行时。
- **与 Python、TypeScript 对比**：Python 是大模型预训练语料最丰富的语言与 AI 胶水首选，TypeScript 则是 Web 全栈的主力。Vitro 不争抢动态脚本或前端页面场景，而是专注于在编译期消除类型漂移、突破 GIL 多核限制，并在上线前封堵副作用越权。
- **与 Java 对比**：Java 依托 HotSpot JIT 与庞大的企业级中间件生态占据核心业务系统。Vitro 主动规避反射式依赖注入魔法、运行期空指针与较重的 JVM 内存底噪，以透明签名与轻量产物换取更高的可审查性。
- **实测数据怎么说（含短板直面）**：在 Apple Silicon 本机实测中，Vitro `0.0.1` 的静态检查与零 `rustc` Bundle 打包仅需 2–4 ms，12 核并发计算加速比与原生 Rust 持平（`21.64 ms` 对比 `21.19 ms`）。与此同时，[第 11 章](./docs/cookbook/11-backend-benchmark-comparison.md)记录的真实 AI Agent 修 Bug 测试也坦诚表明：虽然 Vitro 工具链仅用 `12.44 ms` 就自动拦截了越权写入与枚举漏分支并完成离线回放验证，但由于大模型预训练阶段几乎没见过新语言，总对话轮次与 Token 消耗仍高于 Rust 与 Python——这也正是配套 Agent Skill 与精简 JSON 反馈至关重要的原因。（注：Go、Java 与 TypeScript 仅作架构与工程定位对比，未在本机虚构任何跑分数字。）

---

## 系统级能力与旗舰示例

Vitro `0.0.1` 在纯 `std` 虚拟机与原生 AOT 双后端上进一步补齐了云原生系统栈、交互式调试、特权审计、性能剖析与预编译缓存能力：

- **云原生协议、密码学与可观测性栈**：可变帧构建器 `ByteBuf`、写时复制 `Bytes` 与纯 `bits` 位运算/大端编解码；`crypto`（HMAC-SHA256、`constant_time_eq`、Base64/Base64URL、HS256 JWT、RFC 8439 ChaCha20-Poly1305 AEAD 与 `/dev/urandom` `random_bytes`）；`tls`（`net.tcp` 含双向认证 mTLS）；`proto`（Protobuf v3 变长整数与字段编解码、gRPC 帧封装、RFC 6455 WebSocket 帧编解码）；`compress`（LZ4 块压缩/解压缩与 CRC32）；线性时间 Thompson NFA `regex`；UTC RFC 3339 `time`；以及 `otel`（`obs.trace`）追踪跨度、指标与 JSON 导出。
- **异步反应堆网络、进程信号与 FFI 原语**：基于 OS 原生非阻塞 `kqueue`（macOS/BSD）/ `epoll`（Linux）/ `poll` 回退反应堆与有界 M:N 工作池驱动 `tcp.{accept_async, read_async, write_async}`（`net.tcp, async.io`），配合阻塞 TCP 与 Unix 域套接字；二进制持久化 `fs` 操作（`read_bytes`、`read_range`、`write_bytes`、`append_bytes`、`sync`）；`sys` 进程 ID（`sys.info`）与 POSIX 信号捕获（`sys.signal`）；`CancelToken` 树状级联取消、`AtomicInt`、`RwCell<T>`、`Channel.recv_timeout` 与 `async_io.{with_timeout, select_index}`；以及显式 `ffi`（`ffi.unsafe`）C 符号/字节缓冲区调用（`call_c`、`call_c_bytes`）和超时插件子进程执行。
- **增量工具链、预编译 Prelude、DAP 调试与全局包缓存**：SHA-256 增量检查缓存（`vitro check --cache`）、特权副作用调用链审计（`vitro audit [--json]`）、VM 性能剖析与火焰图（`vitro profile [--json | --flamegraph]`）、纯 `std` DAP 调试器（`vitro debug --dap [path]`）、在 `target/vitro-native/prelude-<hash>/` 预编译缓存共享 `libvitro_prelude.rlib` 的多模块增量 `--backend native` 构建（工作区单测实测跨不同源文件冷/热 Prelude 重建从 `1.32s` 降至 `76ms`），以及支持 `--path` / `--url` / `--registry`（含 SHA-256 校验与 `$HOME/.vitro/cache/registry/` 缓存）的 `vitro add`。
- **可运行旗舰示例**（支持直接执行 `check`、`test`、`audit`、`profile` 以及 VM / `--backend native` 运行）：
  - [examples/mini_redis.vt](./examples/mini_redis.vt) — Mini Redis RESP2 协议引擎与服务端，串联 `Bytes`、`bits`、二进制 AOF 持久化（`fs.append_bytes`/`read_bytes`/`sync`）、带 TTL 过期的 `RwCell<Map<String, KvEntry>>`、`AtomicInt` 指标、回环 `tcp`、`CancelToken`、`sys.install_signal_trap` 与 `mock` 单测。
  - [examples/k8s_reconciler.vt](./examples/k8s_reconciler.vt) — Mini Kubernetes Pod 控制器调谐循环，演示 `PodPhase`/`ReconcileAction` 枚举与 `requires`/`ensures` 契约、`Channel.recv_timeout` 工作队列、`CancelToken`、`async_io.select_index`/`with_timeout` 多路复用、`AtomicInt` 计数与 `http` + `json` API 服务及 `mock http` 测试。
  - [examples/cloud_gateway.vt](./examples/cloud_gateway.vt) — 云原生零信任边缘网关示例，串联 `ByteBuf`、ChaCha20-Poly1305 AEAD、HS256 JWT + HMAC-SHA256、Protobuf/gRPC/WebSocket 帧封装、LZ4 + CRC32、线性时间 `regex` 路由、RFC 3339 `time`、`otel` 追踪/指标、`kqueue`/`epoll` 异步 `tcp`、`CancelToken` 级联关闭以及 `mock` 与契约测试。

---

## 快速入口与仓库文档结构

如果你准备安装独立的 `vitro` 工具链、运行第一个工程或配置编辑器与 Agent 集成，请直接前往**[用户文档](./docs/guide/README.md)**；如果想按主题系统学习这门语言（涵盖并发与异步反应堆、云原生系统标准库、DAP/审计/剖析工具链、多语言性能横评与综合系统服务），请阅读**[13 章《Vitro 实战指南》](./docs/cookbook/README.md)**，或从**[文档总目录](./docs/README.md)**按需浏览。

### 仓库文档体系

| 文档层级 | 职责说明 |
| --- | --- |
| [README.md](./README.md) / `README.zh-CN.md` | 语言宣言、核心哲学与生态定位总览 |
| [CHANGELOG.md](./CHANGELOG.md) | 按版本记录用户可感知的功能演进与变更日志 |
| [docs/roadmap/](./docs/roadmap/README.md) | **需求迭代**：演进里程碑、迭代记录与未来规划 |
| [docs/architecture/](./docs/architecture/README.md) | **架构设计**：编译器与 VM 架构及正式语言规范 |
| [docs/cookbook/](./docs/cookbook/README.md) | **Cookbook**：13 章主题式中文实战教材，涵盖核心语言、并发与异步反应堆、系统标准库、DAP/审计/剖析、性能横评与综合系统服务 |
| [docs/guide/](./docs/guide/README.md) | **用户文档**：安装指南、CLI 手册、标准库与 Agent 集成 |
| [skills/vitro/SKILL.md](./skills/vitro/SKILL.md) | 面向编程助手的便携式 Vitro Agent Skill |

---

## 当前状态与诚实边界（`0.0.1`）

- **独立纯 `std` 工具链**：基于零外部依赖的 Rust（`edition = "2024"`）自举实现，提供 22 个 Cargo 对齐子命令（含 `vitro audit`、`vitro profile`、`vitro lsp` 与 `vitro debug --dap`）、内置 JSON-RPC LSP 服务端、纯 `std` DAP 调试器、AST 语义编辑器、结构化 JSON 诊断与增量 `vitro check --cache`，支持零 `rustc` 的写时复制字节码 VM/Bundle 默认后端与预编译缓存 `libvitro_prelude.rlib` 的多模块增量 `--backend native` AOT 编译双模式。
- **面向后端与系统的核心能力**：已支持基于 `vitro.toml` 与 `vitro.lock` 的多文件工程、泛型与 Trait 接口（默认方法、关联类型、`dyn Trait`）、一等公民闭包、多核结构化并发（`Task<T>`、带 `recv_timeout` 的 `Channel<T>`、`CancelToken`、`AtomicInt`、`RwCell<T>`）、基于 `kqueue`/`epoll` 反应堆与有界 M:N 工作池的 `async`/`await` 异步 I/O（含 `with_timeout` 与 `select_index`）、CoW `Bytes`、`ByteBuf` 与 `bits`、`tcp`（`net.tcp`）与 Unix 套接字、`crypto`（HMAC-SHA256、HS256 JWT、ChaCha20-Poly1305 AEAD、`random_bytes`）、`tls`、`proto`（Protobuf/gRPC/WebSocket）、`compress`（LZ4/CRC32）、Thompson NFA `regex`、RFC 3339 `time`、`otel`、二进制持久化 `fs`、`sys` 信号捕获、显式 `ffi`（`call_c`、`call_c_bytes`、`exec_plugin`）、结构化 JSON 编解码、HTTPS 请求、嵌入式 SQLite 以及纯 `std` PostgreSQL v3 协议客户端。
- **依赖生态与原生后端的早期边界**：`vitro add` 已支持本地路径及基于 `file://`/`http://`/`https://` 的 `--url` 与 `--registry` 依赖解析（含 SHA-256 校验和与 `$HOME/.vitro/cache/registry/` 本地缓存），但尚未提供官方托管的公共中心注册表；`--backend native` 仍通过生成 Rust 代码调用本地 `rustc` 编译（预编译缓存 `libvitro_prelude.rlib`），尚未直接对接 Cranelift 或 LLVM。
- **社区生态与并发调度边界**：第三方库与大模型公开预训练语料仍处于起步阶段，异步 I/O 通过 OS `kqueue`/`epoll` 反应堆与有界 M:N 工作池驱动，尚不及 Go 级别抢占式绿色线程调度器的万级扇出吞吐；现阶段推荐配合 [skills/vitro/SKILL.md](./skills/vitro/SKILL.md) 与 `--json` 结构化反馈使用。
