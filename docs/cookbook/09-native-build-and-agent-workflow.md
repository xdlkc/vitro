# 第 9 章：Bundle 与原生构建、文档生成与 Agent 语义编辑

在体外沙箱（VM）完成所有单元测试、属性模糊测试和轨迹回放之后，Vitro 提供了一条无缝衔接**零 `rustc` 独立打包构建 / 可选原生 AOT 编译**与 **AI Coding Agent 自动化重构闭环**的工具链。本章讲解 `vitro build`（`--backend bundle` 与 `--backend native`）、`vitro install`/`clean`、`vitro doc`、保留注释的规范格式化 `vitro fmt`，以及 `vitro query` + `vitro edit` 语义编辑流水线。

---

## 9.1 构建后端与产物目录：`vitro build`

`vitro build [--release] [--backend bundle|native] [--emit-rust] [-o <output>] [path]` 支持两种构建后端，并且针对 `vitro.toml` 工程默认遵循 Cargo 目录布局输出到 `target/debug/<pkg>`（或 `--release` 下的 `target/release/<pkg>`）：

1. **默认后端 `--backend bundle`（零 `rustc` 依赖）**：
   - 静态检查后将解析好的全部模块序列化为确定性 Bundle 可执行文件（`#!/bin/sh` 启动头调用 `vitro __exec` + `###VITRO_BUNDLE_V1###` + JSON 负载，自动赋予 `0o755` 权限）；
   - 构建与运行阶段完全**不需要 `rustc` 或 C 编译器**，毫秒级产出即可直接运行（`--release` 生成紧凑负载，非 release 生成格式化负载）。
2. **原生后端 `--backend native`（可选 AOT 编译）**：
   - 将通过静态检查的单文件模块或 `vitro.toml` 多文件工程（含 `[dependencies]`）转译为自包含的 **Rust（Edition 2024，零外部 crate 依赖）** 源码，并调用本地 `rustc --edition 2024 -O` 生成独立原生机器码二进制文件。

```bash
# 1. 默认 bundle 构建（零 rustc 依赖）-> target/debug/hello_service
vitro build examples/hello_service.vt -o target/debug/hello_service
./target/debug/hello_service

# 2. release 原生 AOT 构建（--backend native）-> target/release/task_hub
vitro build --release --backend native examples/task_hub
./examples/task_hub/target/release/task_hub

# 3. 仅预览原生转译生成的 Rust 源码，或安装/清理产物
vitro build --emit-rust examples/hello_service.vt
vitro install examples/task_hub
vitro clean examples/task_hub
```

### 构建与安装的关键行为

1. **多文件与跨依赖隔离**：多文件工程与 `[dependencies]` 中的每个 `.vt` 模块在原生模式下会编译为独立的 Rust 模块 `pub mod __vt_mod_<idx>_<slug>`，自动连接跨模块类型、函数、能力与精化校验函数；在 Bundle 模式下也会完整携带依赖图与入口模块信息。
2. **契约与精化零妥协**：`requires`、`ensures` 以及精化类型校验在 Bundle 与原生后端均会严格执行；当 `fn main() -> Result<Unit, String>` 返回 `Err(...)` 或契约检查失败时，程序会打印错误并以非零状态码退出。
3. **测试桩自动剥离**：在生成原生二进制时自动忽略所有 `test` 与 `mock` 声明，避免测试桩混入生产可执行文件。
4. **泛型与闭包降级**：原生后端中自定义泛型根据方法体需求自动生成对应 Rust trait 约束（`Clone` / `PartialEq` / `PartialOrd` / `Ord`）；一等公民 `Fn(...) -> ...` 与闭包降级为 `std::rc::Rc<dyn Fn(...) -> ...>`，按值语义安全捕获自由变量。
5. **一键生成文档与用户态安装**：`vitro doc [-o <dir>] [path]` 从 `pub` 项、前置注释、签名、`effects` 与契约生成 Markdown API 参考到 `target/doc/`；`vitro install [--backend bundle|native] [--root <dir>] [path]` 与 `vitro uninstall` 将可执行文件安装/移除到 `<root>/bin/<name>`（默认 `$HOME/.vitro`）。

---

## 9.2 保留注释的规范格式化：`vitro fmt`

Vitro 坚持“每种语法结构只有唯一规范形式”，消除无意义的代码风格 diff。在 Vitro `0.0.1` 中，`vitro fmt` 提供**保留 `//` 注释的幂等格式化器**：

- 统一使用 2 空格缩进；
- 根据运算符优先级自动保留或补充必要括号，确保重新解析后的 AST 完全一致；
- 顶层 `import` 块紧密排列，其余顶层声明之间保留 1 个空行，文件末尾保留换行符；
- 独立行注释和行尾 `//` 注释均会锚定在对应的声明、结构体字段、枚举变体、契约或语句周围，并且严格满足幂等性：`format(format(x)) == format(x)`。

在 CI 中可以运行：

```bash
vitro fmt --check src/
```

如有未规范化的文件，命令会列出路径并以非零退出码返回。

---

## 9.3 AI Agent 语义编辑闭环：`query` + `edit` + `check`

传统 AI Coding Agent 修改代码往往依赖“行号切片 + 文本替换”，极易破坏括号匹配、丢失副作用签名或遗漏枚举分支。Vitro 原生提供了**结构化查询与 AST 级语义编辑协议**：

```mermaid
flowchart LR
  Q["vitro query --json / --impact"] --> E["vitro edit --dry-run"]
  E --> C["自动 fmt + vitro check"]
  C -->|"E2001 / E2002 / W3002"| Q
```

### 第一步：摸清符号与影响面（`vitro query`）

- `vitro query --json <file.vt> [symbol]`：输出模块内符号种类、精确签名、`effects` 列表、`contracts` 数量、成员（结构体字段/枚举变体/能力方法）以及所在行号。
- `vitro query --impact <file.vt> <symbol>`：在修改函数签名、结构体、枚举或某个副作用（如 `db.write`）之前，一键列出全部引用或调用它的顶层条目（包括函数、结构体、枚举、能力、`mock` 与 `test`）。

### 第二步：执行 AST 级语义编辑（`vitro edit`）

`vitro edit` 内置三种原子语义操作，所有操作都会先在 AST 层校验语法边界、保留原有 `//` 注释、调用 `format_module` 规范排版，并立即重跑 `vitro-check` 返回完整诊断（支持 `--dry-run` 预览而不落盘，支持 `--json` 机器读取）：

1. **`add-effect <file.vt> <fn_name> <effect>`**
   向目标函数的 `effects [...]` 幂等追加副作用（例如配合 `E2001` 诊断里的 `fix.effect` 自动修复）。
2. **`replace-fn <file.vt> <fn_name> <new_body>`**
   用新函数体安全替换目标函数体——会单独解析验证 `{ ... }` 块边界，防止文本拼接意外注入新的顶层函数或污染兄弟函数的注释。
3. **`add-variant <file.vt> <enum_name> <variant_decl>`**
   向枚举追加新的单元、元组或结构体变体（保留枚举内部与变体尾部的注释），并立即重检全模块——如果因此导致已有 `match` 不再穷尽，返回值 `ok` 会立即变为 `false` 并附带精确的 `E2002` 诊断列表，引导 Agent 逐一补全分支！

```bash
# 预览给函数追加 io.write 副作用
vitro edit --json add-effect --dry-run examples/hello_service.vt evaluate_request io.write

# 给枚举追加新变体并立即探测未穷尽的 match（dry-run）
vitro edit --json add-variant --dry-run examples/ledger.vt TransferErr "RateLimited(Int)"
```

---

## 9.4 完整可运行示例：适合原生编译与语义演进的服务片段

下面这个自包含模块同时兼容 `vitro check`、`vitro test` 与 `vitro build`（含 `fn main() -> Result<Unit, String>` 与注释保留）：

```vitro
module cookbook::ch09_native_agent

// 状态枚举：新增变体时可利用 `vitro edit add-variant` + `E2002` 定位全部受影响分支
enum JobStatus {
  Queued,
  Running { worker_id: Int },
  Completed(Int),
}

struct JobRecord {
  id: Int,
  status: JobStatus,
}

// 纯函数：计算任务展示摘要
fn render_status(job: JobRecord) -> String {
  match job.status {
    JobStatus::Queued => "#" + to_string(job.id) + ":queued",
    JobStatus::Running { worker_id } => "#" + to_string(job.id) + ":worker-" + to_string(worker_id),
    JobStatus::Completed(ms) => "#" + to_string(job.id) + ":done(" + to_string(ms) + "ms)",
  }
}

fn main() -> Result<Unit, String> effects [io.write] {
  let jobs = [
    JobRecord { id: 101, status: JobStatus::Queued },
    JobRecord { id: 102, status: JobStatus::Running { worker_id: 3 } },
    JobRecord { id: 103, status: JobStatus::Completed(42) },
  ]
  let lines = jobs.map(render_status)
  io.println(lines.join(" | "))
  Ok(())
}

test "ch09 job status rendering" {
  let s = render_status(JobRecord { id: 7, status: JobStatus::Completed(15) })
  assert(s == "#7:done(15ms)", "renders completed job")
}
```

---

## 小结与练习

- **核心要点**：`vitro build` 默认走零 `rustc` 的 `--backend bundle`（输出到 `target/debug/` 与 `target/release/`），需要原生机器码时可切换 `--backend native`；`vitro fmt` 保证幂等规范输出且完整保留注释；`vitro doc` 生成 Markdown 文档；`vitro query --impact` 与 `vitro edit` 构成安全可控的 Agent 重构闭环。
- **动手练习**：将上面的示例保存为 `ch09_demo.vt`，依次执行：
  1. `vitro query --impact ch09_demo.vt JobStatus`
  2. `vitro edit --json add-variant --dry-run ch09_demo.vt JobStatus "Cancelled(String)"`（观察返回的 `E2002` 诊断）
  3. `vitro build ch09_demo.vt -o /tmp/ch09_demo && /tmp/ch09_demo`
  4. `vitro build --release --backend native ch09_demo.vt -o /tmp/ch09_demo_native && /tmp/ch09_demo_native`
