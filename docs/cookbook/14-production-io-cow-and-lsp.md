# 第 14 章：生产级 I/O（JSON/HTTPS/SQLite/PG）、CoW 虚拟机、`dyn Trait` 与 `vitro lsp`

前几章完成了 Vitro `0.0.1` 的核心语法、泛型与契约体系、并发通道以及静态多态 `trait`/`async` 基础。在真实后端工程与基准横评中，开发者通常最关心四项"最后一公里"能力：

1. **零模板的结构化 JSON 编解码、HTTPS/通用 HTTP 客户端与关系型数据库接入（SQLite / PostgreSQL）**；
2. **值语义集合在循环中的写时复制（CoW）性能与字节码解释器加速**；
3. **更完整的 Trait 抽象：默认方法、关联类型与 `dyn Trait` 动态分发**；
4. **原生 LSP 语言服务器（`vitro lsp`）带来实时编辑器反馈**。

本章逐一拆解这些能力，并保持 Vitro 一贯的工程约束：**100% 纯 Rust `std` 实现、零外部 crate 依赖**。

---

## 14.1 结构化 JSON Codec、HTTPS/HTTP 请求与 SQLite / PostgreSQL

### 1. 结构化 JSON：`json.encode` / `json.encode_pretty` / `json.decode::<T>`

除了早期的 `json.parse_object` / `json.get_str` / `json.get_int` 键值提取工具，Vitro 现已支持直接把任意 `struct` 与 `enum` 序列化为 JSON，或通过方法泛型 Turbofish `::<T>` 反序列化为强类型值：

- `json.encode(val)`：纯函数（0 副作用），生成紧凑 JSON 字符串（兼容嵌套结构体、带载荷枚举变体、`Option<T>`/`Result<T, E>`、`List<T>` 与 `Map<String, V>`）；
- `json.encode_pretty(val)`：纯函数，输出带 2 空格缩进的可读 JSON；
- `json.decode::<T>(raw)`：纯函数，返回 `Result<T, String>`，严格校验字段存在性与类型匹配（`Option<T>` 字段允许缺省为 `None`）；
- **补充便捷提取器**：`json.get_bool(raw, key)`、`json.get_float(raw, key)`、`json.get_path(raw, "a.b[0].c")` 与 `json.parse_list(raw)`。

### 2. HTTPS 与通用 HTTP 客户端

在支持 HTTP 明文之外，`http` 与 `async_io` 均内置基于纯 `std` + 宿主 TLS 工具链的 HTTPS 支持与通用方法：

- 同步：`http.post(url, body)`（`effects [net.connect]`）与 `http.request(method, url, headers, body) -> Result<Map<String, String>, String>`（返回体含 `"status"` 与 `"body"` 键）；
- 异步：`async_io.http_post(url, body)` 与 `async_io.http_request(method, url, headers, body)`（`effects [async.io, net.connect]`）。

### 3. 嵌入式 SQLite 与纯 `std` PostgreSQL v3 驱动

| 能力 | 方法签名 | 必需副作用 | 实现机制 |
| --- | --- | --- | --- |
| `sqlite` | `sqlite.query(db, sql)` / `sqlite.query_params(db, sql, params)` | `effects [db.read]` | 隔离转义与 `-json` 行映射为 `Result<List<Map<String, String>>, String>` |
| `sqlite` | `sqlite.exec(db, sql)` / `sqlite.exec_params(db, sql, params)` | `effects [db.write]` | 执行写操作并返回受影响行数 `Result<Int, String>` |
| `pg` | `pg.query(url, sql)` / `pg.query_params(url, sql, params)` | `effects [db.read]` | 纯 `std` `TcpStream` PostgreSQL Wire Protocol v3.0（支持 cleartext/MD5 认证、Simple Query 与 Parse/Bind/Execute 扩展协议） |
| `pg` | `pg.exec(url, sql)` / `pg.exec_params(url, sql, params)` | `effects [db.write]` | Wire Protocol v3 `CommandComplete` 行数解析 |

下面是一份独立可检的完整示例，展示结构化 JSON 编解码与 SQLite 内存查询（单元测试通过 `mock sqlite` 离线运行）：

```vitro
module cookbook::ch14_io_codec

pub struct AuditEvent {
  id: Int,
  actor: String,
  tags: List<String>,
  note: Option<String>,
}

pub fn roundtrip_event(raw_in: String) -> Result<AuditEvent, String> {
  let ev = json.decode::<AuditEvent>(raw_in)?
  let _compact = json.encode(ev)
  Ok(ev)
}

pub fn query_health() -> Result<Int, String> effects [db.read] {
  let rows = sqlite.query(":memory:", "SELECT 1 AS ok")?
  Ok(rows.len())
}

test "structured json codec and mocked sqlite work offline" {
  let ev = AuditEvent {
    id: 10,
    actor: "ci-bot",
    tags: ["prod", "v1"],
    note: None,
  }
  let encoded = json.encode(ev)
  let decoded = match roundtrip_event(encoded) {
    Ok(v) => v,
    Err(_) => AuditEvent {
      id: 0,
      actor: "",
      tags: [],
      note: None,
    },
  }
  assert(decoded.id == 10 && decoded.actor == "ci-bot", "json struct decode")

  mock sqlite {
    fn query(db: String, sql: String) -> Result<List<Map<String, String>>, String> effects [db.read] {
      let row: Map<String, String> = Map::new().set("ok", "1")
      Ok([row])
    }
  }
  let count = match query_health() {
    Ok(n) => n,
    Err(_) => 0,
  }
  assert(count == 1, "mocked sqlite row count")
}
```

---

## 14.2 写时复制（CoW）集合与栈式字节码 VM

### 1. `Arc::make_mut` 值语义写时复制

Vitro 坚持逻辑上的**不可变值语义**（赋值共享、无别名悬垂指针），但早期每执行一次 `xs = xs.push(v)` 或 `m = m.set(k, v)` 都需要深拷贝整个底层容器。如今：

- **虚拟机（`vitro-vm`）**：`Value::List(Arc<Vec<Value>>)` 与 `Value::Map(Arc<BTreeMap<ValueKey, Value>>)`；当检测到自更新模式 `xs = xs.push(v)` / `m = m.set(k, v)` / `m = m.remove(k)` 时，先求值右值实参，再独占取出槽位并通过 `Arc::make_mut` 原地追加，把 10,000 次追加复杂度从 $O(N^2)$ 降至均摊 $O(N)$，同时严格保证历史快照（如 `let snap = xs; xs = xs.push(99)` 中的 `snap`）毫发无损。
- **原生 AOT 后端（`vitro-codegen`）**：生成代码中的集合统一使用 `VitroList<T>(pub Arc<Vec<T>>)` 与 `VitroMap<K, V>(pub Arc<BTreeMap<K, V>>)`，并结合 `std::mem::take` + `__vt_push_owned` / `__vt_set_owned` / `__vt_remove_owned` 实现同等 CoW 原地更新优化。

### 2. 栈式字节码编译器与 VM

`vitro-vm` 在 `crates/vitro-vm/src/bytecode.rs` 实现了纯 `std` 的扁平栈式字节码编译器与执行器：

- 编译期为函数参数、`self` 与局部 `let` / `for` 变量分配密集整型槽位（`0..num_locals`），消除热循环内字符串哈希/树映射查找；
- 内置短路布尔跳转（`&&` / `||`）、零分配 `for i in a..b` 范围迭代、`?` 早退、`.await` 挂起以及专用 `ListPushLocal` / `MapSetLocal` / `MapRemoveLocal` CoW 指令；
- 保留前后置契约、类型精化、`async fn` 线程派生以及测试 `mock` 覆写的完整语义一致性。

---

## 14.3 Trait 进阶：默认方法、关联类型与 `dyn Trait`

在 P2 中，Vitro 补齐了面向真实系统抽象的三块核心拼图：

1. **Trait 默认方法**：在 `trait Name { fn label(self) -> String { ... } }` 中编写默认实现，通过 `self.other_method()` 调用其它必需方法；实现方既可直接继承默认行为，也可显式重写。
2. **关联类型（Associated Types）**：在 `trait` 中声明 `type Item`，在方法签名中使用 `Self::Item`；在 `impl Container for Cell` 中绑定 `type Item = Int`；在受约束泛型函数 `fn unwrap_item<T: Container>(box_val: T) -> T::Item` 中直接投影返回具体类型。
3. **动态分发对象（`dyn Trait`）**：支持 `dyn Trait` 类型标注与异构集合 `List<dyn Drawable>`。静态检查器会自动执行**对象安全性检查**（拒绝包含关联类型、缺少 `self` 或在签名中按值出现 `Self` 的 Trait 转为 `dyn`）；原生 AOT 代码生成会安全降级为 `std::sync::Arc<dyn Trait + Send + Sync>`，并注意不在 trait 默认方法中生成 `self.clone()` 以保证对象安全。

```vitro
module cookbook::ch14_traits_dyn

pub trait Formatter {
  fn raw(self) -> String

  fn tagged(self) -> String {
    "[v2] " + self.raw()
  }
}

pub trait Accumulator {
  type Output

  fn finish(self) -> Self::Output
}

struct Metric {
  name: String,
}

struct Alert {
  level: String,
}

struct Counter {
  total: Int,
}

impl Formatter for Metric {
  fn raw(self) -> String {
    "metric:" + self.name
  }
}

impl Formatter for Alert {
  fn raw(self) -> String {
    "alert:" + self.level
  }

  fn tagged(self) -> String {
    "[URGENT] " + self.raw()
  }
}

impl Accumulator for Counter {
  type Output = Int

  fn finish(self) -> Self::Output {
    self.total
  }
}

fn read_out<T: Accumulator>(acc: T) -> T::Output {
  acc.finish()
}

fn render_all(items: List<dyn Formatter>) -> String {
  let mut parts: List<String> = []
  for item in items {
    parts = parts.push(item.tagged())
  }
  parts.join(" | ")
}

test "default methods, associated types, and dyn Trait dispatch work together" {
  let items: List<dyn Formatter> = [Metric { name: "qps" }, Alert { level: "high" }]
  let rendered = render_all(items)
  assert(rendered == "[v2] metric:qps | [URGENT] alert:high", "dyn dispatch + defaults")

  let total: Int = read_out(Counter { total: 42 })
  assert(total == 42, "associated type projection")
}
```

---

## 14.4 纯 `std` 语言服务器协议：`vitro lsp`

Vitro 内置基于 `Content-Length` 帧封装的 JSON-RPC 2.0 stdio 语言服务器，开箱即用、无需额外运行时：

```bash
vitro lsp --stdio
```

当前已支持的核心 LSP 能力：

| LSP 方法 | 背后驱动能力 | 用途说明 |
| --- | --- | --- |
| `initialize` / `shutdown` / `exit` | 协议生命周期管理 | 宣告编辑同步、悬停、跳转、补全、符号、格式化与 Code Action 能力 |
| `textDocument/didOpen` / `didChange` / `didSave` / `didClose` | `vitro_check`（支持 `vitro.toml` 多文件工程解析） | 实时发布 0-based `textDocument/publishDiagnostics` 诊断 |
| `textDocument/hover` | AST 符号查询 + 标准能力文档 | 悬停显示精确签名、`effects [...]`、契约数与成员 |
| `textDocument/definition` | 本模块与跨模块项目索引 | 跳转到函数、结构体、枚举、Trait、能力与类型别名定义处 |
| `textDocument/completion` | 符号表 + `.` 点号能力方法补全 | 输入 `sqlite.` / `pg.` / `json.` / `http.` / `async_io.` 等触发方法签名补全 |
| `textDocument/documentSymbol` | `vitro_syntax` AST 扫描 | 提供大纲视图符号树 |
| `textDocument/formatting` | `vitro_edit::format_source` | 一键规范排版并完整保留注释 |
| `textDocument/codeAction` | `vitro_edit::apply_add_effect` | 针对缺少 `effects [...]` 的 `E2001` 诊断一键生成 `Add effect ...` Quick Fix |

完整集成示例可参考源码仓库的 [examples/p0_p2_showcase.vt](../../examples/p0_p2_showcase.vt)。
