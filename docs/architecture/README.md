# Vitro 架构设计总览

本文档描述 **Vitro `0.0.1`** 编译器、静态分析器、确定性沙箱虚拟机、原生 AOT 后端、AST 语义编辑协议以及纯 `std` 语言服务器的整体架构与 Crate 分层设计。

> 配套语言规范请见：[spec-v2.md（0.0.1 现行规范）](./spec-v2.md) · [spec-v1.md（v1.0 内核规范）](./spec-v1.md) · [spec-v0.md（v0.1 原型规范）](./spec-v0.md)

---

## 1. 总体分层与设计原则

Vitro `0.0.1` 工具链当前采用 **Rust（Edition 2024，Resolver 3）** 作为自举宿主语言，整个工作区 **零第三方外部依赖（100% 纯 `std`）**。这一工程约束带来三个直接收益：

1. **零供应链与极简构建**：工作区无需下载外部 crate，离线环境下即可快速编译出独立 `vitro` 二进制；
2. **默认零 `rustc` 日常运行闭环**：日常 `check`、`test`、`replay`、`run` 以及默认 `build`（`--backend bundle`）全部在 `vitro` 进程与栈式字节码 VM 内完成，无需在目标机或 Agent 容器中安装 `rustc`；
3. **语义一致的双后端**：开发沙箱（Bundle/VM）与生产原生二进制（`--backend native`）共享同一前端 AST、项目加载器、类型/Trait/副作用检查器与 CoW 值语义模型。

### 工作区 Crate 依赖与分层图

```mermaid
flowchart TD
  CLI["vitro-cli (main.rs, pkg.rs, doc.rs, lsp.rs, dap.rs)"] --> CHECK["vitro-check (project, checker, query, audit, cache, diagnostic, types, lib)"]
  CLI --> VM["vitro-vm (bytecode, vm, value, bundle, fuzz, report, stdlib, reactor, regex_nfa, debug, profile, json, error, lib)"]
  CLI --> CODEGEN["vitro-codegen (emit, prelude, lib)"]
  CLI --> EDIT["vitro-edit (lib, batch, result)"]
  VM --> CHECK
  CODEGEN --> CHECK
  EDIT --> CHECK
  CHECK --> SYNTAX["vitro-syntax (lexer, token, span, ast, parser, fmt, lib)"]
  VM --> SYNTAX
  CODEGEN --> SYNTAX
  EDIT --> SYNTAX
```

---

## 2. 六个纯 `std` Bootstrap Crate 职责

根目录 `Cargo.toml` 声明了六个工作区成员（`version = "0.0.1"`，`edition = "2024"`，`resolver = "3"`）：

| Crate | 核心源码模块 | 主要职责与对外契约 |
| --- | --- | --- |
| **`vitro-syntax`** | `lexer.rs`, `token.rs`, `span.rs`, `ast.rs`, `parser.rs`, `fmt.rs`, `lib.rs` | 提供 `lex` / `lex_with_comments`（提取 `//` 注释与行列 `Span`）、递归下降 `Parser`、`parse_module` 以及严格幂等的保留注释规范格式化器 `format_module`。 |
| **`vitro-check`** | `project.rs`, `checker.rs`, `types.rs`, `query.rs`, `audit.rs`, `cache.rs`, `diagnostic.rs`, `lib.rs` | 负责 `vitro.toml` / `vitro.lock` 解析与本地/远程传递依赖加载（`load_program`、`compute_package_checksum`）；执行类型推导、Trait/关联类型/`dyn Trait` 对象安全检查、显式 `effects [...]` 校验、`let mut` 可变性、全路径返回与不可达代码 CFA；提供 SHA-256 增量检查缓存（`cache.rs`、`check_program_cached`）、特权副作用传递审计（`audit.rs`、`audit_program_effects`）、`query_module` / `query_impact` 与结构化 `CheckReport`/`Diagnostic`/`Fix`。 |
| **`vitro-vm`** | `bytecode.rs`, `vm.rs`, `value.rs`, `bundle.rs`, `fuzz.rs`, `report.rs`, `stdlib.rs`, `reactor.rs`, `regex_nfa.rs`, `debug.rs`, `profile.rs`, `json.rs`, `error.rs`, `lib.rs` | 内置栈式字节码编译器与虚拟机、基于 `Arc::make_mut` 的写时复制（CoW）`Value::List` / `Value::Map` / `Value::Bytes` 与 `Value::ByteBuf`、零 `rustc` 可执行 Bundle 构建与执行（`build_bundle_executable` / `exec_bundle_file`）、`SplitMix64` 24 轮契约属性模糊测试（`fuzz.rs`）、确定性轨迹录制与离线回放（`replay_program_trace`）、`kqueue`/`epoll` 反应堆与有界工作池（`reactor.rs`）、线性时间 Thompson NFA 正则（`regex_nfa.rs`）、VM 剖析器（`profile.rs`）、源码行级调试会话（`debug.rs`）以及纯 `std` 标准能力运行时。 |
| **`vitro-codegen`** | `emit.rs`, `prelude.rs`, `lib.rs` | 可选原生 AOT 编译后端：将共享运行时 `prelude.rs` 预编译缓存为 `target/vitro-native/prelude-<hash>/libvitro_prelude.rlib`，将单文件或多文件 `LoadedProgram` 降级为 Edition 2024 Rust 源码并按模块输出至 `target/vitro-native/<hash>/`，通过 `--extern vitro_prelude=...` 与 `rustc --edition 2024 -O -C incremental=...` 增量链接为独立可执行文件（`build_native_binary` / `build_program_binary`）。 |
| **`vitro-edit`** | `lib.rs`, `batch.rs`, `result.rs` | 面向 AI Agent 与 LSP 的 AST 级语义编辑协议：提供 `format_source`、`apply_add_effect`、`replace_fn_body`、`add_enum_variant` 与原子多步批量编辑 `apply_batch_edits`（`batch.rs`），编辑后自动规范格式化并立即触发 `check_source` 静态检查，返回结构化 `EditResult`（JSON 默认省略 `formatted_source` 除非显式传入 `--include-source`，且已应用编辑默认退出码为 `0`）。 |
| **`vitro-cli`** | `main.rs`, `pkg.rs`, `doc.rs`, `lsp.rs`, `dap.rs` | `vitro` 主二进制入口，集成 22 个公开子命令与内部 Bundle 引导子命令 `vitro __exec`，涵盖工程脚手架与锁文件/注册表缓存（`pkg.rs`）、Markdown API 文档生成（`doc.rs`）、纯 `std` JSON-RPC 2.0 语言服务器（`lsp.rs`）及 Debug Adapter Protocol 调试服务器（`dap.rs`）。 |

---

## 3. 编译与双执行流水线

### 3.1 前端分析流水线

无论进入检查、测试、Bundle 构建还是原生 AOT 编译，程序都会经过统一前端链路：

1. **项目与依赖加载（`vitro-check::project::load_program`）**：
   - 解析入口目录或文件路径下的 `vitro.toml`（校验 `[package]` 与 `[dependencies]` 的 `path` / `url` / `registry` 依赖，并结合 `$VITRO_CACHE_DIR/registry/` SHA-256 缓存解析远程包），递归加载本包 `src/` 模块与全部传递依赖包；
   - 通过深度优先遍历检测循环 `import`（报告 `E1003`）并检查文件存在性（`E1001`）。
2. **词法与语法分析（`vitro-syntax`）**：
   - `lex_with_comments` 生成 Token 流与注释表，`Parser::new_with_comments` 构建 `Module` AST（包含 `import`、`pub`、精化 `type`、`struct`、`enum`、`trait`、`impl`、`fn`/`async fn`、`capability`、`mock` 与 `test`）。
3. **静态语义、控制流检查、缓存与审计（`vitro-check::{checker, cache, audit}`）**：
   - **符号与可见性**：校验跨模块/跨包 `pub` 导出边界，访问私有项报告 `E1004`；
   - **类型、Trait 与泛型**：执行调用点双向类型推导、`<T: TraitA + TraitB>` 约束检查、默认方法与 `type Item` 关联类型投影（`Self::Item` / `T::Assoc`），以及 `dyn Trait` 对象安全性检查；
   - **副作用与可变性**：验证全部内部/跨边界能力调用是否已在函数 `effects [...]` 中声明（缺失报告 `E2001` 并附带 `Fix::AddEffect`；冗余声明发警告 `W3001`），阻止对未声明 `let mut` 的绑定赋值（`E2004`）；
   - **控制流分析（CFA）与穷尽性**：检查 `match` 分支是否覆盖枚举/`Result`/`Option` 全集（`E2002`）、非 `Unit` 函数是否全路径确定返回、循环外 `break`/`continue`、非法 `?` 与同步函数内 `.await`（`E2003`），并对发散语句后的死代码发出 `W3002` 警告；
   - **增量检查缓存与特权副作用审计**：`cache::check_program_cached` 基于模块源码与配置计算 SHA-256 摘要复用 `.vitro-cache/` 检查结果；`audit::audit_program_effects` 遍历调用图识别直接或间接触及特权副作用（`ffi.unsafe`、`net.tcp`、`net.http`、`fs.write`、`db.write`、`sys.signal`）的函数生成 `AuditReport`。

### 3.2 双后端执行路径对比

```mermaid
flowchart LR
  SRC[".vt 源码 / vitro.toml 工程"] --> FE["前端加载与静态检查 (vitro-syntax + vitro-check)"]
  FE -->|"默认: vitro run / test / build --backend bundle"| BDL["Bundle 打包 (target/debug 或 release/pkg)"]
  BDL -->|"vitro __exec 唤醒"| VM["栈式字节码编译器 + VM (Arc::make_mut CoW)"]
  FE -->|"可选: vitro build --backend native"| EMIT["Rust 源码生成 (emit_program_files + libvitro_prelude.rlib)"]
  EMIT -->|"rustc --edition 2024 -O -C incremental"| NAT["独立原生二进制 (AOT 机器码)"]
```

| 维度 | 默认 Bundle / 字节码 VM（`--backend bundle`） | 可选原生 AOT（`--backend native`） |
| --- | --- | --- |
| **外部工具依赖** | **无需 `rustc`**，仅依赖 `vitro` 运行时二进制 | 需本机存在 `rustc`（支持 `--edition 2024`） |
| **默认输出位置** | 工程模式下为 `target/debug/<pkg>` 或 `target/release/<pkg>`（单文件为 `./<stem>`） | 同左（`-o <output>` 可覆盖）；支持 `--emit-rust` 直接输出 `.rs` 源码 |
| **产物格式** | `#!/bin/sh` 自举脚本头（按 `VITRO_BIN` → `PATH` → `$HOME/.vitro/bin/vitro` 解析执行器并调用 `vitro __exec`）+ `###VITRO_BUNDLE_V1###` + 确定性 JSON 负载（`--release` 为紧凑格式） | 独立平台原生可执行二进制 |
| **运行时引擎** | `crates/vitro-vm/src/bytecode.rs` 扁平栈式字节码 VM：密集局部变量槽位、`ListPushLocal`/`MapSetLocal`/`MapRemoveLocal` CoW 指令、200 万步防死循环上限（`DEFAULT_MAX_STEPS = 2_000_000`） | `crates/vitro-codegen` 降级 Rust 代码：`VitroList<T>`/`VitroMap<K, V>`（`Arc::make_mut` CoW）、`std::thread::scope` 并行映射、零步数限制原生指令 |
| **适用场景** | 秒级本地调试、AI Agent 高频试错、沙箱 `mock` 测试与离线轨迹回放 | 多核 CPU 密集计算、低延迟线上服务、无宿主 CLI 依赖的容器镜像部署 |

---

## 4. 写时复制（CoW）值语义与并发运行时

Vitro 对外保持**默认不可变值语义 + `let mut` 局部隔离**（无生命周期标注、无跨线程共享 `&mut`），底层通过写时复制与受控并发原语同时兼顾安全性与性能：

- **虚拟机侧（`vitro-vm`）**：`Value::List(Arc<Vec<Value>>)`、`Value::Map(Arc<BTreeMap<ValueKey, Value>>)` 与 `Value::Bytes(Arc<Vec<u8>>)`，辅以可变线性帧构建器 `Value::ByteBuf(Arc<Mutex<Vec<u8>>>)`。字节码编译器识别 `xs = xs.push(v)`、`m = m.set(k, v)` 与 `m = m.remove(k)` 自更新模式，编译为 `ListPushLocal` / `MapSetLocal` / `MapRemoveLocal` 指令，在运行期先求值参数再独占取出槽位，通过 `Arc::make_mut` 就地变更，同时保证历史快照绑定完全不可变。
- **原生侧（`vitro-codegen::prelude`）**：提供对应 `VitroList<T>`、`VitroMap<K, V>`、`VitroBytes`、`VitroByteBuf` 及 `__vt_push_owned` / `__vt_set_owned` / `__vt_remove_owned` 就地更新辅助函数，并预先编译缓存为 `libvitro_prelude.rlib`。
- **结构化并发与 OS 原生异步反应堆**：
  - `Task<T>`（独立线程/子 VM 执行，`.join()` 捕获 Panic 并防止二次回收）、`Channel<T>`（`Mutex<VecDeque<T>> + Condvar` 无界 FIFO 通道，支持 `.recv_timeout`）、`task.parallel_map`（按硬件并发度分配任务并严格保序），以及树状 `CancelToken`、无锁 `AtomicInt` 与读写锁 `RwCell<T>`；
  - `Future<T>` 与双反应堆协同：`async_io` 定时器/文件/HTTP 反应堆搭配 `crates/vitro-vm/src/reactor.rs`（`kqueue` / `epoll` / `poll` 回退 + 有界 M:N 工作池），支持 `async fn`、`.await`、`join_all`、`race`、`with_timeout`、`select_index`、`block_on` 与 `tcp.{accept_async, read_async, write_async}`；
  - 云原生系统级标准库全纯 `std` 实现：位运算 `bits`、`crypto`（HMAC-SHA256、JWT、ChaCha20-Poly1305、Base64/URL、`random_bytes`）、`tls`（含 mTLS）、`proto`（Protobuf v3/gRPC/WebSocket）、`compress`（LZ4/CRC32）、`regex`（线性时间 Thompson NFA）、`time`（RFC 3339）、`otel`（`obs.trace`）、持久化二进制 `fs`、`sys`（`sys.pid` / POSIX 信号捕获）、显式边界 `ffi`（`call_c`/`call_c_bytes`/`exec_plugin`）、`json.encode`/`decode::<T>`、HTTPS `http.request`/`serve`、嵌入式 `sqlite.*` 与 PostgreSQL Wire Protocol v3.0 `pg.*`。

---

## 5. 确定性能力沙箱、AST 语义编辑与 `vitro lsp`

### 5.1 确定性能力沙箱与离线回放（`vitro-vm`）

- **作用域级 `mock` 覆写**：支持在模块顶层或 `test` / 块内通过 `mock <cap> { ... }` 替换外部能力实现（后声明优先于模块级 Mock），使数据库、HTTP、时钟、文件系统与 `async_io` 逻辑均可离线确定性测试。
- **契约属性模糊测试（`crates/vitro-vm/src/fuzz.rs`）**：`vitro test` 除运行 `test "..." { ... }` 单元测试外，还会对具体（非泛型）带 `requires` / `ensures` / 精化参数的函数执行确定性 `SplitMix64` 模糊测试（默认 `DEFAULT_FUZZ_ITERATIONS = 24` 轮，种子基值 `0x5649_5452_4F5F_564D`），测试名统一记为 `contract_fuzz::<mod_path>::<fn_name>`。
- **轨迹录制与回放（`crates/vitro-vm/src/report.rs`）**：运行测试传入 `--trace-dir <dir>` 或失败时自动生成 `TraceDocument` JSON（包含按序编号的 `CapabilityTraceEvent` 列表、标准输出、结构化日志与返回/错误结果）；`vitro replay` 在 `Vm::new_replay_in_module` 模式下不调用真实外部能力，而是逐条比对每次能力调用的 `capability`、`method`、`args` 并消费录制返回值，任何偏移立即精确报告。

### 5.2 AST 级语义编辑协议（`vitro-edit`）

为了避免 AI Agent 或编辑器在直接正则/行号替换文本时破坏语法、注释或格式，`vitro-edit` 提供原子化 AST 编辑原语：

- `format_source`：解析源码并输出保留注释的幂等规范格式；
- `apply_add_effect`：在目标函数签名中安全追加 `effects [...]`（自动去重）；
- `replace_fn_body`：校验新函数体为单块合法语法后替换原函数体并保留周围注释；
- `add_enum_variant`：校验变体语法与重名冲突后追加枚举变体；
- `apply_batch_edits`（`crates/vitro-edit/src/batch.rs`）：支持通过单次调用按顺序原子执行多步 `add-effect` / `replace-fn` / `add-variant` 编辑；
- 所有操作均立即运行 `vitro_check::check_source` 并将结果打包为结构化 `EditResult`（包含 `ok`、`applied`、`diagnostics`、`error` 以及按 `--include-source` 显式附带的 `formatted_source`；当 `applied: true` 时 CLI 默认以退出码 `0` 返回，除非传入 `--strict-exit`）。

### 5.3 内置纯 `std` 语言服务器（`vitro lsp`）与调试服务器（`vitro debug --dap`）

`crates/vitro-cli/src/lsp.rs` 实现了零外部依赖的 JSON-RPC 2.0 语言服务器（`vitro lsp [--stdio]`），使用标准 `Content-Length` 帧协议与底层 `vitro_vm::json::parse_json` 解析消息，当前已覆盖：

- 生命周期：`initialize`、`initialized`、`shutdown`、`exit`；
- 实时诊断：`textDocument/didOpen`、`didChange`、`didSave`、`didClose` 触发 `vitro_check`（支持 `vitro.toml` 多文件上下文）并发布 `textDocument/publishDiagnostics`；
- 代码导航与智能辅助：`textDocument/hover`、`textDocument/definition`、`textDocument/completion`（含符号表与 `.` 点号能力方法补全）、`textDocument/documentSymbol`、`textDocument/formatting`（调用 `vitro_edit::format_source`）以及针对 `E2001` 的 `textDocument/codeAction`（调用 `vitro_edit::apply_add_effect` 自动生成 `Add effect ...` 修复）。

`crates/vitro-cli/src/dap.rs` 与 `crates/vitro-vm/src/debug.rs`（`DebugSession`）协同提供纯 `std` Content-Length 帧封装的 Debug Adapter Protocol（DAP）调试器（`vitro debug --dap [path]`），支持 `initialize`、`launch`、`setBreakpoints`、`configurationDone`、`threads`、`stackTrace`、`scopes`、`variables`、`evaluate`、`continue`、`next`、`terminate` 与 `disconnect`。
