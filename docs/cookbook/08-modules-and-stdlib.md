# 第 8 章：多文件工程、`import`/`pub` 与标准库实战

当代码规模从单文件脚本增长到真实后端服务时，我们需要把领域模型、存储边界、业务逻辑与入口文件拆分到不同模块或独立本地包，并配合环境变量、文件读写、JSON 解析、SHA-256 哈希、定时器与 HTTP 服务等标准能力。本章全面讲解 **Vitro 0.0.1** 的多文件工程体系、`[dependencies]` 与 `vitro.lock` 依赖管理以及标准库实战。

---

## 8.1 `vitro.toml`、`[dependencies]` 与 `vitro.lock`

标准多文件 Vitro 工程使用根目录下的 `vitro.toml` 描述包元信息、入口路径与本地路径依赖：

```toml
[package]
name = "billing_svc"
version = "0.0.1"
entry = "src/main.vt"

[dependencies]
shared_types = { path = "../shared_types" }
```

- `[package]` 与 `name` 为必填项（缺失或格式错误会报 `E0001`）；
- `version` 默认 `"0.0.1"`，`entry` 默认 `"src/main.vt"`；
- `[dependencies]` 支持 `dep = { path = "../dep" }` 与 `dep = "../dep"` 两种写法，传递解析依赖包内的 `src/<submod>.vt`、`src/lib.vt` 与 `src/main.vt`；
- 也可以使用 `vitro add <name> --path <dir>` 与 `vitro remove <name>` 自动增删 `[dependencies]` 并生成/更新 `vitro.lock`（记录 `[[package]]` 的 `name`、`version`、`path` 与基于全部 `.vt` 文件计算的 `checksum = "sha256:..."`）；
- 使用 `vitro tree` 与 `vitro metadata --json` 可随时查看完整依赖与模块导入拓扑。
- 在没有 `vitro.toml` 的目录中，依然支持把多个 `.vt` 文件放在同级目录（或 `src/main.vt`），通过入口文件路径触发自动多文件加载。

---

## 8.2 `import`、`pub` 与静态边界检查（`E1003` / `E1004`）

### 三种 `import` 导入形式

1. **模块限定导入**：`import models` → 使用 `models::Order`、`models::create_order(...)`、`models::State::Paid`、`models::repo.save(...)`。
2. **具名导入**：`import models::{Order, State}` → 直接在当前作用域使用 `Order` 与 `State`。
3. **通配符导入**：`import store::*` → 导入 `store` 模块中所有标记为 `pub` 的顶层符号。

### 可见性控制（`pub`）

在 Vitro `0.0.1` 中，顶层符号（`capability`、`type`、`struct`、`enum`、`fn`）**默认模块私有**；只有显式加上 `pub` 修饰符才会被导出（跨模块与跨依赖包均适用）。

| 错误码 | 触发场景 | 修复方法 |
| --- | --- | --- |
| `E1003` | 模块之间存在循环 `import`（如 `a` 导入 `b`，`b` 又导入 `a`） | 抽取公共类型到第三模块，打破循环依赖 |
| `E1004` | 跨模块具名导入或限定访问未加 `pub` 的符号 | 在源模块对应声明前添加 `pub` 关键字 |
| `E1001` | 找不到目标 `.vt` 文件、模块内无此符号，或在单文件模式检查含 `import` 的文件 | 确认路径位于 `src/` 下并传入工程目录或入口文件检查 |

下面展示一个典型的三文件工程结构片段（`src/models.vt`、`src/store.vt`、`src/main.vt`）：

```text
// 文件：src/models.vt
module models

pub type NonEmpty = String(len >= 1)

pub struct Note {
  id: Int,
  title: NonEmpty,
}

fn internal_salt() -> String {
  "private-only" // 未加 pub，跨模块访问将触发 E1004
}
```

```text
// 文件：src/store.vt
module store

import models::{Note}

pub capability note_repo {
  fn save(n: Note) -> Result<Unit, String> effects [repo.write]
}

pub fn build_note(id: Int, title: String) -> Note {
  Note { id: id, title: title }
}
```

```text
// 文件：src/main.vt
module main

import models
import store::*

fn main() -> Result<Unit, String> effects [repo.write, io.write] {
  let n: models::Note = build_note(1, "0.0.1 modules")
  note_repo.save(n)?
  io.println("saved note #" + to_string(n.id))
  Ok(())
}
```

---

## 8.3 `0.0.1` 标准库能力实战

Vitro `0.0.1` 为后端开发内置了一批开箱即用、纯 `std` 实现（零第三方依赖）的标准能力：

### 1. JSON 解析与构造（`json`，0 副作用）

- 构造：`json.stringify_str(s)`、`json.stringify_int(n)`、`json.pair(k, v)`、`json.object(pairs)`
- 解析：
  - `json.parse_object(raw: String) -> Result<Map<String, String>, String>`：使用递归下降解析器校验 JSON 对象，将标量与嵌套片段展平为字符串键值对（例如 `42` → `"42"`，`true` → `"true"`，`{"k":9}` → `"{\"k\":9}"`）。
  - `json.get_str(raw: String, key: String) -> Option<String>`：安全读取顶层字符串字段。
  - `json.get_int(raw: String, key: String) -> Option<Int>`：安全读取顶层整数字段。

### 2. SHA-256 哈希（`hash`，0 副作用）

- `hash.sha256(input: String) -> String`：纯 `std` FIPS 180-4 SHA-256 实现，返回 64 位小写十六进制摘要（例如 `hash.sha256("abc")` 返回 `"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"`）。

### 3. 进程环境与休眠（`env`、`task`）

- `env.args() -> List<String>`（`effects [env.read]`）：读取进程启动参数列表（支持 `vitro run -- <args...>` 以及可执行 Bundle 的命令行传参）。
- `env.get(key: String) -> Option<String>`（`effects [env.read]`）：读取环境变量。
- `task.sleep_ms(ms: Int) -> Unit`（`effects [clock.sleep]`）：线程休眠指定毫秒数。

### 4. 文件系统与 HTTP 服务（`fs`、`http`）

- `fs.exists(path)`、`fs.read_text(path)`（`effects [fs.read]`）与 `fs.write_text(path, content)`（`effects [fs.write]`）。
- `http.get(url)`、`http.respond_once(port, status, body)` 与 `http.serve(port, max_requests, handler)`（`effects [net.http]`）：
  - `http.serve(port, max_requests, handler)` 绑定 `127.0.0.1:<port>` 并按顺序响应最多 `max_requests` 个 HTTP 请求；
  - `handler` 类型为 `Fn(String, String) -> String`，分别接收 `(method, path)`（例如 `"GET"`、`"/healthz"`）并返回 HTTP 200 响应体字符串；
  - 返回 `Result<Int, String>`，成功时返回实际处理的请求数。

---

## 8.4 完整可运行示例：签名校验与请求路由器

下面这个自包含示例展示了如何把 `json`、`hash`、`parse_int`、`env`、`task` 与 `http.serve` 组合到一个可静检、也可沙箱测试的模块中：

```vitro
module cookbook::ch08_stdlib

struct AuthPayload {
  user: String,
  ts: Int,
  digest: String,
}

fn verify_payload(raw_json: String, secret: String) -> Result<AuthPayload, String> {
  let obj = json.parse_object(raw_json)?
  let user = match obj["user"] {
    Some(u) => u,
    None => { return Err("missing user") },
  }
  let ts = match json.get_int(raw_json, "ts") {
    Some(n) => n,
    None => { return Err("missing integer ts") },
  }
  let sig = hash.sha256(user + ":" + to_string(ts) + ":" + secret)
  Ok(AuthPayload {
    user: user,
    ts: ts,
    digest: sig,
  })
}

fn route_request(method: String, path: String) -> String {
  if method == "GET" && path == "/healthz" {
    return json.object([json.pair("status", json.stringify_str("ok"))])
  }
  if method == "GET" && path == "/digest" {
    return json.object([json.pair("sha256", json.stringify_str(hash.sha256("abc")))])
  }
  json.object([json.pair("error", json.stringify_str("not found: " + path))])
}

fn run_server_from_env() -> Result<Int, String>
  effects [env.read, clock.sleep, net.http]
{
  let port = match env.get("VITRO_PORT") {
    Some(raw) => parse_int(raw)?,
    None => 8080,
  }
  task.sleep_ms(1)
  http.serve(port, 1, route_request)
}

fn main() -> Unit effects [io.write] {
  let sample = "{\"user\":\"ada\",\"ts\":1700000000}"
  match verify_payload(sample, "s3cr3t") {
    Ok(p) => io.println("user=" + p.user + " sig_len=" + to_string(p.digest.len())),
    Err(err) => io.println("err=" + err),
  }
}

test "ch08 json sha256 and mocked stdlib capabilities" {
  let raw = "{\"user\":\"ada\",\"ts\":42,\"active\":true}"
  let obj = match json.parse_object(raw) {
    Ok(m) => m,
    Err(_) => Map::new(),
  }
  assert(obj["active"] == Some("true"), "json scalar bool flattened to string")

  let verified = verify_payload(raw, "k1")
  match verified {
    Ok(p) => {
      assert(p.user == "ada" && p.ts == 42, "parsed user and ts")
      assert(p.digest.len() == 64, "sha256 hex digest is 64 chars")
    },
    Err(_) => assert(false, "expected valid payload"),
  }

  assert(
    hash.sha256("abc") == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    "matches FIPS 180-4 vector",
  )

  mock env {
    fn args() -> List<String> {
      ["app"]
    }
    fn get(key: String) -> Option<String> {
      if key == "VITRO_PORT" {
        Some("9090")
      } else {
        None
      }
    }
  }
  mock task {
    fn sleep_ms(ms: Int) -> Unit {
      ()
    }
  }
  mock http {
    fn get(url: String) -> Result<String, String> {
      Ok("{}")
    }
    fn respond_once(port: Int, status: Int, body: String) -> Result<String, String> {
      Ok("GET /")
    }
    fn serve(port: Int, max_requests: Int, handler: Fn(String, String) -> String) -> Result<Int, String> {
      let body = handler("GET", "/healthz")
      assert(body == "{\"status\":\"ok\"}", "router handles /healthz")
      assert(port == 9090, "reads port from env")
      Ok(max_requests)
    }
  }

  assert(run_server_from_env() == Ok(1), "server served mocked request")
}
```

---

## 小结与练习

- **核心要点**：`vitro.toml`（`[dependencies]`）+ `vitro.lock` + `import` / `pub` 构成了清晰的多文件与跨包边界（`E1003` 防循环依赖，`E1004` 防私有泄露）；`0.0.1` 标准库覆盖 `env`、`fs`、`json`、`hash`、`task`、`http.serve`，并且同样可以通过 `mock` 在沙箱中实现零网络/零磁盘快速单测。
- **动手练习**：在自己的临时目录新建一个包含 `vitro.toml` 与两个 `.vt` 文件的小工程，故意在 `models.vt` 中定义一个不加 `pub` 的函数并在 `main.vt` 中调用，观察 `vitro check` 报出的 `E1004` 提示，随后加上 `pub` 修复。
