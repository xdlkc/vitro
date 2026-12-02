# 第 13 章：Trait 接口、约束泛型与 `async`/`await` 异步 I/O

上一章解决了如何利用 `Task<T>` 与 `Channel<T>` 榨干多核 CPU 并行度；但在真实后端系统里，我们还会同时遇到两类高频诉求：

1. **统一抽象行为与静态多态**：不同领域实体（`Order`、`Invoice`、甚至内置 `Int`/`String`）都需要“可摘要（`Summarizable`）”或“可校验（`Validatable`）”，并用 `<T: Summarizable + Validatable>` 在编译期约束泛型函数。
2. **非阻塞异步 I/O 编排**：定时等待、文件异步读写、并行 `async_io.join_all` / `async_io.race` 以及异步 HTTP 客户端/服务端协同工作，同时**绝不能破坏 Vitro 显式 `effects [async.io]` 权限边界与可离线 Mock 测试**。

Vitro `0.0.1` 将这两块能力按“零生命周期、零隐式魔法”的原则补齐：**Trait 采用值语义 `self` 与显式约束检查；异步 I/O 建立在纯 `std` 事件/定时器反应堆之上，且所有外部交互均收口于内置 `async_io` 能力。**

> 完整综合示例见 [examples/traits_and_async.vt](../../examples/traits_and_async.vt)，可直接运行 `vitro check`、`vitro test`、`vitro run` 与 `vitro build --backend native`。

---

## 13.1 Trait 接口、`impl` 与 `Self`

### 1. 基本语法：定义 `trait` 与 `impl Trait for Type`

- 使用 `trait Name { ... }`（导出给其他模块时加 `pub trait`）声明接口签名；方法只写签名加 `;` 结束，支持 `self`（不可变值接收者）、返回 `Self`、`effects [...]` 与 `requires`/`ensures` 契约。
- 使用 `impl TraitName for TargetType { ... }` 实现接口，或使用固有 `impl TargetType { ... }` 为类型挂载专属方法。
- **不仅支持 `struct` 和 `enum`，还支持直接为 `Int`、`Float`、`Bool`、`String` 等原生类型实现 `trait` 或固有方法。**

```vitro
module traits_basics

pub trait Describable {
  fn describe(self) -> String;
}

pub trait Bumpable {
  fn bump(self, delta: Int) -> Self;
}

pub struct Job {
  id: Int,
  name: String,
}

impl Describable for Job {
  fn describe(self) -> String {
    "Job#" + to_string(self.id) + ":" + self.name
  }
}

impl Bumpable for Int {
  fn bump(self, delta: Int) -> Self {
    self + delta
  }
}

impl Job {
  pub fn renamed(self, next: String) -> Job {
    Job { id: self.id, name: next }
  }
}

test "trait and primitive impl dispatch" {
  let j = Job { id: 7, name: "sync" }
  let j2 = j.renamed("archive")
  assert(j2.describe() == "Job#7:archive", "struct trait dispatch")
  assert(10.bump(5) == 15, "primitive Int trait dispatch")
}
```

### 2. 约束泛型：`<T: TraitA + TraitB>`

泛型参数可以用 `+` 组合多个 Trait 边界。调用方传入未实现对应 Trait 的类型时，类型检查器会在调用点直接报告 `E2003`，无需等到后续生成阶段才失败：

```vitro
module bounded_generics

trait Auditable {
  fn audit_tag(self) -> String;
}

trait Weighted {
  fn weight(self) -> Int;
}

struct TaskItem {
  code: String,
  points: Int,
}

impl Auditable for TaskItem {
  fn audit_tag(self) -> String {
    "audit:" + self.code
  }
}

impl Weighted for TaskItem {
  fn weight(self) -> Int {
    self.points
  }
}

fn format_checked<T: Auditable + Weighted>(item: T) -> String {
  item.audit_tag() + "(" + to_string(item.weight()) + ")"
}

test "multiple trait bounds verified at call site" {
  let item = TaskItem { code: "ORD-1", points: 3 }
  assert(format_checked(item) == "audit:ORD-1(3)", "multi-bound ok")
}
```

> **常见静态约束**：
> - 未实现 Trait 中的某个必需方法、或方法参数/返回类型/副作用不匹配时，`vitro check` 直接报 `E2003`；
> - `Self` 只在 `trait` 与 `impl` 签名及返回值中有效，表示当前实现类型。

---

## 13.2 `async fn`、`.await` 与 `Future<T>`

### 1. 异步函数签名与返回规则

- 声明 `async fn name(...) -> T` 时，**函数体与 `?` 错误传播按 `T` 检查**，而**调用方拿到的类型自动包装为 `Future<T>`**。
- 在 `async fn` 或 `test` 块内使用 `fut.await`（`vitro fmt` 规范写法，亦兼容前缀 `await fut`）挂起等待并解包出 `T`；使用 `fut.is_ready() -> Bool` 可无阻塞探测就绪状态。
- 在同步普通函数 `fn` 中直接使用 `.await` 会触发 `E2003`；同步代码如需桥接等待 `Future<T>`，须声明 `effects [async.io]` 并调用 `async_io.block_on(fut)`。
- 入口 `async fn main()` 在 VM、`--backend bundle` 与 `--backend native` 下都会由运行时自动驱动等待至完成。

### 2. Built-in `async_io` 能力一览（`effects [async.io]`）

| 能力调用 | 签名 | 行为与实现说明 |
| --- | --- | --- |
| `async_io.sleep_ms(ms)` | `Int -> Future<Unit>` | 单后台 `TimerReactor` 统一计时调度，避免为每次休眠新建线程 |
| `async_io.yield_now()` | `() -> Future<Unit>` | 立即向事件调度让出当前一次轮转并就绪 |
| `async_io.read_text(path)` | `String -> Future<Result<String, String>>` | 异步读取文件内容 |
| `async_io.write_text(path, content)` | `(String, String) -> Future<Result<Unit, String>>` | 异步写入文本文件 |
| `async_io.http_get(url)` | `String -> Future<Result<String, String>>` | 非阻塞 `TcpStream` 状态机发起 HTTP GET 请求 |
| `async_io.http_serve(port, max, handler)` | `(Int, Int, Fn(String, String) -> String) -> Future<Result<Int, String>>` | **先同步 `TcpListener::bind`** 再异步事件循环处理至多 `max` 个请求，杜绝启动竞态 |
| `async_io.join_all(futs)` | `List<Future<T>> -> Future<List<T>>` | 基于回调通知事件驱动等待全部 `Future` 完成并按原序汇总 |
| `async_io.race(futs)` | `List<Future<T>> -> Future<Result<T, String>>` | 事件驱动返回首个完成的 `Future`；空列表时返回 `Err` |
| `async_io.block_on(fut)` | `Future<T> -> T` | 在同步函数中阻塞驱动单个 `Future<T>` 到完成 |

---

## 13.3 `async_io.join_all` / `race` 与 `mock async_io` 确定性测试

下面演示异步函数、`join_all` 并发聚合以及在 `test` 块中使用 `mock async_io` 进行**零真实文件/网络 I/O 的离线确定性测试**。

> **重要语法提示（避坑指南）**：在 `mock async_io { ... }` 中编写函数覆写时，如果写成 `async fn`，它**已经会自动把返回值包装成 `Future<...>`**——因此不要在 `async fn` 返回类型里再多套一层 `Future<...>`（否则就会变成 `Future<Future<...>>`）；只有写同步 `fn` 时才显式返回 `Future<...>`。

```vitro
module async_pipeline

trait RenderLine {
  fn render(self) -> String;
}

struct Metric {
  name: String,
  value: Int,
}

impl RenderLine for Metric {
  fn render(self) -> String {
    self.name + "=" + to_string(self.value)
  }
}

fn summarize<T: RenderLine>(item: T) -> String {
  "[metric] " + item.render()
}

async fn load_and_format(path: String, label: String, val: Int) -> Result<String, String>
  effects [async.io]
{
  let content = async_io.read_text(path).await?
  let line = summarize(Metric { name: label, value: val })
  Ok(line + " | " + content)
}

test "async join_all with deterministic mock async_io" {
  mock async_io {
    async fn read_text(path: String) -> Result<String, String> {
      Ok("payload(" + path + ")")
    }
    async fn sleep_ms(ms: Int) -> Unit {
      ()
    }
  }

  async_io.sleep_ms(10).await
  let futs = [load_and_format("a.txt", "cpu", 42), load_and_format("b.txt", "mem", 64)]
  let results = async_io.join_all(futs).await
  assert(results.len() == 2, "two async results")
  match results[0] {
    Ok(text) => assert(text == "[metric] cpu=42 | payload(a.txt)", "first formatted"),
    Err(e) => assert(false, "unexpected error: " + e),
  }
}
```

### 同步函数桥接调用 `block_on` 示例

如果既有同步函数签名不方便改为 `async fn`，可通过 `async_io.block_on(...)`（同样要求在签名中声明 `effects [async.io]`）在边界处完成等待：

```vitro
module sync_bridge

async fn fetch_twice(n: Int) -> Int
  effects [async.io]
{
  async_io.yield_now().await
  n * 2
}

fn run_sync(n: Int) -> Int
  effects [async.io]
{
  async_io.block_on(fetch_twice(n))
}

test "block_on drives async fn from sync fn" {
  assert(run_sync(21) == 42, "block_on returns unwrapped Int")
}
```

---

## 13.4 运行模型对比与工程边界

| 特性 / 场景 | VM / `--backend bundle` | `--backend native`（`rustc`） |
| --- | --- | --- |
| **Trait 与 `<T: A + B>`** | `Program.impl_methods` 查找表静态校验 + 运行期派发 | 编译为标准 Rust `pub trait`、`impl Trait for Type` 与带 trait bound 的泛型 |
| **`async fn` / `Future<T>`** | 独立工作线程执行子 VM + `FutureHandle`（带 `on_ready` 回调链） | 编译为基于纯 `std` 的 `VitroFuture<T>` |
| **`async_io.sleep_ms`** | 单后台 `TimerReactor`（`BinaryHeap` + `Condvar::wait_timeout`） | 编译期嵌入同款纯 `std` `__VitroTimerReactor` |
| **`async_io.http_serve`** | 同步 `bind` 后在非阻塞反应器状态机中处理多连接 | 同构非阻塞反应器状态机，消除端口竞争延迟 |
| **适用建议** | 适合日常 Agent 秒级验证与 `mock async_io` 沙箱测试 | 需要机器码执行速度与独立二进制部署时使用 `--backend native` |

至此，你已经掌握了 Vitro `0.0.1` 的核心语言能力：从零魔法副作用、契约与沙箱回放，到多核并行与 Trait + 异步 I/O 工程抽象。下一步可结合第 11 章的选型矩阵与 [examples/traits_and_async.vt](../../examples/traits_and_async.vt) 构建完整的后端服务。
