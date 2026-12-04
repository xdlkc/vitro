# 第 11 章：Vitro 0.0.1 性能实测与五语言后端横评报告

本报告用统一、可复现的实测数据，把 **Vitro `0.0.1`** 放进真实后端与 AI Agent 研发场景里，与 **Rust、Go、Java、Python** 做一次直接对照。

> **先说怎么读这份报告**：先看下面这张 **30 秒总览图与 6 行成绩单** 就能掌握核心结论；接着按 **场景 1 → 场景 5** 看完每项实测图表和白话解读；所有环境明细、完整可复现源码和 JSON 原始报文全部收在文末 **附录** 中，按需展开即可。

---

## 30 秒看懂结论（结果先行）

![Vitro 0.0.1 本机实测成绩速览](./assets/ch11-overview.svg)

理解 Vitro 的性能，只要分清它的**两种模式**：
- **开发 / 沙箱模式（默认 `vitro run` / `vitro build`）**：不依赖 `rustc`，`2–3 ms` 完成检查与打包，内置 **200 万步防死循环护栏**，专门服务高频单元测试、AI Agent 试错与离线轨迹回放。
- **生产 / 原生模式（`vitro build --backend native`）**：编译为独立原生机器码并释放全部多核，专门用来跑重 CPU、并发服务和线上低延迟任务。

### 核心成绩单（Apple M6 · 12 核 · macOS 27.2.1 arm64）

| 实测场景 | Vitro `0.0.1` | Rust `1.99.1` | Python `3.9.6` | 一句话结论 |
| --- | --- | --- | --- | --- |
| **静态检查** (`hello`) | **`2.85 ms`** | `29.13 ms` | `21.02 ms`（仅语法） | Vitro 快 Rust **10.2×**、快 Python **7.4×** |
| **构建打包** (`task_hub` 4 模块) | **`2.77 ms`**（零 `rustc`） | —（单文件 `65.03 ms`） | 无需构建 | 默认 Bundle 打包 **毫秒级且无需 `rustc`** |
| **Hello 进程冷启动** | **VM `2.27 ms`** / **Native `3.16 ms`** | `4.42 ms` | `16.16 ms` | Vitro 进程启动明显快于 Python |
| **纯整数素数计算** (`N=500,000`) | **Native `11.98 ms`**（VM 触发防死循环保护） | `10.89 ms` | `490.31 ms` | Native 追平 Rust，比 Python 快 **40.9×** |
| **500 单 JSON 业务流水线** | **Native `10.12 ms`** / VM `103.43 ms` | **`3.62 ms`** | `23.47 ms` | 比 Python 快 **2.32×**，但因数组拷贝慢于 Rust **2.8×** |
| **12 核并发计算** (`parallel_map`) | **Native `21.64 ms`（4.40× 加速）** | **`21.19 ms`（4.57×）** | `5,928.51 ms`（0.96×） | 12 核加速追平 Rust，快 Python **274×** |
| **AI Agent 端到端修 Bug** (`pi + glm-5.3-flash`) | **`50.52 s` / 11 轮**（工具仅 `12.44 ms`） | **`20.68 s` / 4 轮** | **`14.97 s` / 5 轮** | 三者均过隐藏验收；Vitro 自动拦住 `E2001`/`E2002` 并录制回放，但多花在轮次与 Token 上 |

> **测试透明声明**：本机实测工具为 `vitro 0.0.1`、`rustc 1.99.1`、`Python 3.9.6`（每项 1 次预热 + 5 次计时取中位数）。因本机未安装 Go 与 JDK，**所有实测柱状图只绘制真实测出的数据，绝不估算或编造 Go/Java 跑分**；Go 与 Java 的工程特性对照放在第二部分。

---

## 第一部分：五组实测场景详解

### 场景 1：开发循环——改一次代码，查错、构建、启动要多久？

**测什么**：日常开发和 AI Agent 改完一行代码后，运行静态检查、打包构建和冷启动输出 `hello` 的端到端时间（越短越好）。

![场景 1：开发反馈、构建耗时与冷启动延迟对比](./assets/ch11-dev-loop.svg)

| 测试指标 | Vitro `0.0.1` (Bundle/VM) | Vitro `0.0.1` (Native) | Rust `1.99.1` | Python `3.9.6` |
| --- | --- | --- | --- | --- |
| **静态检查** (`hello` / `task_hub`) | **`2.85 ms`** / **`3.76 ms`** | 共用检查器 | `29.13 ms` (`--emit=metadata`) | `21.02 ms` (`py_compile`) |
| **构建耗时** (`hello` / `task_hub`) | **`2.19 ms`** / **`2.77 ms`**（零 `rustc`） | `145.16 ms` / `315.25 ms` | `65.03 ms` (`rustc -O`) | 无需构建 |
| **Hello 稳态冷启动** | VM **`2.27 ms`** / Bundle `6.83 ms` | **`3.16 ms`** | `4.42 ms` | `16.16 ms` |
| **Hello 产物体积** | **481 B**（依赖 `vitro` 2.83 MiB） | **459.8 KiB**（独立） | **459.5 KiB**（独立） | 83 B（依赖 CPython） |

**白话解读**：
1. **为什么 Vitro 检查这么快？** 它没有 Rust 的宏展开、复杂 Trait 求解和生命周期借用推理，前端纯内存直跑，所以 `vitro check` 比 `rustc` 快 **10 倍**。
2. **为什么默认 `bundle` 打包只要 2 ms？** 它把检查通过的模块打包成带 `#!/bin/sh` 引导头的轻量脚本（`task_hub` 4 个文件仅 `8.2 KiB`），全程不碰 `rustc`；代价是每次启动会多一次 `/bin/sh` 子进程开销（所以 Bundle 启动 `6.83 ms` 比直接 `vitro run` 的 `2.27 ms` 慢约 4 ms）。
3. **为什么 `--backend native` 构建较慢（145–315 ms）？** 因为首次测试采样时原生后端每次都要生成完整 Rust 代码（含共享运行时）再调本机 `rustc -O` 全量编译；但编出来的二进制体积（`459.8 KiB`）和启动速度（`3.16 ms`）与手写 Rust 几乎完全一致。

> **演进注记（后续迭代已落地）**：针对上述开发闭环痛点，后续迭代已落地两项关键加速：
> 1. **`vitro check --cache` 增量检查缓存**：基于模块源码、依赖元信息与 `vitro.toml` 的 SHA-256 摘要复用 `.vitro-cache/` 诊断缓存（命中即直接返回）；
> 2. **`libvitro_prelude.rlib` 预编译原生缓存与增量 `rustc`**：`--backend native` 现将共享运行时预先编译为 `target/vitro-native/prelude-<hash>/libvitro_prelude.rlib`（跨项目复用），并将用户模块拆分为独立 `.rs` 文件配合 `rustc -C incremental=...` 增量链接，`.build_stamp` 命中时直接跳过重编（详见[第 12 章](./12-toolchain-debug-and-agent-workflow.md)）。

---

### 场景 2：单核算力——纯计算与 SHA-256 哈希谁更快？

**测什么**：分别测试不依赖外部 C 库的纯整数试除素数计数（`N=10,000` 和 `N=500,000`），以及更贴近鉴权/签名场景的 `100,000` 轮链式 SHA-256 哈希。

![场景 2 & 3：CPU 计算与后端 JSON 业务流水线实测对比](./assets/ch11-compute-pipeline.svg)

| 计算负载 | Vitro VM | Vitro Bundle | Vitro Native | Rust `-O` | Python `3.9.6` |
| --- | --- | --- | --- | --- | --- |
| **素数计数 `N=10,000`** (`primes=1229`) | `31.21 ms` | `34.21 ms` | **`3.40 ms`** | **`3.21 ms`** | `17.82 ms` |
| **素数计数 `N=500,000`** (`primes=41538`) | 触发 200 万步沙箱护栏 | 同左 | **`11.98 ms`** | **`10.89 ms`** | `490.31 ms` |
| **10 万轮链式 SHA-256** | `104.05 ms` | `109.50 ms` | `54.99 ms`（纯 `std`） | `50.69 ms`（纯 `std`） | **`40.55 ms`**（OpenSSL C） |

**白话解读**：
1. **CPU 密集计算上，Vitro Native 追平 Rust**：在 50 万以内的素数计数中，Vitro Native（`11.98 ms`）只比手写 Rust（`10.89 ms`）慢约 `1 ms`，比 Python（`490.31 ms`）快 **40.9 倍**。
2. **为什么 VM 跑 50 万素数会停下来？** Vitro VM 故意设了 **200 万步执行上限**（`step_limit_exceeded`），专门防止 AI 写出死循环卡死测试管道；真正跑重计算任务时直接用 `--backend native` 即可。
3. **为什么 Python 在 SHA-256 上反而最快？** Python 的 `hashlib` 底层直接调用了 OpenSSL 在 Apple Silicon 上的 **ARMv8 硬件加密指令**；而 Vitro `0.0.1` 与本次对照的纯 `std` Rust 为了保持“零外部依赖”，使用的是纯软件位运算实现。

> **演进注记（后续迭代已落地）**：在保持零外部 Rust crate 依赖的前提下，后续迭代在标准库补齐了纯 `std` 的线性时间 Thompson NFA 正则引擎（`regex`）、`compress.{lz4_compress, lz4_decompress, crc32}`、`crypto`（HMAC-SHA256、JWT HS256、ChaCha20-Poly1305 AEAD）以及 `proto`（Protobuf v3 / gRPC / WebSocket）；对于确需接入宿主 C 库或硬件加速原语的场景，语言现已支持受控的显式 `effects [ffi.unsafe]`（`ffi.call_c` / `ffi.call_c_bytes` / `ffi.exec_plugin`，参见[第 10 章](./10-systems-stdlib-and-interop.md)）。同时，开发态 VM 仍保留 200 万步安全护栏与栈式字节码执行器。

---

### 场景 3：后端业务流水线——500 条订单 JSON 过滤与契约计算

**测什么**：模拟一个典型微服务节点——构造并解析 500 条订单 JSON，校验地区和金额，再经过闭包 `filter` → `map`（每次计算都执行 `requires`/`ensures` 契约检查）→ `fold` 求净总额（全部语言统一算出 `pipeline_total=499800`）。

| 执行方式 | 中位数耗时 | `min–max` 区间 | 与手写 Rust 对比 |
| --- | --- | --- | --- |
| **Rust `1.99.1` (`-O`, 纯 `std`)** | **`3.62 ms`** | 2.62–6.82 ms | 1.00×（基准） |
| **Vitro `0.0.1` Native (`--backend native`)** | **`10.12 ms`** | 9.60–19.05 ms | 慢 `2.80×`（**快 Python `2.32×`**） |
| **Python `3.9.6` (`json` stdlib)** | `23.47 ms` | 22.79–24.22 ms | 慢 `6.48×` |
| **Vitro `0.0.1` VM** | `103.43 ms` | 99.34–141.68 ms | 慢 `28.6×` |
| **Vitro `0.0.1` Bundle** | `114.25 ms` | 104.12–277.44 ms | 慢 `31.6×` |

**坦诚剖析——为什么首次采样时 Vitro Native (`10.12 ms`) 慢于手写 Rust (`3.62 ms`)？**
1. **`List.push` 当时尚未做写时复制（CoW）**：采样快照版本中每次 `orders = orders.push(o)` 都会拷贝整个底层数组，500 条数据累计产生平方级搬运；Rust `Vec::push` 是原地追加。
2. **JSON 按原始字符串重复扫描**：`json.get_int` / `json.get_str` 每次都要重扫原字符串（连同 `parse_object` 每单共扫 5 遍），Rust 和 Python 只解析 1 次后直接查字典。
3. **运行时契约与闭包分发开销**：Vitro 保留了每单的 `requires`/`ensures` 断言校验以及 `Arc<dyn Fn>` 动态分发，而手写 Rust 是零开销内联循环。

> **演进注记（后续迭代已落地）**：上述 1、2 号瓶颈在 P1/P2 迭代中均已系统性修复（上表保留首次基准采样时刻的实测数字）：
> - **`Arc::make_mut` 写时复制（CoW）与栈式字节码 VM**：虚拟机（`crates/vitro-vm/src/bytecode.rs`）已升级为密集整型槽位的扁平栈式字节码 VM，原生与 VM 均识别 `xs = xs.push(v)` / `m = m.set(k, v)` / `m = m.remove(k)` 自更新模式并编译为 `ListPushLocal` / `MapSetLocal` / `MapRemoveLocal`（原生侧为 `VitroList`/`VitroMap` + `std::mem::take` + `__vt_*_owned`），通过 `Arc::make_mut` 实现均摊 $O(1)$ 原地追加，同时保持历史快照不可变；
> - **结构化 JSON 编解码与零拷贝缓冲**：新增一次解析直出强类型结构体的 `json.decode::<T>` / `json.encode`（不再逐字段重扫原字符串），以及纯 `std` 的 `Bytes` CoW 切片与 `ByteBuf` 可变写入缓冲。

---

### 场景 4：12 核多核并行——`task.parallel_map` 能跑满多核吗？

**测什么**：在 Apple M6（12 逻辑核）上并行计算 12 块重计算素数统计（上限 `500,000` 至 `500,022`，总输出 `total_primes=498463`），对比单线程顺序执行与 12 核并发的真实耗时。

![12 核并发计算加速比实测](./assets/ch11-concurrency.svg)

| 语言与并发写法 | 单线程耗时 | 12 核并发耗时 | 加速比 | 核心写法差异 |
| --- | --- | --- | --- | --- |
| **Vitro `0.0.1` Native** (`task.parallel_map`) | `95.22 ms` | **`21.64 ms`** | **4.40×** | 只需签名加 `effects [task.spawn]`，**零生命周期/Send/Sync 标注** |
| **Rust `1.99.1 -O`** (`std::thread::scope`) | `96.93 ms` | **`21.19 ms`** | **4.57×** | 需手写 `std::thread::scope` 线程管理与结果归集 |
| **Python `3.9.6`** (`ThreadPoolExecutor(12)`) | `5,709.70 ms` | `5,928.51 ms` | **0.96×** | 受 **GIL 全局解释器锁**限制无法多核并行（比 Vitro 慢 **274×**） |

**白话解读**：
1. **并发几乎零抽象损耗**：Vitro Native 的 `task.parallel_map` 在底层直接用 `std::thread::scope` + `AtomicUsize` 做工作窃取，端到端 `21.64 ms` 与手写 Rust `21.19 ms` 几乎一致。
2. **为什么 12 核加速是 4.4× 而不是 12×？** 一方面 Apple M6 是大小核混合架构（2 核高性能 + 4 核能效核超线程/调度至 12 逻辑核），另一方面计时里包含了约 `3–4 ms` 的进程冷启动与线程创建成本（Rust 同样是 `4.57×`）。
3. **不用和借用检查器搏斗**：得益于值语义隔离，Vitro 闭包天然线程安全，写法上和 Go/Python 一样直观，却能拿到和 Rust 一样的多核原生速度。

---

### 场景 5：AI Agent 真实修 Bug 闭环实测（`pi` + Loom Hub `glm/glm-5.3-flash`）

**测什么**：把一个真实的**「订单退款服务（Order Refund Service）」**演化任务同时交给本机编程 Agent **`pi`（驱动 Loom Hub `glm/glm-5.3-flash`）**，在严格隔离环境下对比 **Vitro `0.0.1`（仅加载 [skills/vitro/SKILL.md](../../skills/vitro/SKILL.md)，且 `PATH` 中剔除 `rustc`）**、**Rust `1.99.1`** 与 **Python `3.9.6`**（Go 未在本机安装，附录提供等价任务模板）：

- **共同任务要求**：给 `OrderState` 新增 `Refunded` 状态、补全 `state_code`/`can_refund`、修复 `process_refund` 中缺失的金额校验（`<= 0`）、非 `Paid` 状态拦截与 5% 手续费扣减 bug，并补全测试（Vitro 额外要求用 `vitro test --trace-dir` 录制并离线 `vitro replay`）。

![场景 5：AI Agent 实测（pi + Loom Hub glm-5.3-flash）](./assets/ch11-agent-loop.svg)

| 实测指标（`pi + glm-5.3-flash`） | Vitro `0.0.1` (`+ SKILL.md`) | Rust `1.99.1` | Python `3.9.6` | Go（未装） |
| --- | --- | --- | --- | --- |
| **端到端总耗时** | `50.52 s` | `20.68 s` | **`14.97 s`** | — |
| **Agent 对话轮次 / 工具调用** | `11` 轮 / `10` 次（`read:2, bash:7, edit:1`） | **`4` 轮 / `4` 次**（`read:1, edit:1, bash:2`） | `5` 轮 / `5` 次（`read:2, write:2, bash:1`） | — |
| **Token 消耗（Input / Cache / Output）** | `37,661` / `54,656` / `4,627`（总计 **`96,944`**） | **`10,189`** / `192` / `1,776`（总计 **`12,157`**） | `12,051` / `256` / **`1,367`**（总计 `13,674`） | — |
| **工具链自动拦截的缺陷** | **`E2001` 漏写副作用 + `E2002` 2 处枚举漏分支** | 编译器拦住 `match` 漏分支（无副作用边界） | **编译期零拦截**（全靠手写单测兜底） | — |
| **隐藏行为验收 + 离线回放** | **7/7 通过 + `replay matched: true`（零 `rustc`）** | **5/5 通过 + `clippy` 零警告** | **6/6 + 隐藏验收通过** | — |

**白话解读（直面真实数据，不吹不黑）**：
1. **新语言冷启动确实能靠 `SKILL.md` 跑通，但目前更慢、更费 Token**：`glm-5.3-flash` 预训练几乎没见过 Vitro，加载 `SKILL.md` 让首轮输入多了约 `1,900` Token，加上按步调用 `vitro` 命令拆了 11 轮，总耗时（`50.52 s`）和 Token（`96,944`）明显高于自带海量语料的 Rust（`20.68 s` / `12,157`）与 Python（`14.97 s` / `13,674`）。
2. **实测直接揪出了两个 `vitro` CLI 工程摩擦点**（看日志才发现）：
   - `vitro edit --json` 每次都会把整份 `formatted_source` 塞进 JSON 返回，导致上下文一路滚雪球到每轮 `~12.5k` Token；
   - `vitro edit` 在文件还有待修错误（如 `E2002`）时会返回非零退出码 `1`，导致 Agent 习惯性写的 `vitro edit ... && vitro edit ...` 短路中断、被迫多花一轮重试。
3. **Vitro 真正的不可替代性在“确定性安全收口”**：`vitro check` 在第 1 秒就靠 `E2001` 揪出了权限越权写入，`vitro edit add-variant` 立刻自动标出了所有受 `Refunded` 影响的 `E2002` 函数，最后还零 `rustc` 完成了 `mock` 录制与离线 `vitro replay`（纯工具链 5 步总耗时仅 **`12.44 ms`**，不到整个 Agent 耗时的 **0.03%**）。把 `vitro edit` 加上精简输出开关并优化退出码后，轮次与 Token 还有巨大的下降空间。

> **演进注记（后续迭代已落地）**：本次基准直接指出的两项 CLI 摩擦已全部修复落地，并新增了面向 Agent 与 IDE 排障的工具链能力：
> - **`vitro edit batch` 原子批量编辑**：Agent 可在单次命令中通过 `--ops '<json>'` 或 `--ops-file` 串联多个 `add-variant`、`add-effect`、`replace-fn` AST 改写，末尾统一重检，任一步失败则原子回滚；
> - **默认省略 `formatted_source`（按需 `--include-source`）**：避免每次编辑把整份源码重复塞入 LLM 上下文；
> - **成功应用默认退出码 `0`（按需 `--strict-exit`）**：只要 `applied: true`（AST 编辑本身合法），默认即返回 `0`（待修 `E2002`/`E2001` 仍在 `diagnostics[]` 中精确报告），支持直接用 `&&` 串联多步工具调用；
> - **配套分析与调试工具**：新增特权副作用静态审计 `vitro audit --json`、VM 耗时剖析与火焰图 `vitro profile [--json | --flamegraph]`、内置 `vitro lsp --stdio` 以及 `vitro debug --dap` 源码级调试服务（详见[第 12 章](./12-toolchain-debug-and-agent-workflow.md)）。

---

## 第二部分：五语言后端全景横评（Vitro 0.0.1 vs Rust / Go / Java / Python）

把 5 门语言放在一起看，它们解决的其实是**不同阶段的问题**：

![五语言后端综合能力定位雷达图](./assets/ch11-5lang-radar.svg)

> **一图看清各自定位**：Vitro 把能力全点在了**极速反馈、副作用/契约护栏和 Agent 编辑回放**上；Rust 稳居**性能与系统控制**天花板；Go、Java、Python 分别代表**云原生并发、企业中间件生态、AI 语料第一语言**。

### 1. 语言与安全特性

| 维度 | Vitro `0.0.1` | Rust `1.99` | Go | Java `21+` | Python `3.x` |
| --- | --- | --- | --- | --- | --- |
| **类型与空值** | 强静态 + `Option`/`Result`（零 `null`） | 强静态 + `Option`/`Result`（零 `null`） | 静态类型 + 易错 `nil` | 强静态 + 仍存在 `null` | 动态类型（需外挂 `mypy`） |
| **内存模型** | 默认不可变值语义（零 `'a` 标注） | 所有权 + 借用检查（零 GC） | 并发三色 GC | G1/ZGC 分代 GC | 引用计数 + 循环 GC |
| **显式副作用** | **语言强制** `effects [...]`（`E2001`） | 无 | 无 | 仅部分 Checked Exception | 无 |
| **业务契约** | **内置** `requires`/`ensures` + 模糊测试 | 外部 crate / 断言 | 外部测试 | 注解校验 | 运行期断言 |
| **多态与生态** | `trait` / `impl` 接口 + `<T: Trait>` 约束 + `Fn`（零三方库） | 完整 Trait + `crates.io` | 接口 + 丰富标准库 | 成熟 OOP + Maven | 动态鸭子类型 + PyPI |

### 2. 操作系统与部署层

| 维度 | Vitro `0.0.1` | Rust | Go | Java (JVM) | Python |
| --- | --- | --- | --- | --- | --- |
| **部署产物** | Bundle（几 KiB）或 Native（~500 KiB） | 单文件原生二进制 | 单文件静态二进制（2–15 MiB） | `.jar` + JRE | `.py` + `venv` + C 扩展 |
| **最小容器镜像** | ~2–15 MiB (`scratch`/`distroless`) | ~2–15 MiB | ~5–20 MiB | ~80–250 MiB | ~120–250 MiB+ |
| **并发调度** | OS 线程 + `Channel` + `async`/`await` + `async_io` 反应堆 | OS 线程 + `tokio` 协程 | **M:N `goroutine`** + `netpoller` | OS 线程 + **虚拟线程** | 受 **GIL** 限制 / `asyncio` |
| **系统调用 / FFI** | 业务 I/O 全走显式 `capability`；宿主 C 库/插件通过受控 `effects [ffi.unsafe]`（`ffi.call_c` / `call_c_bytes` / `exec_plugin`）显式隔离 | 一等零开销 C FFI | `cgo`（有切栈成本） | JNI / FFM | C-API 生态极强 |

### 3. AI Agent 协作体验

| 维度 | Vitro `0.0.1` | Rust | Go | Java | Python |
| --- | --- | --- | --- | --- | --- |
| **局部推理成本** | **极低**：签名即见全部 I/O 权限 | 中：宏与 Trait 需跨文件追 | 较低：隐式魔法少 | 高：注解/AOP/DI 隐式多 | 高：动态类型难静态追踪 |
| **单次试错延迟** | **2–4 ms** | 单文件 ~30–65 ms，大工程秒级 | 百毫秒至秒级 | 数秒级 | 测试/类型检查百毫秒至秒级 |
| **AST 编辑与回放** | **原生内置** `edit` / `query` / `replay` | 需外搭框架 | `go/ast` + `mockgen` | 重度依赖 IDE/代理 | 文本 diff 易错行 |
| **LLM 语料熟悉度** | **很低（需配文档/Prompt 引导）** | 高 | 极高 | 极高 | **最高（LLM 母语）** |

> **未实测的 Go 与 Java 工程定位补充**：
> - **Go**：编译极快、交叉编译体验最好，凭借 `goroutine` + `netpoller` 在云原生高并发 I/O 服务中尾延迟和开发效率非常均衡，适合万级连接网关，但缺少和类型、空指针防护和副作用边界。
> - **Java（JDK 21+）**：启动偏慢、内存底噪高，但 HotSpot JIT 预热后的长稳吞吐非常强劲，加上 Spring/Kafka/数据库驱动生态几乎无可替代，依然是大型企业核心事务系统的首选。

---

## 第三部分：选型速查与 Vitro 0.0.1 的诚实短板

### 什么场景该选谁？

| 业务场景 | 首选 | 备选 | Vitro `0.0.1` 现阶段是否适合 |
| --- | --- | --- | --- |
| **数据库内核、网络代理、极低延迟基建** | **Rust** | C++ / Go | 不建议替代 Rust（缺少零拷贝指针与精细内存布局控制） |
| **万级并发微服务网关、云原生基础设施** | **Go** | Rust | 中小及中等高并发可用 OS 原生 `kqueue`/`epoll` + 有界工作池驱动的 `async_io` 与 `tcp.*_async` 反应堆；百万级极轻协程仍更适合 Go/Rust |
| **大型企业级 ERP / 金融中间件集成** | **Java** | Go / Rust | 不适合（缺少 ORM、主流数据库与消息中间件驱动） |
| **AI 编排、数据分析、快速胶水脚本** | **Python** | TypeScript / Go | 不争抢该场景（Vitro 定位于强静态后端，而非动态脚本） |
| **AI Agent 主导开发/审计的规则引擎、状态机、账本与合规服务** | **Vitro `0.0.1`** | Rust + 严苛 Lint | **最契合**：`12 ms` 闭环验证、防越权写入、自动契约测试、离线回放 |

### 诚实面对 Vitro `0.0.1` 的当前边界与近期演进

> 上文场景 1–5 保留首次基准采样时刻的实测数字；在随后的迭代演进中，JSON 结构体编解码（`json.encode`/`decode::<T>`）、HTTPS/`http.request`、嵌入式 SQLite 与纯 `std` PostgreSQL v3 协议客户端、远程 URL/注册表包缓存（`vitro add --url`/`--registry` + `$VITRO_CACHE_DIR`）、`List`/`Map`/`Bytes` `Arc::make_mut` 写时复制（CoW）+ 栈式字节码 VM、`ByteBuf`/`crypto`/`tls`/`proto`/`compress`/`regex`/`time`/`otel` 与受控 `ffi.unsafe`、`kqueue`/`epoll` 反应堆、Trait 默认方法/关联类型/`dyn Trait`、`vitro check --cache`、`libvitro_prelude.rlib` 预编译缓存、22 个 CLI 子命令（含 `audit`/`profile`/`lsp`/`debug --dap`）以及 `vitro edit batch` 均已合入同一 `0.0.1` 主干，详见[第 8–10 章](./08-modules-packages-and-data-io.md)与[第 12 章](./12-toolchain-debug-and-agent-workflow.md)。

1. **Trait 有意保持无生命周期的局部可推理模型**：已支持 `trait` 默认方法、关联类型（`type Item` / `Self::Item` / `T::Item`）、动态分发对象（`dyn Trait`）与 `<T: TraitA + TraitB>` 静态多态，仍刻意不引入 `'a` 生命周期参数与过程宏。
2. **暂无百万级无栈协程调度器**：已落地基于 `kqueue`/`epoll`/`poll` 的非阻塞 `tcp.*_async` 与 `async_io` 反应堆及有界工作池（`async fn` / `.await` / `Future<T>`），兼顾确定性测试与主流网络吞吐，但超大规模百万级协程扇出仍不及 Go `goroutine` 或 Rust `tokio`。
3. **原生 AOT 后端当前仍调用本地 `rustc`（已带预编译与增量缓存）**：`List`/`Map`/`Bytes` 已具备 `Arc::make_mut` 写时复制且 VM 已升级为栈式字节码执行器，`--backend native` 亦已通过 `libvitro_prelude.rlib` 预编译共享运行时与 `-C incremental=...` 大幅缩短增量重编耗时，但首次原生编译仍依赖本机存在 `rustc`。
4. **公网生态与大模型预训练语料仍在起步期**：现已支持本地路径、远程 URL 归档与 HTTP(S)/文件注册表依赖及 `$VITRO_CACHE_DIR` SHA-256 缓存，但公共包生态与 LLM 原生语料仍在积累，实际工程仍建议配合 `docs/cookbook/`、`skills/vitro/SKILL.md`、`vitro doc`、`vitro check --json` 与 `vitro lsp` 使用。

---

## 附录：测试环境与完整可复现源码

<details>
<summary>1. 软硬件环境、计时方法与工具链版本</summary>

| 项目 | 本机实测配置 |
| --- | --- |
| **硬件平台** | Apple M6（12 核 CPU，16 GiB 统一内存，`arm64`） |
| **操作系统** | macOS `27.2.1`（Build `26B131`，Darwin Kernel `27.2.0 arm64`） |
| **Vitro 工具链** | `vitro 0.0.1`（`$HOME/.vitro/bin/vitro`，`2,898,896 B` / `2.83 MiB`） |
| **Rust 工具链** | `rustc 1.99.1 (58cf8f9c3 2026-10-13)` / `cargo 1.99.1` |
| **Python 运行时** | `Python 3.9.6`（`/usr/bin/python3`） |
| **Go / JDK** | 未在本机安装（`which go` 未找到；`/usr/bin/java` 为空存根） |

- **计时方法**：通过 Python `subprocess.run` + `time.perf_counter()` 测量端到端墙钟时间；每项先做 **1 次预热**（消除 macOS 首次 Mach-O 签名校验抖动），再做 **5 次计时取中位数**。
- **零 `rustc` 隔离验证**：Vitro 的 `check`、`run`、`test`、`edit`、`replay` 和默认 `build`（Bundle）均在剔除 `$HOME/.cargo/bin` 的纯净环境 `PATH="$HOME/.vitro/bin:/usr/bin:/bin"` 下实测通过。

</details>

<details>
<summary>2. 全部 5 个可复现 Vitro 源码模块（均通过 vitro check，0 错误）</summary>

#### 基准 1：`hello.vt`

```vitro
module bench_hello

fn main() -> Unit effects [io.write] {
  io.println("hello vitro 0.0.1")
}
```

#### 基准 2A：`cpu_primes_10k.vt`（将 `10000` 改为 `500000` 即为重计算版）

```vitro
module bench_primes_10k

fn is_prime(n: Int) -> Bool
  requires n >= 2
{
  if n == 2 {
    return true
  }
  if n % 2 == 0 {
    return false
  }
  let mut d = 3
  while d * d <= n {
    if n % d == 0 {
      return false
    }
    d = d + 2
  }
  true
}

fn count_primes(limit: Int) -> Int
  requires limit >= 2
  ensures |c| c >= 1
{
  let mut count = 0
  let mut n = 2
  while n <= limit {
    if is_prime(n) {
      count = count + 1
    }
    n = n + 1
  }
  count
}

fn main() -> Unit effects [io.write] {
  let c = count_primes(10000)
  io.println("primes=" + to_string(c))
}
```

#### 基准 2B：`sha256_batch.vt`（输出 `c5f310c6...ba10af80`）

```vitro
module bench_sha256

fn run_batch(rounds: Int) -> String
  requires rounds >= 1
  ensures |h| h.len() == 64
{
  let mut acc = "vitro-bench-seed-0.0.1"
  let mut i = 0
  while i < rounds {
    acc = hash.sha256(acc + ":" + to_string(i))
    i = i + 1
  }
  acc
}

fn main() -> Unit effects [io.write] {
  let digest = run_batch(100000)
  io.println("sha256=" + digest)
}
```

#### 基准 3：`json_pipeline.vt`（输出 `pipeline_total=499800`）

```vitro
module bench_pipeline

struct Order {
  id: Int,
  region: String,
  amount_cents: Int,
  tier: String,
}

fn parse_order(raw: String) -> Result<Order, String> {
  let _parsed = json.parse_object(raw)?
  let id = match json.get_int(raw, "id") {
    Some(v) => v,
    None => 0,
  }
  if id <= 0 {
    return Err("missing or invalid id")
  }
  let region = match json.get_str(raw, "region") {
    Some(v) => v.trim().to_upper(),
    None => "",
  }
  if region.len() == 0 {
    return Err("missing region")
  }
  let amount_cents = match json.get_int(raw, "amount_cents") {
    Some(v) => v,
    None => 0,
  }
  if amount_cents <= 0 {
    return Err("amount must be positive")
  }
  let tier = match json.get_str(raw, "tier") {
    Some(v) => v.trim(),
    None => "standard",
  }
  Ok(Order {
    id: id,
    region: region,
    amount_cents: amount_cents,
    tier: tier,
  })
}

fn calc_net_cents(order: Order) -> Int
  requires order.amount_cents > 0
  ensures |net| net > 0
{
  if order.tier == "vip" {
    order.amount_cents - order.amount_cents / 10
  } else {
    order.amount_cents
  }
}

fn run_pipeline(rounds: Int) -> Int
  requires rounds >= 1
  ensures |total| total > 0
{
  let mut payloads: List<String> = []
  let mut i = 0
  while i < rounds {
    let region = if i % 3 == 0 {
      "cn-hangzhou"
    } else if i % 3 == 1 {
      "us-west"
    } else {
      "eu-central"
    }
    let tier = if i % 2 == 0 { "vip" } else { "standard" }
    let amt = 1000 + (i % 50) * 100
    let raw = json.object([
      json.pair("id", json.stringify_int(i + 1)),
      json.pair("region", json.stringify_str(region)),
      json.pair("amount_cents", json.stringify_int(amt)),
      json.pair("tier", json.stringify_str(tier)),
    ])
    payloads = payloads.push(raw)
    i = i + 1
  }

  let mut orders: List<Order> = []
  for raw in payloads {
    orders = match parse_order(raw) {
      Ok(o) => orders.push(o),
      Err(_) => orders,
    }
  }

  let qualified = orders.filter(|o| o.region == "CN-HANGZHOU" && o.amount_cents >= 2000)
  let nets = qualified.map(|o| calc_net_cents(o))
  nets.fold(0, |acc, v| acc + v)
}

fn main() -> Unit effects [io.write] {
  let total = run_pipeline(500)
  io.println("pipeline_total=" + to_string(total))
}
```

#### 基准 4：`bench_conc_parallel.vt`（12 核并发素数计数，输出 `total_primes=498463`）

```vitro
module bench_conc_parallel

fn is_prime(n: Int) -> Bool {
  if n == 2 {
    return true
  }
  if n % 2 == 0 {
    return false
  }
  let mut d = 3
  while d * d <= n {
    if n % d == 0 {
      return false
    }
    d = d + 2
  }
  true
}

fn count_primes(limit: Int) -> Int {
  let mut count = 0
  let mut n = 2
  while n <= limit {
    if is_prime(n) {
      count = count + 1
    }
    n = n + 1
  }
  count
}

fn main() -> Unit effects [task.spawn, io.write] {
  let chunks = [
    500000, 500002, 500004, 500006, 500008, 500010,
    500012, 500014, 500016, 500018, 500020, 500022,
  ]
  let counts = task.parallel_map(chunks, |limit| count_primes(limit))
  let total = counts.fold(0, |acc, c| acc + c)
  io.println("total_primes=" + to_string(total))
}
```

</details>

<details>
<summary>3. Rust / Python / Go / Java 等价对照源码（素数计数基准）</summary>

```rust
// cpu_primes.rs (rustc --edition 2024 -O cpu_primes.rs -o primes_rust)
fn is_prime(n: i64) -> bool {
    assert!(n >= 2);
    if n == 2 { return true; }
    if n % 2 == 0 { return false; }
    let mut d = 3i64;
    while d * d <= n {
        if n % d == 0 { return false; }
        d += 2;
    }
    true
}

fn count_primes(limit: i64) -> i64 {
    assert!(limit >= 2);
    let mut count = 0i64;
    let mut n = 2i64;
    while n <= limit {
        if is_prime(n) { count += 1; }
        n += 1;
    }
    assert!(count >= 1);
    count
}

fn main() {
    let limit: i64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(10_000);
    println!("primes={}", count_primes(limit));
}
```

```python
# cpu_primes.py (python3 cpu_primes.py 10000)
import sys

def is_prime(n: int) -> bool:
    assert n >= 2
    if n == 2: return True
    if n % 2 == 0: return False
    d = 3
    while d * d <= n:
        if n % d == 0: return False
        d += 2
    return True

def count_primes(limit: int) -> int:
    assert limit >= 2
    count, n = 0, 2
    while n <= limit:
        if is_prime(n): count += 1
        n += 1
    assert count >= 1
    return count

if __name__ == "__main__":
    limit = int(sys.argv[1]) if len(sys.argv) > 1 else 10_000
    print(f"primes={count_primes(limit)}")
```

```go
// cpu_primes.go (go build -o primes_go cpu_primes.go && ./primes_go 10000)
package main

import (
	"fmt"
	"os"
	"strconv"
)

func isPrime(n int64) bool {
	if n < 2 { panic("requires n >= 2") }
	if n == 2 { return true }
	if n%2 == 0 { return false }
	for d := int64(3); d*d <= n; d += 2 {
		if n%d == 0 { return false }
	}
	return true
}

func countPrimes(limit int64) int64 {
	if limit < 2 { panic("requires limit >= 2") }
	var count int64
	for n := int64(2); n <= limit; n++ {
		if isPrime(n) { count++ }
	}
	return count
}

func main() {
	limit := int64(10000)
	if len(os.Args) > 1 {
		if v, err := strconv.ParseInt(os.Args[1], 10, 64); err == nil { limit = v }
	}
	fmt.Printf("primes=%d\n", countPrimes(limit))
}
```

```java
// CpuPrimes.java (javac CpuPrimes.java && java CpuPrimes 10000)
public class CpuPrimes {
    static boolean isPrime(long n) {
        if (n < 2) throw new IllegalArgumentException("requires n >= 2");
        if (n == 2) return true;
        if (n % 2 == 0) return false;
        for (long d = 3; d * d <= n; d += 2) {
            if (n % d == 0) return false;
        }
        return true;
    }

    static long countPrimes(long limit) {
        if (limit < 2) throw new IllegalArgumentException("requires limit >= 2");
        long count = 0;
        for (long n = 2; n <= limit; n++) {
            if (isPrime(n)) count++;
        }
        return count;
    }

    public static void main(String[] args) {
        long limit = args.length > 0 ? Long.parseLong(args[0]) : 10_000L;
        System.out.println("primes=" + countPrimes(limit));
    }
}
```

</details>

<details>
<summary>4. 场景 5（pi + glm-5.3-flash）实测命令、Go 对等模板与完整回放报文</summary>

#### A. 隔离复现命令（`pi` + Loom Hub `glm/glm-5.3-flash`）

```bash
# Vitro（仅加载 skills/vitro/SKILL.md，PATH 中刻意剔除 rustc）
PATH="$HOME/.vitro/bin:$HOME/.local/bin:/usr/bin:/bin" pi \
  --provider hub --model glm/glm-5.3-flash \
  --print --mode json --no-session \
  --no-extensions --no-mcp --no-context-files --no-skills \
  --skill /path/to/vitro/skills/vitro/SKILL.md \
  "/skill:vitro ..."

# Rust / Python 对照（不加载额外 Skill）
PATH="$HOME/.cargo/bin:$HOME/.local/bin:/usr/bin:/bin" pi \
  --provider hub --model glm/glm-5.3-flash --print --mode json --no-session \
  --no-extensions --no-mcp --no-context-files --no-skills "..."
```

#### B. Go 等价初始缺陷模板（供装有 Go 的机器按同一 Prompt 复测）

```go
// order_service.go
package order

import "errors"

type OrderState int

const (
	Pending OrderState = iota
	Paid
	Cancelled
)

type AuditDb interface {
	Record(orderID int64, netCents int64)
}

func StateCode(s OrderState) string {
	switch s {
	case Pending:
		return "PENDING"
	case Paid:
		return "PAID"
	default:
		return "CANCELLED"
	}
}

func CanRefund(s OrderState) bool {
	return s == Paid
}

// Buggy starter: no amount <= 0 / non-Paid guard, no 5% fee deduction
func ProcessRefund(db AuditDb, orderID int64, amountCents int64, _ OrderState) (int64, error) {
	if db == nil {
		return 0, errors.New("missing audit db")
	}
	db.Record(orderID, amountCents)
	return amountCents, nil
}
```

#### C. 5 步微基准（`12.44 ms`）真实捕获 JSON 片段

Step 1 (`vitro check --json`) 捕获的诊断载荷：

```json
{
  "schema_version": "0.1",
  "ok": false,
  "files_checked": 1,
  "error_count": 1,
  "warning_count": 0,
  "diagnostics": [
    {
      "code": "E2001",
      "severity": "error",
      "file": "/tmp/vitro_bench_001/agent_loop/order_audit.vt",
      "span": {"start": 449, "end": 480, "line": 14, "col": 3, "end_line": 14, "end_col": 34},
      "message": "function `process_order` invokes effect `db.write`, which is not declared in its `effects [...]` clause",
      "hint": "Add `db.write` to the `effects [...]` list of `process_order`.",
      "fix": {"kind": "add_effect", "target_fn": "process_order", "effect": "db.write"}
    }
  ]
}
```

Step 5 (`vitro replay --json`) 离线重放回执：

```json
{
  "events_replayed": 3,
  "matched": true,
  "mismatch_reason": null,
  "recorded_outcome": "ok:()",
  "recorded_passed": true,
  "replayed_outcome": "ok:()",
  "replayed_passed": true,
  "schema_version": "0.1",
  "stdout": [],
  "target_kind": "test",
  "target_name": "process_order persists sha256 digest in sandbox"
}
```

</details>

---

> 上一章：[第 10 章：云原生系统标准库与外部互操作](./10-systems-stdlib-and-interop.md) · 下一章：[第 12 章：双后端构建、调试剖析与 Agent 工作流](./12-toolchain-debug-and-agent-workflow.md) · 返回 [目录](./README.md)
