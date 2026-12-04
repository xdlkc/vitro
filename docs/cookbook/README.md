# Vitro 实战指南（Vitro Cookbook）

欢迎阅读 **《Vitro 实战指南》**！这是一本面向后端工程师、系统开发者以及 AI Coding Agent 协作工作流的实用中文教材，带你从零掌握 **Vitro 0.0.1** 的核心语法、代数类型、泛型与闭包、显式副作用、精化契约、确定性 *In Vitro* 沙箱测试、多文件工程、零 `rustc` 打包与原生 AOT 编译，以及与主流后端语言的深度横评实测。

> 配套语言规范请参考 [Vitro 0.0.1 语言规范](../architecture/spec-v2.md) 与 [Vitro v1.0 语言规范](../architecture/spec-v1.md)。

---

## 为什么选择 Vitro？—— 设计理念与语言对照

如果你熟悉 **Rust**（尤其是注重实用工程表达、尚未引入复杂生命周期与宏体操之前的简洁形态）、**Go** 或 **TypeScript**，下面这张对照表能帮你快速建立心智模型：

| 维度 | Vitro 0.0.1 | Rust（现代 / 2010 实用内核对照） | Go / TypeScript 等常见后端语言 |
| --- | --- | --- | --- |
| **内存与语义模型** | 默认不可变值语义 + `let mut` 局部可变性，**无需手写生命周期 `'a`** | 显式所有权、借用检查器与生命周期标注 | 垃圾回收（GC）+ 引用共享可变状态 |
| **副作用与权限边界** | 函数签名强制声明 `effects [...]`，外部资源抽象为 `capability` | 副作用隐式存在于任意函数体内 | 任意函数可随时读写文件、网络或全局变量 |
| **空值与错误处理** | 零 `null`，原生 `Option<T>` / `Result<T, E>` + `?` 传播 + 穷尽 `match` | 同样采用 `Option` / `Result` + `?` + 穷尽匹配 | Go 多返回值 `err`（易忽略）；TS 需依赖运行时或严格空检查 |
| **抽象能力（0.0.1）** | 泛型 `<T>` / `<T: Trait>`、`trait` / `impl` 接口、`Self`、一等公民 `Fn(A) -> B` 与闭包、`async`/`await` + `Future<T>`、`import` / `pub` | Trait + 泛型 + async/await + Cargo 模块体系 | Go 泛型/接口或 TS 结构化类型 |
| **契约与验证** | 一等公民精化类型（`Int(1..=100)`）、`requires`/`ensures` 与 `SplitMix64` 自动模糊测试 | 主要依赖外部库或手动编写单元测试 | 主要依赖运行期断言或第三方校验库 |
| **沙箱与故障复现** | 语言级 `mock` + 确定性 VM + `--trace-dir` 录制与 `vitro replay` | 需通过 Trait DI 手工搭 Mock 框架，默认无内置轨迹回放 | 依赖接口 Mock 或录制回放代理工具 |
| **AI Agent 友好性** | 幂等保留注释格式化（`vitro fmt`）、`query --impact`、AST 级 `vitro edit` 与 JSON 诊断 | 语法糖与过程宏较多，局部推理成本相对更高 | 缺少语言内置的契约边界与确定性沙箱 |

Vitro 名字源于拉丁语 *vitrum*（玻璃）与 *in vitro*（体外受控实验）：**让所有外部依赖在玻璃器皿中清晰可见、可控替换，并让每一次执行与故障都可以确定性复现。**

---

## 推荐学习路径

```mermaid
flowchart LR
  P1["第 1-3 章：语法、值语义与代数类型"] --> P2["第 4-5 章：泛型、闭包与副作用边界"]
  P2 --> P3["第 6-7 章：精化契约与 In Vitro 沙箱回放"]
  P3 --> P4["第 8-9 章：多文件工程、标准库与双后端构建"]
  P4 --> P5["第 10-14 章：实战横评、并发、Trait/异步与生产级 I/O"]
```

- **初识 Vitro（约 1 小时）**：按顺序阅读第 1 章至第 3 章，跑通环境搭建、基础控制流与穷尽 `match`。
- **掌握安全与抽象核心（约 2 小时）**：深入第 4 章至第 7 章，理解泛型、闭包、副作用、精化契约以及离线轨迹回放。
- **工程化落地、并发与生产特性（约 4 小时）**：阅读第 8 章至第 14 章，掌握 `vitro.toml` 多文件工程与依赖管理、标准库能力、Bundle/Native 双后端构建、Agent 编辑闭环、`examples/task_hub` 完整服务剖析、与主流语言的实测基准对照、多核并发与 `async`/`await`，以及结构化 JSON/HTTPS/SQLite/PostgreSQL、CoW 字节码 VM、`dyn Trait` 与 `vitro lsp`。

---

## 全书目录（14 章）

| 章节 | 标题 | 核心内容 |
| --- | --- | --- |
| 第 1 章 | [环境准备、Hello Vitro 与 CLI 工具链](./01-getting-started.md) | 独立 `vitro 0.0.1` 安装、第一个 `.vt` 程序、`vitro new`/`init` 工程脚手架与 Cargo 对齐 CLI 子命令（含 `vitro lsp`） |
| 第 2 章 | [基础语法、值语义、控制流与集合](./02-syntax-and-types.md) | 不可变绑定与 `let mut`、`if`/`while`/`for`、控制流与不可达警告 `W3002`、`String`/`List`/`Map` |
| 第 3 章 | [代数数据类型、模式匹配与可恢复错误](./03-algebraic-types-and-matching.md) | `struct`、`enum`、穷尽 `match`（`E2002`）、`Option<T>`、`Result<T, E>` 与 `?` 传播 |
| 第 4 章 | [自定义泛型、一等函数类型与闭包管道](./04-generics-and-closures.md) | 泛型结构体/枚举/函数 `<T>`、`Fn(A) -> B`、闭包捕获与 `map`/`filter`/`fold` 管道 |
| 第 5 章 | [显式副作用与能力边界](./05-effects-and-capabilities.md) | `effects [...]` 声明、`E2001`/`W3001`、自定义 `capability` 与标准能力边界设计 |
| 第 6 章 | [精化类型、前后置契约与属性模糊测试](./06-contracts-and-refinements.md) | 精化别名 `Int(...)`/`String(...)`、`requires`/`ensures` 与 `SplitMix64` 24 轮模糊测试 |
| 第 7 章 | [*In Vitro* 沙箱：Mock、测试与轨迹回放](./07-testing-mocking-and-replay.md) | 模块级与内联 `mock`、`test` 块、Trace JSON 录制与 `vitro replay` 偏移检测 |
| 第 8 章 | [多文件工程、`import`/`pub` 与标准库实战](./08-modules-and-stdlib.md) | `vitro.toml`、`[dependencies]`、`vitro.lock`、`import`/`pub` 可见性（`E1003`/`E1004`）及 `env`/`fs`/`json`/`hash`/`task`/`http` |
| 第 9 章 | [Bundle 与原生构建、文档生成与 Agent 语义编辑](./09-native-build-and-agent-workflow.md) | 零 `rustc` `--backend bundle` 与 `--backend native` AOT、`vitro doc`、保留注释 `vitro fmt`、`query --impact` 与 `vitro edit` 闭环 |
| 第 10 章 | [综合实战：`examples/task_hub` 多文件服务剖析](./10-capstone-task-hub.md) | 逐文件剖析多模块后端工程 `examples/task_hub` 的建模、存储、服务、测试与双后端部署 |
| 第 11 章 | [后端语言深度横评与实测基准报告（Vitro 0.0.1 vs Rust / Go / Java / Python）](./11-backend-benchmark-comparison.md) | 五大维度深度对比 + 本机 5 组可复现基准实测（工具链延迟、CPU/SHA-256、JSON 流水线、Agent 12 ms 闭环、12 核并发加速比）与选型矩阵 |
| 第 12 章 | [结构化并发、多核并行与消息通道](./12-concurrency.md) | 零生命周期并发模型、`Task<T>`（`task.spawn`/`.join`）、保序 `task.parallel_map`、`Channel<T>` 通道、并发 `http.serve` 与 VM/Native 行为对照 |
| 第 13 章 | [Trait 接口、约束泛型与 `async`/`await` 异步 I/O](./13-traits-and-async-io.md) | `trait`/`impl` 与原生类型扩展、`<T: TraitA + TraitB>` 静态多态、`async fn`/`.await`/`Future<T>`、`async_io` 反应堆原语与确定性 `mock async_io` 实战 |
| 第 14 章 | [生产级 I/O（JSON/HTTPS/SQLite/PG）、CoW 虚拟机、`dyn Trait` 与 `vitro lsp`](./14-production-io-cow-and-lsp.md) | `json.encode`/`decode::<T>`、HTTPS `http.request`/`post`、SQLite 与纯 `std` PostgreSQL v3、`Arc::make_mut` CoW + 字节码 VM、默认方法/关联类型/`dyn Trait` 与内置 `vitro lsp` |

---

## 本书约定

- 本书中所有使用 ```` ```vitro ```` 标记的完整 `.vt` 代码块均为**独立可验证代码**，均可通过 `vitro check` 静态检查（`0` 错误）。
- 局部语法片段、多文件项目分片、故意演示编译错误的示例以及命令行会话输出，统一使用 ```` ```text ```` 或 ```` ```bash ```` 标记，便于你区分“可直接整段检查的完整模块”与“片段/诊断示例”。
