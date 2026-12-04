# 第 12 章：双后端构建、调试剖析与 Agent 工作流

前十一章覆盖了 Vitro `0.0.1` 的核心语法、副作用边界、契约模糊测试、多文件包管理、异步反应堆、系统级标准库以及五语言基准实测。本章聚焦把代码真正交付生产与自动化协作的**工程工具链**：如何利用默认零 `rustc` 的 Bundle 字节码 VM 与带预编译缓存的 `--backend native` 双后端构建，如何用 `vitro check --cache`、`vitro audit` 与 `vitro profile` 做增量检查、安全审计与火焰图剖析，如何接入内置纯 `std` 的 `vitro lsp --stdio` 与 `vitro debug --dap` 源码级调试，以及如何构建高效率、低 Token 消耗的 AI Coding Agent 语义编辑闭环。

---

## 12.1 双后端构建与 CoW 栈式字节码 VM

`vitro build [--release] [--backend bundle|native] [--emit-rust] [-o <output>] [path]` 提供同一套静态检查前端驱动的**双执行后端**，并在 `vitro.toml` 工程下遵循与 Cargo 一致的 `target/debug/<pkg>` / `target/release/<pkg>` 目录布局：

| 对比维度 | `--backend bundle`（默认） | `--backend native`（原生 AOT） |
| --- | --- | --- |
| **外部工具依赖** | **零 `rustc` 依赖**（仅需 `vitro` 运行时） | 需本机 `rustc`（Edition 2024） |
| **产物形态** | `#!/bin/sh` 自举脚本头（调用 `vitro __exec`）+ `###VITRO_BUNDLE_V1###` + JSON 负载（`0o755`） | 独立平台原生机器码二进制 |
| **运行时引擎** | `vitro-vm` 扁平栈式字节码 VM（密集局部变量槽位 + `DEFAULT_MAX_STEPS = 2_000_000` 步防死循环护栏） | 降级 Rust 源码，支持多核无步数限制全速运行 |
| **集合写时复制（CoW）** | `Value::List(Arc<Vec<Value>>)` / `Value::Map(Arc<BTreeMap<ValueKey, Value>>)` + `ListPushLocal` / `MapSetLocal` / `MapRemoveLocal` 指令 | `VitroList<T>` / `VitroMap<K, V>` + `std::mem::take` + `__vt_push_owned` / `__vt_set_owned` / `__vt_remove_owned` |
| **构建增量加速** | 毫秒级序列化（`--release` 下输出紧凑 JSON） | 预编译共享运行时 **`libvitro_prelude.rlib`** + 分模块增量 `rustc -C incremental=...` |

### `libvitro_prelude.rlib` 预编译缓存与增量原生构建

在 `--backend native` 下，`vitro-codegen` 不会每次把整个运行时源码塞进单个 `.rs` 重新编译，而是执行两层内容寻址缓存：

1. **共享运行时预编译（`target/vitro-native/prelude-<hash>/`）**：将公共运行时 `prelude.rs` 编译为 `libvitro_prelude.rlib` 并写入 `.prelude_stamp`。同一机器上的后续构建（甚至跨不同 Vitro 项目）只要运行时指纹未变，直接通过 `--extern vitro_prelude=...` 复用，命令行末尾打印 `, prelude cached`。
2. **模块拆分与增量链接（`target/vitro-native/<hash>/`）**：将每个 `.vt` 模块拆分为 `m_<idx>_<slug>.rs` 与 `main.rs`，开启 `rustc --edition 2024 -O -C incremental=...`；若输出二进制与 `.build_stamp` 均命中缓存，则直接跳过 `rustc` 调用并打印 `, cached`。

```bash
# 1. 默认 Bundle 构建（零 rustc 依赖）
vitro build examples/task_hub
./examples/task_hub/target/debug/task_hub

# 2. 原生 AOT 构建（首次预编译 prelude，后续命中 prelude cached / cached）
vitro build --release --backend native examples/task_hub
./examples/task_hub/target/release/task_hub

# 3. 预览原生转译出的 Rust 源码，或安装/卸载/清理产物
vitro build --emit-rust examples/hello_service.vt
vitro install --backend native examples/task_hub
vitro uninstall task_hub
vitro clean examples/task_hub
```

### 构建与运行时语义一致性

- **契约与精化不打折**：`requires`、`ensures` 与精化类型校验在 Bundle（VM）与 Native 后端都会严格执行；`fn main() -> Result<Unit, String>` 返回 `Err(...)` 时打印错误并以退出码 `1` 退出。
- **测试桩自动剥离**：`vitro build`（包括 Bundle 与 Native）自动忽略 `test` 与 `mock` 声明，不会把沙箱测试桩带入生产产物。
- **CoW 历史快照严格不可变**：下面的完整示例展示了 `xs = xs.push(...)` 与 `m = m.set(...)` 自更新模式如何在 VM 字节码与 Native 后端下实现 `Arc::make_mut` 原地追加，同时保证历史快照绑定纹丝不动：

```vitro
module cookbook::ch12_cow_build

// 演示值语义写时复制（CoW）：自更新原地追加与历史快照隔离
fn build_ledger(count: Int) -> Int
  requires count >= 1
  ensures |total| total >= count
{
  let mut entries: List<Int> = []
  let mut i = 1
  while i <= count {
    // 字节码编译器识别 `entries = entries.push(...)` 为 ListPushLocal（Arc::make_mut）
    entries = entries.push(i * 10)
    i = i + 1
  }
  // 保留历史快照：后续修改 entries 不会污染 snap_len
  let snap = entries
  entries = entries.push(999)
  let mut balances: Map<String, Int> = Map::new()
  balances = balances.set("base", snap.len())
  balances = balances.set("latest", entries.len())
  let base_n = match balances.get("base") {
    Some(v) => v,
    None => 0,
  }
  let latest_n = match balances.get("latest") {
    Some(v) => v,
    None => 0,
  }
  base_n + latest_n
}

fn main() -> Result<Unit, String> effects [io.write] {
  let score = build_ledger(100)
  io.println("cow_ledger_score=" + to_string(score))
  Ok(())
}

test "CoW self-update preserves historical snapshots" {
  let mut xs = [1, 2, 3]
  let snap = xs
  xs = xs.push(4)
  assert(snap.len() == 3, "historical snapshot remains length 3")
  assert(xs.len() == 4 && xs[3] == 4, "updated binding has new item")
  assert(build_ledger(5) == 11, "5 + 6 == 11")
}
```

---

## 12.2 增量静态检查、特权审计与 VM 剖析

### 1. 增量检查缓存：`vitro check --cache`

在大型多模块工程或 CI 流水线中，可以使用 `--cache`（或指定 `--cache-dir <dir>`）按模块源码、依赖元信息与 `vitro.toml` 的 SHA-256 摘要复用静态检查结果：

```bash
# 默认将缓存写入工程根目录的 .vitro-cache/
vitro check --cache examples/task_hub
# 首次: OK: checked 4 file(s), 0 errors, 0 warnings (cache: 0 hit, 4 miss)
# 再次: OK: checked 4 file(s), 0 errors, 0 warnings (cache: 4 hit, 0 miss)

# Agent/CI 也可指定隔离缓存目录并获取 JSON 命中统计
vitro check --json --cache --cache-dir /tmp/vitro-check-cache examples/cloud_gateway.vt
```

启用 `--cache` 时，`--json` 输出会在顶层追加 `"cached": true`、`"cache_hits"` 与 `"cache_misses"` 字段。

### 2. 特权副作用静态审计：`vitro audit`

在代码审查、合并门禁或接入第三方包前，`vitro audit [--json] [path]` 会扫描所有函数与 `impl` 方法的直接调用和传递调用图，精确标出触及 **6 类特权副作用**（`ffi.unsafe`、`net.tcp`、`net.http`、`fs.write`、`db.write`、`sys.signal`）的函数及其调用链（同时保留 `sys.random`、`obs.trace` 等非特权副作用供全景查验）：

```bash
vitro audit examples/cloud_gateway.vt
vitro audit --json examples/mini_redis.vt
```

`--json` 输出包含 `modules_audited`、`functions_audited`、`privileged_count`、`privileged_effects[]` 以及 `entries[]`（含 `declared_effects`、`direct_effects`、`transitive_effects`、`privileged_effects`、`direct_calls[]` 与 `transitive_calls[]`）。

### 3. VM 性能剖析与火焰图：`vitro profile`

遇到性能热点时，`vitro profile [--json | --flamegraph] [path] [-- <args...>]` 会在通过静态检查后于确定性 VM 剖析器下执行入口 `fn main()`（支持 `async fn main()` 与 `-- <args...>` 透传 `env.args()`）：

```bash
# 1. 人类可读耗时表（按 self_ns 降序）
vitro profile examples/cloud_gateway.vt

# 2. 机器可读 JSON（含 calls / self_ns / total_ns / folded_stacks）
vitro profile --json examples/k8s_reconciler.vt

# 3. 导出标准折叠调用栈（caller;callee ns），配合 flamegraph.pl 或 speedscope 可视化
vitro profile --flamegraph examples/mini_redis.vt > mini_redis.folded
```

> [!NOTE]
> `--json` 与 `--flamegraph` 互斥，同时传入会返回参数错误退出码 `2`；若被剖析程序在运行期返回 `Err(...)` 或发生 panic，`vitro profile --json` 会输出 `ok: false` 与 `error` 并返回退出码 `1`。

---

## 12.3 内置 LSP 与 DAP 调试服务

Vitro 将编辑器智能提示与源码级断点调试直接集成在单个 `vitro` 二进制内（全部纯 Rust `std` + `Content-Length` 帧封装，零外部插件二进制）：

### 1. 语言服务器：`vitro lsp --stdio`

启动命令：`vitro lsp --stdio`。当前已覆盖核心 LSP 能力：

- **实时多文件诊断**：`didOpen` / `didChange` / `didSave` / `didClose` 自动识别所属 `vitro.toml` 工程上下文并发布精确诊断；
- **悬停与跨模块跳转**：`textDocument/hover` 展示签名、`effects`、契约数与内建能力文档；`textDocument/definition` 支持本文件与跨模块跳转；
- **补全、大纲与格式化**：`textDocument/completion`（输入 `json.` / `http.` / `async_io.` / `sqlite.` / `pg.` / `tcp.` / `crypto.` 等自动提示方法签名）、`textDocument/documentSymbol` 与 `textDocument/formatting`；
- **`E2001` 一键快速修复**：`textDocument/codeAction` 自动为缺少 `effects [...]` 的函数生成 `"Add effect ..."` 代码补丁。

### 2. Debug Adapter Protocol 调试服务：`vitro debug --dap`

通过标准 DAP 协议对接 VS Code、Neovim（`nvim-dap`）或自定义调试客户端：

```bash
# 可选传入默认程序路径；若客户端 launch 未指定 arguments.program 则自动回退到该路径
vitro debug --dap examples/cloud_gateway.vt
```

- **握手能力（`initialize`）**：声明 `supportsConfigurationDoneRequest: true`、`supportsEvaluateForHovers: true` 与 `supportsTerminateRequest: true`；
- **支持的请求**：`initialize`、`launch`（支持 `arguments.program`、`arguments.args` 与 `arguments.stopOnEntry`）、`setBreakpoints`、`configurationDone`、`threads`、`stackTrace`（支持 `startFrame` / `levels`）、`scopes`、`variables`、`evaluate`、`continue`、`next`（单步越过）、`terminate` 与 `disconnect`；
- **主动事件**：`initialized`、`stopped`（`entry` / `breakpoint` / `step` / `pause` / `exception`）、`output`（`stdout` / `stderr`）、`exited` 与 `terminated`。

---

## 12.4 规范排版与 API 文档：`vitro fmt` 与 `vitro doc`

- **`vitro fmt [--check] [path...]`**：将 `.vt` 文件格式化为唯一幂等规范形式（2 空格缩进、运算符优先级括号规范化、保留全部独立行与行尾 `//` 注释、文件尾换行）。在 CI 中使用 `--check` 时，若存在未格式化文件则返回退出码 `1`。
- **`vitro doc [-o <dir>] [path]`**：扫描工程或单文件中的 `pub` 导出项及其前置 `//` / `///` 注释、签名、`effects` 与 `requires`/`ensures` 契约，生成 `index.md` 与 `<module>.md` 到 `target/doc/`（可用 `-o <dir>` 覆盖）。

```bash
vitro fmt --check examples/task_hub
vitro doc examples/task_hub
```

---

## 12.5 AI Coding Agent 语义编辑闭环：`query` + `edit batch`

第 11 章的实测表明，传统“行号切片 + 字符串替换”或单步串行调用不仅容易破坏花括号和注释，还会因重复回传全文而浪费大量上下文 Token。Vitro 为 AI Coding Agent 提供了专用的 AST 级查询与原子批量改写闭环：

```mermaid
flowchart LR
  Query["1. 查询符号与影响面 (vitro query --json --impact)"] --> Batch["2. 原子批量 AST 编辑 (vitro edit --json batch)"]
  Batch -->|"applied: true (exit 0)"| Check["3. 增量静检与审计 (vitro check --cache && vitro audit)"]
  Check -->|"E2001 / E2002"| Batch
  Check -->|"ok: true"| Verify["4. 测试录制与回放 (vitro test --trace-dir && vitro replay)"]
  Verify -->|"全部通过"| Build["5. 构建交付 (vitro build --release)"]
```

### 第一步：精准定位影响面（`vitro query`）

```bash
# 查看模块内全部符号、签名、effects、契约数与成员
vitro query --json examples/task_hub/src/models.vt

# 影响面分析：列出所有引用或调用目标符号的上游函数、结构体、枚举、mock 与 test
vitro query --json --impact examples/task_hub/src/models.vt TaskStatus
```

### 第二步：单次原子批量编辑（`vitro edit batch`）

`vitro edit` 支持 `add-effect`、`replace-fn`、`add-variant` 与 **`batch`** 四种操作，全部在 AST 层校验语法、保留注释、规范格式化并立即运行静态检查：

```bash
# 推荐：使用 batch 在一次调用内原子完成枚举扩展 + 函数体更新 + 副作用补齐
vitro edit --json batch path/to/service.vt --ops '[
  {"op": "add-variant", "target": "OrderState", "value": "Refunded"},
  {"op": "replace-fn", "target": "can_refund", "value": "{ match s { OrderState::Paid => true, _ => false } }"},
  {"op": "add-effect", "target": "process_refund", "value": "io.write"}
]'

# 也可从文件或 stdin 读取操作列表（--ops-file -）
vitro edit --json batch path/to/service.vt --ops-file ops.json
```

`vitro edit --json` 针对第 11 章实测暴露的 Agent 痛点做了三项关键设计：

1. **原子回滚**：`batch` 在内存中依次应用每一步 AST 改写，仅在末尾统一跑一次格式化与静态检查；任意一步语法或目标不存在，整体回滚不写盘（`applied: false`，退出码 `1`）。
2. **默认精简上下文（按需 `--include-source`）**：JSON 输出默认省略 `formatted_source` 字段，避免每次编辑都把整份源码塞进 LLM 对话历史；仅在确实需要回读全文件时传入 `--include-source`。
3. **成功应用即返回退出码 `0`（按需 `--strict-exit`）**：只要 AST 改写本身合法并成功落盘（`applied: true`），即使模块仍存在待补齐的 `E2002`（例如刚添加完枚举变体后的非穷尽 `match`），默认也返回退出码 `0`（并在 `diagnostics[]` 中精确标出剩余错误），从而支持用 `&&` 安全串联后续命令；若用于 CI 强门禁，只需追加 `--strict-exit` 即可在 `ok: false` 时返回 `1`。

### 可用于工具链演练的完整示例

将下方自包含模块保存为 `ch12_workflow.vt` 后，可一气呵成体验 `query --impact`、`edit --dry-run`、`check --cache`、`audit`、`profile` 与双后端构建：

```vitro
module cookbook::ch12_workflow

// 任务状态枚举：可用 `vitro edit batch` 追加新变体并借助 E2002 定位待补分支
enum TicketState {
  Open,
  Triaged(Int),
  Closed,
}

struct Ticket {
  id: Int,
  state: TicketState,
}

fn state_weight(s: TicketState) -> Int {
  match s {
    TicketState::Open => 1,
    TicketState::Triaged(sev) => if sev > 0 { sev * 2 } else { 0 },
    TicketState::Closed => 0,
  }
}

// 批量聚合权重，包含纯计算与可剖析热点
fn score_tickets(items: List<Ticket>) -> Int
  requires items.len() >= 1
  ensures |total| total >= 0
{
  let mut sum = 0
  for item in items {
    sum = sum + state_weight(item.state)
  }
  sum
}

fn main() -> Result<Unit, String> effects [io.write] {
  let batch = [
    Ticket { id: 1, state: TicketState::Open },
    Ticket { id: 2, state: TicketState::Triaged(3) },
    Ticket { id: 3, state: TicketState::Closed },
  ]
  let score = score_tickets(batch)
  io.println("ticket_score=" + to_string(score))
  Ok(())
}

test "ch12 ticket scoring and workflow" {
  let items = [
    Ticket { id: 10, state: TicketState::Open },
    Ticket { id: 11, state: TicketState::Triaged(4) },
  ]
  assert(score_tickets(items) == 9, "1 + 4*2 == 9")
}
```

---

## 小结与练习

- **核心要点**：开发期以 `vitro check --cache`、`vitro audit`、`vitro profile` 与 `vitro build`（Bundle 字节码 VM）实现毫秒级安全验证；交付期用 `--backend native` 借助 `libvitro_prelude.rlib` 与 `-C incremental` 增量生成高性能原生二进制；编辑器与 Agent 通过 `vitro lsp --stdio`、`vitro debug --dap`、`vitro query --impact` 与 `vitro edit batch` 共享同一套语义引擎。
- **动手练习**：将上面的示例保存为 `/tmp/ch12_workflow.vt`，依次执行：
  1. `vitro query --json --impact /tmp/ch12_workflow.vt TicketState`
  2. `vitro edit --json --dry-run batch /tmp/ch12_workflow.vt --ops '[{"op":"add-variant","target":"TicketState","value":"Escalated"}]'`（观察 `applied: true`、`exit 0` 与返回的 `E2002` 位置）
  3. `vitro audit --json /tmp/ch12_workflow.vt && vitro profile --flamegraph /tmp/ch12_workflow.vt`
  4. `vitro build --release --backend native /tmp/ch12_workflow.vt -o /tmp/ch12_workflow_bin && /tmp/ch12_workflow_bin`

---

> 上一章：[第 11 章：后端语言深度横评与实测基准报告](./11-backend-benchmark-comparison.md) · 下一章：[第 13 章：综合实战——多文件服务与系统级旗舰案例](./13-capstone-systems-services.md) · 返回 [目录](./README.md)
