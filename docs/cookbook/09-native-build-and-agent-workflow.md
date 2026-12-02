# 第 9 章：原生 AOT 编译、格式化与 Agent 语义编辑

在体外沙箱（VM）完成所有单元测试、属性模糊测试和轨迹回放之后，Vitro 提供了一条无缝衔接**生产级原生可执行文件构建**与 **AI Coding Agent 自动化重构闭环**的工具链。本章讲解 `vitro build` 原生编译原理、保留注释的规范格式化 `vitro fmt`，以及 `vitro query` + `vitro edit` 语义编辑流水线。

---

## 9.1 原生 AOT 编译：`vitro build`

`vitro build [--emit-rust] [-o <output>] <path>` 将通过静态检查的单文件模块或 `vitro.toml` 多文件工程转译为自包含的 **Rust（Edition 2024，零外部 crate 依赖）** 源码，并自动调用本地 `rustc --edition 2024 -O` 生成独立原生机器码二进制文件：

```bash
# 仅预览转译后的 Rust 源码
vitro build --emit-rust examples/hello_service.vt

# 编译单文件或整个 vitro.toml 工程为原生可执行文件
vitro build examples/hello_service.vt -o target/hello_service
./target/hello_service
```

### 原生编译的关键行为

1. **多文件命名空间隔离**：多文件工程中的每个 `.vt` 模块会被转译为独立的 Rust 模块 `pub mod __vt_mod_<idx>_<slug>`，自动连接跨模块类型、函数、能力与精化校验函数。
2. **契约与精化零妥协**：`requires`、`ensures` 以及精化类型校验全部编译为原生运行时断言；当 `fn main() -> Result<Unit, String>` 返回 `Err(...)` 或契约检查失败时，二进制会打印错误并以非零状态码退出。
3. **测试桩自动剥离**：所有 `test` 与 `mock` 声明在生成生产 Rust 代码时自动忽略。
4. **泛型与闭包降级**：自定义泛型根据方法体需求自动生成对应 Rust trait 约束（`Clone` / `PartialEq` / `PartialOrd` / `Ord`）；一等公民 `Fn(...) -> ...` 与闭包降级为 `std::rc::Rc<dyn Fn(...) -> ...>`，按值语义安全捕获自由变量。

---

## 9.2 保留注释的规范格式化：`vitro fmt`

Vitro 坚持“每种语法结构只有唯一规范形式”，消除无意义的代码风格 diff。在 Vitro v2 中，`vitro fmt` 进一步升级为**保留 `//` 注释的幂等格式化器**：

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

- **核心要点**：`vitro build` 生成 Edition 2024 纯 `std` 原生二进制且不丢失契约检验；`vitro fmt` 保证幂等规范输出且完整保留注释；`vitro query --impact` 与 `vitro edit` 构成安全可控的 Agent 重构闭环。
- **动手练习**：将上面的示例保存为 `ch09_demo.vt`，依次执行：
  1. `vitro query --impact ch09_demo.vt JobStatus`
  2. `vitro edit --json add-variant --dry-run ch09_demo.vt JobStatus "Cancelled(String)"`（观察返回的 `E2002` 诊断）
  3. `vitro build ch09_demo.vt -o /tmp/ch09_demo && /tmp/ch09_demo`
