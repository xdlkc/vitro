# Vitro 实战指南（Vitro Cookbook）

欢迎阅读 **《Vitro 实战指南》**！这是一本面向后端工程师、系统开发者以及 AI Coding Agent 协作工作流的实用中文教材，共 **4 个部分、13 个主题章节**，带你从零掌握 **Vitro 0.0.1** 的核心语法与 `Arc::make_mut` 写时复制（CoW）、代数类型、泛型与 Trait/`dyn Trait`、显式副作用与特权审计、精化契约与模糊测试、确定性 *In Vitro* 沙箱回放、多文件包管理与数据 I/O、结构化并发与 OS 原生异步反应堆、系统级标准库与受控 FFI、五语言实测横评、双后端构建（`libvitro_prelude.rlib` 预编译缓存 + 字节码 VM）与 LSP/DAP/Agent 工作流，以及四大真实综合实战项目。

> 配套语言规范请参考 [Vitro 0.0.1 语言规范](../architecture/spec-v2.md) 与 [Vitro v1.0 语言规范](../architecture/spec-v1.md)。

---

## 为什么选择 Vitro？—— 设计理念与语言对照

如果你熟悉 **Rust**（尤其是注重实用工程表达、尚未引入复杂生命周期与宏体操之前的简洁形态）、**Go** 或 **TypeScript**，下面这张对照表能帮你快速建立心智模型：

| 维度 | Vitro 0.0.1 | Rust（现代 / 实用内核对照） | Go / TypeScript 等常见后端语言 |
| --- | --- | --- | --- |
| **内存与语义模型** | 默认不可变值语义 + `Arc::make_mut` CoW + `let mut` 局部可变性，**无需手写生命周期 `'a`** | 显式所有权、借用检查器与生命周期标注 | 垃圾回收（GC）+ 引用共享可变状态 |
| **副作用与权限边界** | 函数签名强制声明 `effects [...]`（含 `vitro audit` 特权审计），外部资源抽象为 `capability` | 副作用隐式存在于任意函数体内 | 任意函数可随时读写文件、网络或全局变量 |
| **空值与错误处理** | 零 `null`，原生 `Option<T>` / `Result<T, E>` + `?` 传播 + 穷尽 `match` | 同样采用 `Option` / `Result` + `?` + 穷尽匹配 | Go 多返回值 `err`（易忽略）；TS 需依赖运行时或严格空检查 |
| **抽象与并发体系** | 泛型 `<T>` / `<T: A + B>`、`trait` 默认方法/关联类型/`dyn Trait`、`Fn` 闭包、`Task<T>`/`Channel<T>`/`CancelToken`/`AtomicInt`/`RwCell<T>` 与 `kqueue`/`epoll` `async`/`await` | Trait + 泛型 + `tokio` `async`/`await` + Cargo 模块体系 | Go `goroutine`/接口或 TS 结构化类型 |
| **契约与验证** | 一等公民精化类型（`Int(1..=100)`）、`requires`/`ensures` 与 `SplitMix64` 24 轮自动模糊测试 | 主要依赖外部库或手动编写单元测试 | 主要依赖运行期断言或第三方校验库 |
| **沙箱与故障复现** | 语言级 `mock` + 确定性栈式字节码 VM + `--trace-dir` 录制与 `vitro replay` | 需通过 Trait DI 手工搭 Mock 框架，默认无内置轨迹回放 | 依赖接口 Mock 或录制回放代理工具 |
| **AI Agent 与工程工具链** | 22 个纯 `std` 子命令：保留注释 `vitro fmt`、`query --impact`、`edit batch`、增量 `check --cache`、`profile`、内置 `lsp` 与 `debug --dap` | 语法糖与过程宏较多，需外搭工具链与 LSP | 缺少语言内置的契约边界与确定性沙箱 |

Vitro 名字源于拉丁语 *vitrum*（玻璃）与 *in vitro*（体外受控实验）：**让所有外部依赖在玻璃器皿中清晰可见、可控替换，并让每一次执行与故障都可以确定性复现。**

---

## 推荐学习路径

```mermaid
flowchart LR
  P1["Part I（第 1-4 章）：语法、值语义、ADT 与泛型 Trait"] --> P2["Part II（第 5-7 章）：显式副作用、精化契约与沙箱回放"]
  P2 --> P3["Part III（第 8-10 章）：包工程、异步反应堆与系统级标准库"]
  P3 --> P4["Part IV（第 11-13 章）：实测横评、双后端调试与旗舰实战"]
```

- **Part I（第 1–4 章，约 1.5 小时）**：建立零生命周期值语义与二进制基础，掌握穷尽 `match`、自定义泛型、一等闭包管道、`trait` 关联类型与 `dyn Trait`。
- **Part II（第 5–7 章，约 1.5 小时）**：掌握显式 `effects [...]` 与特权审计、精化类型与 `SplitMix64` 属性模糊测试，以及 `mock` + `--trace-dir` + `vitro replay` 离线回放。
- **Part III（第 8–10 章，约 2.5 小时）**：深入 `vitro.toml` / `vitro.lock` 与远程包缓存、JSON/HTTPS/SQLite/PG、多核并发与 `kqueue`/`epoll` 异步反应堆，以及 `ByteBuf`/`crypto`/`tls`/`proto`/`compress`/`regex`/`time`/`otel`/`ffi.unsafe` 系统级标准库。
- **Part IV（第 11–13 章，约 2.5 小时）**：对照五语言实测基准，驾驭 Bundle CoW VM 与 `libvitro_prelude.rlib` 原生增量构建、`profile`/`audit`/`lsp`/`debug --dap`/`edit batch` 工作流，并剖析 `task_hub`、`mini_redis`、`k8s_reconciler` 与 `cloud_gateway` 四大综合服务。

---

## 全书目录（4 部分 · 13 章）

| 部分 | 章节 | 标题 | 核心内容 |
| --- | --- | --- | --- |
| **Part I：语言核心与抽象** | 第 1 章 | [环境准备、Hello Vitro 与 Cargo 对齐工具链](./01-getting-started.md) | 独立 `vitro 0.0.1` 安装、第一个 `.vt` 程序、`vitro new`/`init` 脚手架与全部 22 个 CLI 子命令概览 |
| **Part I：语言核心与抽象** | 第 2 章 | [基础语法、值语义、CoW 与二进制原语](./02-syntax-and-types.md) | `let`/`let mut`、`Arc::make_mut` CoW、`if`/`while`/`for`、不可达警告 `W3002`、`String`/`List`/`Map`、`Bytes`/`ByteBuf`/`bits` |
| **Part I：语言核心与抽象** | 第 3 章 | [代数数据类型、模式匹配与可恢复错误](./03-algebraic-types-and-matching.md) | `struct`、`enum`、穷尽 `match`（`E2002`）、`Option<T>`、`Result<T, E>` 与 `?` 传播 |
| **Part I：语言核心与抽象** | 第 4 章 | [泛型、Trait 接口、关联类型与闭包](./04-generics-traits-and-closures.md) | 泛型 `<T>`、一等 `Fn` 与闭包管道、`trait`/`impl`、`<T: A + B>`、默认方法、关联类型（`Self::Item`/`T::Assoc`）与 `dyn Trait` 对象安全（`E2003`） |
| **Part II：边界、契约与沙箱** | 第 5 章 | [显式副作用与能力边界](./05-effects-and-capabilities.md) | 完整 `effects [...]` 与能力矩阵（含 `net.tcp`/`async.io`/`db.*`/`sys.random`/`obs.trace`/`sys.signal`/`ffi.unsafe`）、`E2001`/`W3001`、自定义 `capability` 与 `vitro audit` |
| **Part II：边界、契约与沙箱** | 第 6 章 | [精化类型、前后置契约与属性模糊测试](./06-contracts-and-refinements.md) | 精化别名 `Int(...)`/`String(...)`、函数头子句顺序（`effects` → `requires` → `ensures`）与 `SplitMix64` 24 轮模糊测试 |
| **Part II：边界、契约与沙箱** | 第 7 章 | [*In Vitro* 沙箱：Mock、测试与轨迹回放](./07-testing-mocking-and-replay.md) | 全部可 Mock 能力（`async_io`/`tcp`/`tls`/`crypto`/`otel`/`ffi`/`sqlite`/`pg`/`http`/`fs`/`env`/`sys_clock`/`log`）、`test` 块、Trace JSON 与 `vitro replay` |
| **Part III：工程、并发与系统栈** | 第 8 章 | [多文件工程、包依赖与数据 I/O](./08-modules-packages-and-data-io.md) | `vitro.toml`、`vitro.lock`、本地与远程 `--url`/`--registry` 缓存、`import`/`pub`（`E1003`/`E1004`）、`json.encode`/`decode::<T>`、HTTPS `http.*`、`sqlite.*` 与纯 `std` `pg.*` |
| **Part III：工程、并发与系统栈** | 第 9 章 | [结构化并发、同步原语与异步反应堆](./09-concurrency-and-async-reactor.md) | `Task<T>`、`task.parallel_map`、`Channel<T>`（含 `recv_timeout`）、`CancelToken`/`AtomicInt`/`RwCell<T>`、`async`/`await`、`async_io` 反应堆与 `kqueue`/`epoll` 非阻塞 `tcp.*_async` |
| **Part III：工程、并发与系统栈** | 第 10 章 | [云原生系统标准库与外部互操作](./10-systems-stdlib-and-interop.md) | `Bytes`/`ByteBuf`/`bits`、`crypto`（HMAC/JWT/AEAD）、`tls`（含 mTLS）、`proto`（Protobuf/gRPC/WebSocket）、`compress`（LZ4/CRC32）、`regex` NFA、`time` RFC 3339、`otel`、持久化 `fs`、`sys` 信号与受控 `ffi.unsafe` |
| **Part IV：性能、工具链与实战** | 第 11 章 | [后端语言深度横评与实测基准报告（Vitro 0.0.1 vs Rust / Go / Java / Python）](./11-backend-benchmark-comparison.md) | 五大维度对比 + 本机 5 组可复现基准实测、后续 CoW/预编译/`edit batch` 演进注记与场景选型矩阵 |
| **Part IV：性能、工具链与实战** | 第 12 章 | [双后端构建、调试剖析与 Agent 工作流](./12-toolchain-debug-and-agent-workflow.md) | Bundle CoW 字节码 VM vs `--backend native`（`libvitro_prelude.rlib` + 增量 `rustc`）、`check --cache`、`audit`、`profile`、`lsp --stdio`、`debug --dap`、`fmt`/`doc`/`query --impact` 与 `edit batch` 闭环 |
| **Part IV：性能、工具链与实战** | 第 13 章 | [综合实战——多文件服务与系统级旗舰案例](./13-capstone-systems-services.md) | Part A：`examples/task_hub` 4 模块工程剖析；Part B：`examples/mini_redis.vt`、`examples/k8s_reconciler.vt` 与 `examples/cloud_gateway.vt` 旗舰系统服务精解 |

---

## 本书约定

- 本书中所有使用 ```` ```vitro ```` 标记的完整 `.vt` 代码块均为**独立可验证代码**，均可通过 `vitro check` 静态检查（`0` 错误、`0` 警告）；含 `test "..."` 的代码块亦可通过 `vitro test`。
- 局部语法片段、多文件项目分片、故意演示编译错误的示例以及命令行会话输出，统一使用 ```` ```text ```` 或 ```` ```bash ```` 标记，便于你区分“可直接整段检查的完整模块”与“片段/诊断示例”。
