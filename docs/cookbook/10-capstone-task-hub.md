# 第 10 章：综合实战——`examples/task_hub` 多文件服务剖析

在前 9 章中，我们分别掌握了 Vitro `0.0.1` 的语法、代数类型、泛型、闭包、副作用、契约、沙箱回放、多文件模块与 Bundle/原生构建。本章将以仓库中的旗舰多文件工程 **[examples/task_hub](../../examples/task_hub/vitro.toml)** 为蓝本，逐文件拆解一个真实后端服务在 Vitro 中的分层设计、测试策略与运行方式。

---

## 10.1 工程结构与模块依赖图

`examples/task_hub` 是一个带精化校验、泛型分页、JSON 解析、SHA-256 摘要计算、优先级过滤、审计能力边界与多模块单元测试的任务中心后端工程：

```text
examples/task_hub/
├── vitro.toml        # 包清单：name = "task_hub", version = "0.0.1", entry = "src/main.vt"
└── src/
    ├── models.vt     # 领域模型层：精化类型、枚举、结构体与泛型分页容器 Page<T>
    ├── store.vt      # 存储与解析层：JSON 解析、SHA-256 摘要与 audit_sink 能力边界
    ├── service.vt    # 业务服务层：requires/ensures 契约、filter/map 闭包管道与审计编排
    └── main.vt       # 入口层：组装任务流水线、记录结构化日志并输出 JSON
```

模块依赖关系呈清晰的有向无环图（DAG），绝对不会触发循环导入 `E1003`：

```mermaid
flowchart TD
  Main["main.vt (module main)"] --> Models["models.vt (module models)"]
  Main --> Service["service.vt (module service)"]
  Main --> Store["store.vt (module store)"]
  Service --> Models
  Service --> Store
  Store --> Models
```

---

## 10.2 清单与领域模型层（`vitro.toml` + `src/models.vt`）

首先查看工程清单 [examples/task_hub/vitro.toml](../../examples/task_hub/vitro.toml)：

```toml
[package]
name = "task_hub"
version = "0.0.1"
entry = "src/main.vt"
```

在 [examples/task_hub/src/models.vt](../../examples/task_hub/src/models.vt) 中，所有对外暴露的领域类型和纯辅助函数均显式标记了 `pub`：

```text
module models

// Domain models, refinement types, and generic pagination container for task_hub.
pub type Title = String(len >= 1)

pub type Priority = Int(1..=5)

pub enum TaskStatus {
  Open,
  InProgress,
  Done,
}

pub struct Task {
  id: Int,
  title: Title,
  priority: Priority,
  status: TaskStatus,
  digest: String,
}

pub struct Page<T> {
  items: List<T>,
  total: Int,
  page: Int,
}

pub fn status_label(status: TaskStatus) -> String {
  match status {
    TaskStatus::Open => "open",
    TaskStatus::InProgress => "in_progress",
    TaskStatus::Done => "done",
  }
}

pub fn make_page<T>(items: List<T>, total: Int, page: Int) -> Page<T> {
  Page { items: items, total: total, page: page }
}
```

设计要点：
- **精化类型防线**：`Title` 要求非空字符串，`Priority` 限定 `1..=5`，嵌在 `Task` 字段中并在跨模块边界自动生效；
- **泛型分页容器**：`pub struct Page<T>` 与泛型工厂 `pub fn make_page<T>(...)` 将分页元数据与具体业务条目解耦；
- **穷尽标签转换**：`status_label` 通过穷尽 `match` 保证未来若给 `TaskStatus` 增加新状态（如 `Archived`），编译器会通过 `E2002` 立即提醒更新。

---

## 10.3 解析、哈希与能力边界层（`src/store.vt`）

[examples/task_hub/src/store.vt](../../examples/task_hub/src/store.vt) 通过具名导入从 `models` 引入所需类型，并把外部审计写成显式 `pub capability audit_sink`：

```text
module store

import models::{Priority, Task, TaskStatus, Title}

// External audit sink capability, mocked during offline unit tests.
pub capability audit_sink {
  fn record(event: String, digest: String) -> Unit effects [audit.write]
}

pub fn compute_digest(title: Title, priority: Priority) -> String {
  hash.sha256(title + ":" + to_string(priority))
}

fn parse_status(raw_status: Option<String>) -> TaskStatus {
  ...
}

pub fn parse_task(id: Int, raw: String) -> Result<Task, String> {
  let _obj = json.parse_object(raw)?
  ...
  let digest = compute_digest(raw_title, priority)
  Ok(Task {
    id: id,
    title: raw_title,
    priority: priority,
    status: status,
    digest: digest,
  })
}

pub fn record_audit(task: Task, action: String) -> Unit effects [audit.write] {
  audit_sink.record(action, task.digest)
}
```

注意这里的权限与可见性隔离：
- `parse_status` 没有加 `pub`，属于 `store` 模块私有辅助函数，外部模块无法越权调用（若强行导入会报 `E1004`）；
- `parse_task` 仅使用纯能力 `json.parse_object`、`json.get_str`、`json.get_int` 与 `hash.sha256`，因此无需 `effects` 声明，并且通过 `?` 在 JSON 非法时提前返回 `Err`；
- `record_audit` 显式声明 `effects [audit.write]`，在模块内的 `test "parse_task computes sha256 digest and records audit"` 中，通过内联 `mock audit_sink` 完成零副作用离线验证。

---

## 10.4 业务编排与契约层（`src/service.vt`）

[examples/task_hub/src/service.vt](../../examples/task_hub/src/service.vt) 聚焦纯粹的业务过滤、格式化、分页与审计触发：

- `filter_priority(tasks: List<Task>, min_priority: Int) -> List<Task>`：使用 `requires min_priority >= 1 && min_priority <= 5` 保护阈值范围，函数体内用 `tasks.filter(|t| t.priority >= min_priority)` 结合闭包完成筛选；
- `format_summaries(tasks: List<Task>) -> List<String>`：使用 `tasks.map(|t| ...)` 与 `models::status_label` 生成人类可读摘要；
- `paginate_priority(tasks, min_priority, page_num) -> Page<Task>`：同时声明 `requires` 与 `ensures |p| p.page == page_num && p.total >= 0`；
- `publish_priority_audit(tasks, min_priority) -> Int`：唯一带有 `effects [audit.write]` 的服务函数，遍历筛选结果并调用 `record_audit`。

模块底部的 `test "service filters, maps, paginates, and audits with mock"` 联合校验了过滤、映射、分页与内联 `mock audit_sink` 审计流程。

---

## 10.5 入口装配与运行（`src/main.vt`）

[examples/task_hub/src/main.vt](../../examples/task_hub/src/main.vt) 串联了整个业务主干：

```text
module main

import models::{Page, Task}
import service::{format_summaries, paginate_priority, publish_priority_audit}
import store::{audit_sink, parse_task}

fn main() -> Result<Unit, String> effects [io.write, log.write] {
  let t1 = parse_task(1, "{\"title\":\"Design multi-file modules\",\"priority\":5,\"status\":\"done\"}")?
  let t2 = parse_task(2, "{\"title\":\"Polish docs\",\"priority\":2,\"status\":\"open\"}")?
  let t3 = parse_task(3, "{\"title\":\"Ship native CLI\",\"priority\":4,\"status\":\"in_progress\"}")?
  let tasks = [t1, t2, t3]
  let page: Page<Task> = paginate_priority(tasks, 4, 1)
  let summaries = format_summaries(page.items)
  let summary_line = summaries.join(" | ")
  let payload = json.object([
    json.pair("project", json.stringify_str("task_hub")),
    json.pair("total", json.stringify_int(page.total)),
    json.pair("page", json.stringify_int(page.page)),
    json.pair("items", json.stringify_str(summary_line)),
  ])
  log.info("task_hub.summary", payload)
  io.println(payload)
  Ok(())
}
```

请注意 `main` 的副作用签名只有 `[io.write, log.write]`：它解析 JSON、校验字段、计算 SHA-256、筛选分页并输出 JSON 汇总，全链路都没有混入不可控的随机或隐式全局状态。

---

## 10.6 全流程命令行演练

确保已按第 1 章安装 `vitro` 并加入 `PATH` 后，在仓库根目录执行以下 Cargo 对齐命令，亲手验证 `examples/task_hub` 的静检、依赖树、文档生成、测试、VM 运行、轨迹回放、默认 Bundle 构建与可选原生二进制编译：

```bash
export PATH="$HOME/.vitro/bin:$PATH"

# 1. 多文件静态检查与依赖/元数据查看（加载全部 4 个模块）
vitro check examples/task_hub
vitro tree examples/task_hub
vitro metadata --json examples/task_hub

# 2. 检查规范格式化（包括保留注释）并生成 Markdown API 文档（target/doc/）
vitro fmt --check examples/task_hub
vitro doc examples/task_hub

# 3. 查询服务层符号与影响面
vitro query examples/task_hub/src/service.vt
vitro query --impact examples/task_hub/src/models.vt Task

# 4. 运行跨模块单元测试 + 契约属性模糊测试，并录制轨迹
vitro test --trace-dir target/task_hub_traces examples/task_hub

# 5. 离线回放生成的测试轨迹 JSON
vitro replay --source examples/task_hub target/task_hub_traces/trace_task_hub_main_and_mocked_priority_audit_succeed.json

# 6. 在确定性 VM 中运行服务入口
vitro run examples/task_hub

# 7. 默认 Bundle 构建（--backend bundle，零 rustc）-> examples/task_hub/target/debug/task_hub
vitro build examples/task_hub
./examples/task_hub/target/debug/task_hub

# 8. 可选：--release + --backend native 生成原生 AOT 二进制并运行
export PATH="$HOME/.cargo/bin:$PATH"
vitro build --release --backend native examples/task_hub
./examples/task_hub/target/release/task_hub
```

> 延伸探索：你也可以将本章学到的多文件架构与第 8 章的 `http.serve(port, max_requests, handler)` 结合起来，把 `parse_task` 与 `paginate_priority` 接入本地 HTTP 服务端点，在原生二进制中提供实时响应！

---

## 全书总结

恭喜你读完《Vitro 实战指南》核心实战章节！至此，你已经系统掌握了 **Vitro 0.0.1** 的全部语言特性与工程工作流：

- **值语义与穷尽代数类型**：告别 `null`、隐式转换与分支遗漏；
- **泛型与一等闭包管道**：以零生命周期负担编写简洁且可组合的纯业务转换；
- **显式副作用与契约测试**：把权限边界和业务不变量直接刻在函数签名上，由工具链自动模糊验证；
- ***In Vitro* 沙箱、轨迹回放与双后端构建**：开发期享受毫秒级确定性沙箱与离线回放，默认用零 `rustc` 的 `--backend bundle` 快速交付，需要极致性能时一键 `--backend native` 编译出零依赖原生机器码。

返回 [书目总览](./README.md) 或深入阅读 [Vitro 0.0.1 语言规范](../architecture/spec-v2.md)。
