# 第 5 章：显式副作用、能力边界与特权审计

Vitro 面向 AI Agent 与高可靠系统设计的核心哲学，浓缩为一句话就是：**函数签名就是边界契约**。在其他语言里，一个看似无害的 `calculate_discount(order)` 函数可能在深处偷偷查询数据库、读取系统时钟甚至发送 HTTP 请求；而在 Vitro 中，**所有副作用都在签名里一览无遗，并可用 `vitro audit` 做全工程传递审计**。

---

## 5.1 `effects [...]`：透明的副作用代数

如果一个函数会执行任何外部交互或观测非纯状态，它必须在返回类型之后使用 `effects [...]` 显式列出所用到的副作用标签：

```text
fn sync_profile(id: String) -> Result<String, String>
  effects [fs.read, log.write]
{
  ...
}
```

如果函数没有任何外部副作用（纯函数），则不写 `effects` 子句。纯函数具有极强的本地可推理性：给定相同输入，行为完全由函数体决定，绝不会读取磁盘、时钟、环境变量或网络。

### 两个核心静态诊断：`E2001` 与 `W3001`

1. **`error[E2001]`（副作用逃逸）**：当函数体内部调用了带副作用的能力方法或另一个带 `effects` 的函数，但当前函数签名未声明对应副作用时，编译器拒绝通过并给出结构化 `AddEffect` 修复建议（`vitro edit add-effect` 可直接消费该建议完成自动修复）。
2. **`warning[W3001]`（冗余副作用声明）**：当函数签名声明了某个副作用（如 `effects [io.write]`），但函数体重构后已经不再调用任何产生该副作用的操作时，编译器发出 `W3001` 警告，提醒收紧权限边界。

```text
module demo::effect_diag

fn helper() -> Unit {
  io.println("oops") // error[E2001]: invokes effect `io.write`, not declared in `effects [...]`
}
```

> **例外规则**：`test "..." { ... }` 块免除 `effects [...]` 声明限制，因此在单元测试中可以直接调用任意有副作用的函数、能力或构造内联 `mock`。

---

## 5.2 完整标准能力与副作用矩阵

Vitro `0.0.1` 内置了覆盖基础 I/O、异步反应堆、TCP/TLS/HTTP、SQLite/PostgreSQL、密码学、可观测性与 FFI 边界的完整标准能力（无需手写 `capability` 即可直接使用），同时也允许在模块中通过显式 `capability` 声明进行扩展或覆盖。

### 1. 有副作用的标准能力与 `effects` 标签

| 能力 | 代表方法 | 所需 `effects` | 所属类别 / 说明 |
| --- | --- | --- | --- |
| `io` | `io.println(msg)` | `io.write` | 标准输出打印（测试/Trace 中自动捕获至 `stdout`） |
| `sys_clock` | `sys_clock.now_ms()` | `clock.now` | 当前系统毫秒时间戳 |
| `task` | `task.sleep_ms(ms)` | `clock.sleep` | 阻塞休眠指定毫秒数 |
| `task` | `task.spawn(f)`、`task.parallel_map(xs, f)` | `task.spawn` | 独立 OS 线程任务派生与保序并行映射 |
| `env` | `env.args()`、`env.get(key)` | `env.read` | 读取命令行参数（含 `--` 透传参数）与环境变量 |
| `log` | `log.info(ev, detail)`、`log.warn(ev, detail)` | `log.write` | 记录结构化日志事件 |
| `fs` | `read_text`、`exists`、`read_bytes`、`read_range` | `fs.read` | 文本与二进制范围读取 |
| `fs` | `write_text`、`write_bytes`、`append_bytes`、`sync` | `fs.write` *(特权)* | 文本/二进制写入、追加与 `sync_all` 持久化刷盘 |
| `http` | `get`、`post`、`request`、`respond_once`、`serve` | `net.http` *(特权)* | 同步 HTTP/HTTPS 客户端与多线程服务端 |
| `tcp` | `listen`、`local_addr`、`accept`、`connect`、`read`、`write`、`close`、`listen_unix`、`connect_unix` | `net.tcp` *(特权)* | 纯 `std` 阻塞/超时 TCP 与 Unix 域套接字 |
| `tcp` | `accept_async`、`read_async`、`write_async` | `net.tcp, async.io` *(含特权)* | 基于 OS `kqueue`/`epoll` 反应堆与 M:N 工作池的非阻塞异步 TCP |
| `tls` | `connect`、`connect_mtls`、`read`、`write`、`close` | `net.tcp` *(特权)* | TLS 与双向认证 mTLS 客户端接口 |
| `async_io` | `sleep_ms`、`yield_now`、`read_text`、`write_text`、`http_*`、`join_all`、`race`、`with_timeout`、`select_index`、`block_on` | `async.io` | 非阻塞定时器/网络反应堆与 `Future<T>` 组合子 |
| `sqlite` | `sqlite.query`、`sqlite.query_params` | `db.read` | 嵌入式 SQLite 只读与参数化查询 |
| `sqlite` | `sqlite.exec`、`sqlite.exec_params` | `db.write` *(特权)* | 嵌入式 SQLite DDL/DML 写操作 |
| `pg` | `pg.query`、`pg.query_params` | `db.read` | 纯 `std` PostgreSQL Wire Protocol v3.0 查询 |
| `pg` | `pg.exec`、`pg.exec_params` | `db.write` *(特权)* | PostgreSQL Wire Protocol v3.0 写操作 |
| `crypto` | `crypto.random_bytes(len)` | `sys.random` | 读取 `/dev/urandom` 生成密码学安全随机字节 |
| `otel` | `span_start`、`span_end`、`metric_inc`、`metric_gauge`、`export_json` | `obs.trace` | OpenTelemetry 追踪跨度与指标收集导出 |
| `sys` | `sys.pid()` | `sys.info` | 获取当前操作系统进程 ID |
| `sys` | `sys.install_signal_trap(name)`、`sys.signal_triggered(name)` | `sys.signal` *(特权)* | POSIX 信号捕获（`SIGINT`/`SIGTERM`/`SIGHUP`/`SIGUSR1`/`SIGUSR2`） |
| `ffi` | `ffi.call_c`、`ffi.call_c_bytes`、`ffi.exec_plugin` | `ffi.unsafe` *(特权)* | 显式不安全边界：`dlopen`/`dlsym` C ABI 调用与带超时子进程插件执行 |

### 2. 纯计算标准能力（0 副作用）

以下标准能力虽然同样以 `cap.method(...)` 命名空间形式调用，但内部均为**确定性纯计算**，调用时**不需要**声明任何 `effects [...]`：

| 能力 | 代表方法 | 说明 |
| --- | --- | --- |
| `json` | `encode`、`encode_pretty`、`decode::<T>`、`parse_object`、`parse_list`、`get_str`/`get_int`/`get_bool`/`get_float`/`get_path`、`stringify_*`、`pair`、`object` | 强类型 JSON 编解码与路径提取 |
| `hash` | `hash.sha256(input)` | 纯 `std` FIPS 180-4 SHA-256 摘要 |
| `bits` | `and`、`or`、`xor`、`not`、`shl`、`shr`、`u32_be`、`put_u32_be` | 整数位运算与大端 `u32` 编解码 |
| `proto` | `encode_varint`、`decode_varint`、`encode_field_*`、`decode_fields`、`grpc_frame`/`unframe`、`ws_encode_frame`/`decode_frame` | Protobuf v3、gRPC 帧与 RFC 6455 WebSocket 帧 |
| `compress` | `lz4_compress`、`lz4_decompress`、`crc32` | 纯 `std` LZ4 块压缩与 CRC32 校验 |
| `regex` | `is_match`、`find`、`find_all`、`replace_all` | 线性时间 Thompson NFA 正则引擎（无回溯 ReDoS） |
| `time` | `format_rfc3339`、`parse_rfc3339`、`add_ms`、`diff_ms` | UTC RFC 3339 时间格式化/解析与毫秒算术 |
| `crypto`（确定性部分） | `hmac_sha256`、`hmac_sha256_hex`、`constant_time_eq`、`base64_*`、`base64url_*`、`jwt_sign_hs256`、`jwt_verify_hs256`、`aead_encrypt`、`aead_decrypt` | HMAC、恒定时间比对、Base64/URL、HS256 JWT 与 ChaCha20-Poly1305 AEAD |

---

## 5.3 自定义 `capability` 边界设计

对于业务系统中的数据库、消息队列、缓存（KV）、审计日志或第三方支付网关，你应当使用 `capability` 关键字显式抽象出最小接口边界：

```text
capability ledger_db {
  fn get_balance(account: String) -> Result<Int, String> effects [db.read]
  fn save_balance(account: String, amount: Int) -> Result<Unit, String> effects [db.write]
}
```

### 为什么用 `capability` 而不是直接写死具体实现？

1. **细粒度权限读写分离**：读操作声明 `db.read`，写操作声明 `db.write`。审计代码时，只需看函数签名带有 `effects [db.read]`，就可以百分之百确定它绝对没有写入数据库的能力。
2. **天然可测试与可回放**：自定义 `capability` 无需依赖复杂的接口注入（Dependency Injection）样板代码，可以直接在 `mock ledger_db { ... }` 中被测试沙箱确定性接管（详见第 7 章）。
3. **可扩展内置能力**：如果在模块里声明 `capability io { fn eprintln(msg: String) -> Unit effects [io.err] }`，它会与内置 `io.println` 自动合并，不会产生 `E1002` 冲突。

---

## 5.4 `vitro audit`：特权副作用全链路审计

在大型后端或安全合规工程中，代码审查者经常需要快速回答一个关键问题：**“整个工程里究竟有哪些函数直接或间接触及了高危权限（例如原生 C FFI、写磁盘、写数据库、网络监听或信号处理）？”**

`vitro audit` 专门为此而生。它会静态扫描整个工程或单文件的全部函数与 `impl` 方法，追踪直接调用边与传递调用边，并筛选出直接或间接触及以下 **6 类特权副作用（`PRIVILEGED_EFFECTS`）** 的函数：

- `ffi.unsafe`（原生 C 动态库 / 子进程插件边界）
- `net.tcp`（底层 TCP / TLS / Unix 套接字）
- `net.http`（HTTP / HTTPS 客户端与服务端）
- `fs.write`（文件系统写入、追加与刷盘）
- `db.write`（SQLite / PostgreSQL 写操作）
- `sys.signal`（POSIX 信号捕获）

同时，非特权副作用（如 `sys.random`、`sys.info`、`fs.read`、`db.read`、`async.io`、`obs.trace`、`io.write`、`log.write`）也会一并记录在每个条目的 `direct_effects` 与 `transitive_effects` 字段中，方便完整还原调用链上下文。

### 实战命令与输出示例

```bash
# 文本报告（适合终端快速审阅）
vitro audit examples/cloud_gateway.vt

# 结构化 JSON（适合 CI 安全门禁脚本与 Agent 消费）
vitro audit --json examples/cloud_gateway.vt
```

在 `examples/cloud_gateway.vt` 上运行 `vitro audit` 会清晰列出每条特权调用链：

```text
Audit: 3 function(s) touching privileged effects across 1 module(s) (12 function(s) audited):
  demo::cloud_gateway::run_gateway_server (examples/cloud_gateway.vt:206)
    privileged: net.tcp
    declared: async.io, net.tcp, obs.trace
    direct: async.io, net.tcp
  ...
  demo::cloud_gateway::main (examples/cloud_gateway.vt:239)
    privileged: net.tcp
    declared: async.io, io.write, net.tcp, obs.trace, sys.random, task.spawn
    direct_calls: demo::cloud_gateway::run_gateway_server [net.tcp], demo::cloud_gateway::send_gateway_request [net.tcp]
    transitive_calls: demo::cloud_gateway::run_gateway_server [net.tcp], demo::cloud_gateway::send_gateway_request [net.tcp]
```

如果工程中没有任何函数触及上述 6 类特权副作用，命令会输出：
`OK: audited <M> module(s), <N> function(s), 0 functions touching privileged effects`。在 CI 中可直接解析 `vitro audit --json` 的 `privileged_effects` 与 `entries[]`，确保核心领域模块绝不意外引入 `ffi.unsafe` 或 `db.write`。

---

## 5.5 完整可运行示例：只读查询与写审计分离

```vitro
module cookbook::ch05_effects

struct Wallet {
  owner: String,
  balance: Int,
}

capability wallet_store {
  fn load(owner: String) -> Result<Wallet, String> effects [store.read]
  fn save(w: Wallet) -> Result<Unit, String> effects [store.write]
}

fn can_afford(owner: String, cost: Int) -> Result<Bool, String> effects [store.read] {
  let w = wallet_store.load(owner)?
  Ok(w.balance >= cost)
}

fn charge_wallet(owner: String, cost: Int) -> Result<Wallet, String>
  effects [store.read, store.write, log.write]
{
  let w = wallet_store.load(owner)?
  if w.balance < cost {
    log.warn("wallet.insufficient", owner)
    return Err("insufficient balance")
  }
  let updated = Wallet { owner: w.owner, balance: w.balance - cost }
  wallet_store.save(updated)?
  log.info("wallet.charged", owner)
  Ok(updated)
}

mock wallet_store {
  fn load(owner: String) -> Result<Wallet, String> {
    if owner == "alice" {
      Ok(Wallet { owner: "alice", balance: 500 })
    } else {
      Err("not found")
    }
  }
  fn save(w: Wallet) -> Result<Unit, String> {
    Ok(())
  }
}

test "ch05 read-only vs write effects isolation" {
  let ok_check = can_afford("alice", 200)
  assert(ok_check == Ok(true), "alice can afford 200")

  let charged = charge_wallet("alice", 200)
  assert(charged == Ok(Wallet { owner: "alice", balance: 300 }), "balance reduced to 300")

  let failed = charge_wallet("alice", 900)
  assert(failed == Err("insufficient balance"), "overdraft rejected")
}
```

---

## 小结与练习

- **核心要点**：`effects [...]` 显式追踪调用链上的每一种外部副作用（缺则报 `E2001`，多余则报 `W3001`）；`json`、`hash`、`bits`、`proto`、`compress`、`regex`、`time` 及确定性 `crypto` 属于纯计算（0 副作用）；`vitro audit` 提供全工程 6 类特权副作用的直接与传递调用审计。
- **动手练习**：在上面的示例中尝试移除 `can_afford` 签名上的 `effects [store.read]`，运行 `vitro check --json`，观察编译器输出的 `fix` 字段如何精准指出修复动作；再用 `vitro edit add-effect --dry-run` 预览自动补全效果，并运行 `vitro audit --json` 观察输出结构。
- **导航**：上一章：[第 4 章：泛型、Trait 接口、关联类型与闭包](./04-generics-traits-and-closures.md) · 下一章：[第 6 章：精化类型、前后置契约与属性模糊测试](./06-contracts-and-refinements.md)
