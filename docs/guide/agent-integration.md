# AI Coding Agent 集成指南

Vitro 从词法、类型系统到 CLI 协议均围绕 **AI Coding Agent 自动化协作**设计：零隐式魔法降低上下文推理成本，`--json` 结构化输出消除正则解析脆弱性，`vitro query --impact` 与 `vitro edit` 实现 AST 级精确改写，`--trace-dir` + `vitro replay` 将线上的偶发故障转化为可离线复现的确定性回归测试，内置 `vitro lsp` 让编辑器与 Agent 共享同一套语义服务。

> 返回 [用户文档首页](./README.md) · 配套便携 Skill 模板：[skills/vitro/SKILL.md](../../skills/vitro/SKILL.md)

---

## 1. 接入 Portable Skill：`skills/vitro/SKILL.md`

仓库根目录自带面向 Coding Agent 的标准技能描述文件 [skills/vitro/SKILL.md](../../skills/vitro/SKILL.md)（YAML frontmatter `name: vitro`）。

文件中浓缩了 Agent 编写与修改 `.vt` 代码所需的最短上下文：
- **Agent-First CLI 工作流**：优先使用 `--json` 与 `vitro edit`，禁止盲目行号文本拼接。
- **精确 `.vt` 语法速查**：强制 `module <name>` 文件头、函数子句顺序（`fn ... -> ... effects [...] requires ... ensures ... { ... }`）、`Enum::Variant` 显式限定、`let mut` 规则、CoW 集合赋值规范、`Trait`/`dyn Trait` 与 `async`/`await` 约束。
- **标准能力与诊断码速查表**：避免 Agent 猜测不存在的方法名或漏写 `effects [...]`。

你可以直接将该文件软链或复制到支持 Agent Skills 的工具目录（如 `~/.agents/skills/vitro/` 或项目级 `.agents/skills/vitro/`），或在系统提示中引用它。

---

## 2. 推荐的 Agent 自动化修改闭环

```mermaid
flowchart LR
  Inspect["1. 检索符号与影响面 (vitro query --json --impact)"] --> Edit["2. AST 语义编辑预览 (vitro edit --json --dry-run)"]
  Edit --> Apply["3. 落盘编辑或修复代码"]
  Apply --> Check["4. 静态校验 (vitro check --json)"]
  Check -->|"E2001 (fix.effect)"| AddEff["vitro edit add-effect"]
  AddEff --> Check
  Check -->|"E2002 / E2003 / E2004"| Apply
  Check -->|"ok: true"| Test["5. 运行单测与 24 轮契约模糊测试 (vitro test --json --trace-dir)"]
  Test -->|"失败用例"| Replay["6. 离线回放与诊断 (vitro replay --json)"]
  Replay --> Apply
  Test -->|"ok: true"| Done["7. 打包或原生构建 (vitro build)"]
```

---

## 3. `--json` 机器可读诊断、审计与性能剖析

### 3.1 `vitro check --json [--cache] [--cache-dir <dir>]` 输出结构

执行 `vitro check --json [path...]` 时，标准输出返回稳定的 `schema_version: "0.1"` JSON 对象（对应实现见 `crates/vitro-check/src/diagnostic.rs`）；传入 `--cache`（或 `--cache-dir <dir>`）时，会按模块源码、依赖元信息与 `vitro.toml` 的 SHA-256 摘要复用 `.vitro-cache/` 缓存，并在 JSON 顶层追加 `cached`、`cache_hits` 与 `cache_misses` 字段：

```json
{
  "schema_version": "0.1",
  "ok": false,
  "files_checked": 1,
  "error_count": 1,
  "warning_count": 0,
  "cached": false,
  "cache_hits": 0,
  "cache_misses": 1,
  "diagnostics": [
    {
      "code": "E2001",
      "severity": "error",
      "file": "examples/hello_service.vt",
      "span": { "start": 120, "end": 145, "line": 8, "col": 3, "end_line": 8, "end_col": 28 },
      "message": "call to `io.println` requires effect `io.write`",
      "hint": "Add `io.write` to `effects [...]` of `main`.",
      "fix": { "kind": "add_effect", "target_fn": "main", "effect": "io.write" }
    }
  ]
}
```

当检测到 `E2001` 时，`diagnostics[].fix` 会自动给出可机读的 `{"kind": "add_effect", "target_fn": "...", "effect": "..."}` 修复载荷，Agent 可直接调用 `vitro edit add-effect` 完成修复。

### 3.2 特权副作用审计与 VM 剖析：`vitro audit` 与 `vitro profile`

在审查未知 PR、第三方依赖或合并前门禁时，Agent 可先通过静态审计定位特权副作用边界，再在确定性 VM 下剖析热点函数：

```bash
# 1. 静态审计直接或间接触及特权副作用的函数
vitro audit --json examples/mini_redis.vt

# 2. 在 VM 剖析器下执行 main() 并返回 JSON 耗时报告（或 --flamegraph 导出折叠栈）
vitro profile --json examples/k8s_reconciler.vt
vitro profile --flamegraph examples/mini_redis.vt > mini_redis.folded
```

- **`vitro audit --json [path]`**：扫描工程或模块全部函数及 `impl` 方法的直接和传递调用边，聚焦 6 类特权副作用（`ffi.unsafe`、`net.tcp`、`net.http`、`fs.write`、`db.write`、`sys.signal`；同时在 `direct_effects` 与 `transitive_effects` 中保留 `sys.random`、`obs.trace` 等非特权副作用），返回：
  - `schema_version`、`modules_audited`、`functions_audited`、`privileged_count`、`privileged_effects[]`；
  - `entries[]`：每条记录包含 `module`、`file`、`function`、`line`、`declared_effects`、`direct_effects`、`transitive_effects`、`privileged_effects`、`direct_calls[]` 与 `transitive_calls[]`。
- **`vitro profile [--json | --flamegraph] [path] [-- <args...>]`**：
  - `--json` 返回 `schema_version`、`ok`、`file`、`module`、`total_ns`、`return_value`、`return_display`、`entries[]`（`module`、`name`、`calls`、`total_ns`、`self_ns`）与 `folded_stacks`（运行时异常返回 `ok: false` 与 `error`，退出码 `1`）；
  - `--flamegraph` 输出标准折叠栈文本（`caller;callee ns`），可直接喂给 `flamegraph.pl` 或 speedscope（`--json` 与 `--flamegraph` 互斥，同时传入返回退出码 `2`）。

### 3.3 完整诊断错误码与 Agent 处理策略

| 代码 | 级别 | 触发原因 | Agent 自动修复建议 |
| --- | --- | --- | --- |
| `E0001` | `error` | 词法、语法（如缺少文件首行 `module <name>`、函数头 `requires`/`ensures` 写在 `effects` 之前）、`vitro.toml` 或 `vitro.lock` 格式错误 | 按 `span` 行列号修正语法或子句顺序 |
| `E1001` | `error` | 未定义符号、枚举变体未加类型限定（如写了 `Pending` 而非 `OrderState::Pending`）、缺失模块文件或单文件模式下出现无法解析的 `import` | 使用 `vitro query` 核对导出符号与模块路径 |
| `E1002` | `error` | 重复定义（顶层符号、结构体字段、枚举变体、参数、泛型参数或 `import` 引入重名） | 重命名冲突符号或改用模块限定导入 `import mod` |
| `E1003` | `error` | 检测到模块或包之间的循环 `import` | 抽取公共类型到独立基础模块打破循环 |
| `E1004` | `error` | 跨模块或跨包访问未标记 `pub` 的私有符号 | 在被引用符号声明前添加 `pub` |
| `E2001` | `error` | 调用带副作用的能力或函数（含闭包内调用穿透）但未在 `effects [...]` 中声明 | 直接读取 `fix.target_fn` 与 `fix.effect`，执行 `vitro edit --json add-effect` |
| `E2002` | `error` | 非穷尽 `match`（枚举、`Option<T>` 或 `Result<T, E>` 存在未覆盖变体） | 补全缺失分支或显式添加 `_ => ...` 兜底分支 |
| `E2003` | `error` | 类型不匹配、泛型实参数量或 Trait 约束不满足、非全路径确定返回、循环外 `break`/`continue`、在同步函数中非法使用 `.await` 或 `?`、`dyn Trait` 违反对象安全（含关联类型或 `Self` 参数/返回值）、`mock` 签名不匹配 | 检查函数签名与全路径返回值；`dyn Trait` 去除关联类型与 `Self` |
| `E2004` | `error` | 对未使用 `let mut` 声明的不可变绑定重新赋值 | 将变量绑定改为 `let mut`，或改用新绑定接收 CoW 集合返回值 |
| `W3001` | `warning` | 函数签名声明了 `effects`，但函数体及其闭包内从未调用对应能力 | 清理冗余的 `effects` 声明 |
| `W3002` | `warning` | 在同块内紧跟 `return`、`break`、`continue` 或全分支发散的 `if`/`match` 之后存在不可达语句或尾表达式 | 删除死代码或调整控制流分支 |

---

## 4. 符号查询与影响面分析：`vitro query`

在修改任何结构定义、函数签名或副作用之前，Agent 应先查询模块上下文，避免漏改调用方：

```bash
# 列出模块或工程中的全部符号、精确签名、effects、契约数与成员
vitro query --json examples/task_hub/src/models.vt

# 精确查询单个符号
vitro query --json examples/ledger.vt transfer

# 影响面分析：列出所有引用/调用目标符号的顶层条目（含 fn/struct/enum/trait/impl/test/mock）
vitro query --json --impact examples/task_hub/src/models.vt Task
```

- **单模块返回结构**（`vitro query --json`）：包含 `file`、`module`、`filter` 与 `symbols[]`，其中每个符号条目包含 `kind`、`name`、`signature`、`line`、`contracts`、`effects`、`members`、`impact`。
- **多模块工程返回结构**：若筛选结果命中多个模块，返回 `{"schema_version": "0.1", "reports": [...]}`。
- **影响面返回结构**（`vitro query --json --impact`）：单模块返回 `{"schema_version": "0.1", "file": "...", "module": "...", "symbol": "...", "callers": [...]}`；多模块工程返回 `{"schema_version": "0.1", "symbol": "...", "reports": [...]}`。

---

## 5. AST 级语义编辑：`vitro edit`

相较于容易破坏花括号、丢失注释或产生半成品文本的正则/行切片替换，`vitro edit` 直接操作解析后的 AST，保留 `//` 注释、自动调用 `format_module` 规范化排版，并立即运行静态检查返回诊断：

```bash
# 1. 推荐：单次原子批量编辑（add-variant + add-effect + replace-fn 合并一次执行，末尾统一重检）
vitro edit --json batch examples/ledger.vt --ops '[
  {"op": "add-variant", "target": "TransferErr", "value": "RateLimited(Int)"},
  {"op": "add-effect", "target": "transfer", "value": "io.write"}
]'

# 2. 也可从文件或 stdin 传入批量操作（--ops-file -）
vitro edit --json batch examples/ledger.vt --ops-file ops.json

# 3. 单步预览追加副作用（--dry-run 不写入磁盘）
vitro edit --json add-effect --dry-run examples/hello_service.vt evaluate_request io.write

# 4. 为枚举追加新变体；默认 exit 0，可用 && 串联后续命令（CI 门禁加 --strict-exit）
vitro edit --json add-variant examples/ledger.vt TransferErr "RateLimited(Int)" && \
  vitro check --json examples/ledger.vt

# 5. 如需回看格式化后的完整源码，显式传入 --include-source
vitro edit --json --include-source --dry-run replace-fn examples/hello_service.vt helper '{ 42 }'
```

### `vitro edit --json` 响应结构

对应 `crates/vitro-edit/src/result.rs`：

```json
{
  "schema_version": "0.1",
  "ok": false,
  "applied": true,
  "file": "examples/ledger.vt",
  "operation": "add_enum_variant",
  "error_count": 1,
  "warning_count": 0,
  "diagnostics": [
    { "code": "E2002", "severity": "error", "message": "non-exhaustive match ..." }
  ],
  "error": null
}
```

> [!TIP]
> 1. **精简上下文默认开启**：`vitro edit --json` 默认省略 `formatted_source` 字段，避免每次编辑把整份源码重复塞入 Agent 对话上下文；仅在显式传入 `--include-source` 时附带。
> 2. **区分 `applied` 与 `ok` 及退出码**：`applied: true` 表示 AST 编辑与规范格式化本身语法合法，默认即返回退出码 `0`（方便 `&&` 连续执行多步修改）；若 `ok: false`（例如 `add-variant` 后已有 `match` 不再穷尽触发了 `E2002`），`diagnostics[]` 会精确指出待补齐的文件与行号（传入 `--strict-exit` 可在 `ok: false` 时返回退出码 `1`）。`batch` 模式下若任一步失败，则原子回滚并返回 `applied: false`、退出码 `1`。

---

## 6. 契约模糊测试与确定性轨迹回放：`vitro test` + `vitro replay`

### 6.1 自动 24 轮 `SplitMix64` 契约模糊测试

运行 `vitro test [--json] [--trace-dir <dir>] [path...]` 时，VM 不仅执行所有显式 `test "..."` 单元测试，还会自动扫描同时满足以下条件的函数，使用确定性种子伪随机生成器 `SplitMix64`（`DEFAULT_FUZZ_ITERATIONS = 24`）生成合法输入（满足精化类型与 `requires` 前置条件）并校验函数执行是否满足 `ensures` 后置条件：
- 非 `async` 且非泛型（无 `type_params`）的同步函数；
- 声明了 `requires` / `ensures` 或参数使用了精化类型别名；
- 函数体内所有调用均为纯计算或已被模块级 `mock` 覆写。

若发现反例，测试报告会以 `contract_fuzz::<module>::<fn_name>` 命名并输出 `counterexample` 与 `error`。

### 6.2 `--trace-dir` 录制与 `vitro replay` 离线回放

```bash
# 运行测试并将每次执行的能力调用序列录制为 JSON 轨迹
vitro test --json --trace-dir target/traces examples/ledger.vt

# 离线确定性重放（零真实 I/O），并比对结果是否偏移
vitro replay --json target/traces/<trace_file>.json

# 若源代码路径已变更，或用新版实现做回归对比，可显式指定 --source
vitro replay --json --source examples/ledger.vt target/traces/<trace_file>.json
```

`vitro replay --json` 输出关键字段（见 `crates/vitro-vm/src/report.rs`）：
- `matched`（`bool`）：重放结果与录制轨迹是否完全一致。
- `target_kind` / `target_name`：目标测试或函数名。
- `recorded_passed` / `replayed_passed`、`recorded_outcome` / `replayed_outcome`：录制与重放的通过状态与返回值对比。
- `events_replayed`：重放的能力调用事件计数。
- `mismatch_reason`：当 `matched: false` 时解释具体偏差原因（否则为 `null`）。

---

## 7. 内置纯 `std` LSP 服务：`vitro lsp --stdio`

`vitro` 内置零外部依赖的 JSON-RPC 2.0 语言服务器（采用标准 `Content-Length` 帧协议，源码见 `crates/vitro-cli/src/lsp.rs`），无需单独安装语言服务器二进制：

```bash
vitro lsp --stdio
```

### 已实现的 LSP 协议能力

- **增量/全量文档同步与实时诊断**：`textDocument/didOpen`、`didChange`、`didSave`、`didClose` 触发 `publishDiagnostics`。位置列按 UTF-16 代码单元计算。同一批次的增量编辑依次生效。若文件属于 `vitro.toml` 工程，会自动加载整个多文件工程上下文并仅回传当前文件的精确诊断。
- **悬停提示（`textDocument/hover`）**：展示模块内符号签名、`effects`、契约数与成员列表，以及内建能力（`json`、`http`、`async_io`、`sqlite`、`pg`、`dyn`）文档说明。
- **跨模块定义跳转（`textDocument/definition`）**：支持当前文件及同一 `vitro.toml` 工程跨模块跳转到函数、结构体、枚举、Trait、能力与类型别名定义处。
- **文档符号大纲（`textDocument/documentSymbol`）**。
- **智能补全（`textDocument/completion`）**：支持 `.` 与 `:` 触发字符，输入 `json.`、`http.`、`async_io.`、`sqlite.`、`pg.`、`task.`、`fs.`、`io.` 时自动提示所有可用方法与精确签名，同时补全当前模块符号与关键字。
- **文档格式化（`textDocument/formatting`）**：直接调用保留注释的幂等格式化器 `format_source`。
- **一键快速修复（`textDocument/codeAction`）**：针对诊断中的 `E2001` 自动生成 `"Add effect ..."` QuickFix 代码编辑补丁。

---

## 8. 内置纯 `std` DAP 调试服务：`vitro debug --dap`

`vitro` 内置零外部依赖的 Debug Adapter Protocol（DAP）调试器服务端（采用标准 `Content-Length` 帧协议，源码见 `crates/vitro-cli/src/dap.rs`，底层对接 `crates/vitro-vm/src/debug.rs` 的 `DebugSession`）：

```bash
vitro debug --dap [path]
```

- **默认程序回退**：传入可选 `[path]` 后，若客户端 `launch` 请求未指定 `arguments.program`，则自动加载该工程或 `.vt` 文件并传入 `arguments.args` 与 `arguments.stopOnEntry`。
- **`initialize` 返回能力**：`supportsConfigurationDoneRequest: true`、`supportsEvaluateForHovers: true`、`supportsTerminateRequest: true`（其余条件断点/逆向步进等可选能力声明为 `false`）。
- **支持的 DAP 请求**：`initialize`、`launch`、`setBreakpoints`（按 `source.path` 与 `breakpoints`/`lines` 行号）、`configurationDone`、`threads`、`stackTrace`（支持 `startFrame` / `levels`）、`scopes`、`variables`、`evaluate`、`continue`、`next`（单步越过）、`terminate` 与 `disconnect`。
- **主动推送事件**：`initialized`、`stopped`（`reason` 支持 `entry`、`breakpoint`、`step`、`pause`、`exception`）、`output`（`stdout`/`stderr`）、`exited` 与 `terminated`。
