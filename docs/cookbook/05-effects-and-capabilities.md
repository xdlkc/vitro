# 第 5 章：显式副作用与能力边界

Vitro 面向 AI Agent 与高可靠系统设计的核心哲学，浓缩为一句话就是：**函数签名就是边界契约**。在其他语言里，一个看似无害的 `calculate_discount(order)` 函数可能在深处偷偷查询数据库、读取系统时钟甚至发送 HTTP 请求；而在 Vitro 中，**所有副作用都在签名里一览无遗**。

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

## 5.2 标准内建能力一览

Vitro 内置了以下标准能力（无需手写 `capability` 即可直接使用），同时也允许在模块中通过显式 `capability` 声明进行扩展或覆盖：

| 能力 | 方法 | 声明副作用 | 说明 |
| --- | --- | --- | --- |
| `io` | `io.println(msg: String) -> Unit` | `io.write` | 向标准输出打印一行 |
| `sys_clock` | `sys_clock.now_ms() -> Int` | `clock.now` | 获取当前毫秒级时间戳 |
| `fs` | `fs.read_text(path: String) -> Result<String, String>` | `fs.read` | 读取文本文件 |
| `fs` | `fs.exists(path: String) -> Bool` | `fs.read` | 判断路径是否存在 |
| `fs` | `fs.write_text(path: String, content: String) -> Result<Unit, String>` | `fs.write` | 写入文本文件 |
| `log` | `log.info(event: String, detail: String) -> Unit`、`log.warn(...)` | `log.write` | 记录结构化日志事件 |
| `env` | `env.args() -> List<String>`、`env.get(key: String) -> Option<String>` | `env.read` | 读取命令行参数与环境变量（v2 新增） |
| `task` | `task.sleep_ms(ms: Int) -> Unit` | `clock.sleep` | 休眠指定毫秒数（v2 新增） |
| `http` | `http.get(url)`、`http.respond_once(port, status, body)`、`http.serve(port, max_req, handler)` | `net.http` | HTTP 客户端与服务端能力 |
| `json` | `stringify_str`、`stringify_int`、`pair`、`object`、`parse_object`、`get_str`、`get_int` | **无（0 副作用）** | 纯 JSON 编解码能力 |
| `hash` | `hash.sha256(input: String) -> String` | **无（0 副作用）** | 纯 FIPS 180-4 SHA-256 哈希（v2 新增） |

注意看最后两项：`json` 与 `hash` 虽然以能力命名空间的形式组织调用（`json.parse_object(...)`、`hash.sha256(...)`），但它们是**纯计算**，调用它们**不需要**声明 `effects`！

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

## 5.4 完整可运行示例：只读查询与写审计分离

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

- **核心要点**：`effects [...]` 显式追踪调用链上的每一种外部副作用（缺则报 `E2001`，多余则报 `W3001`）；`json` 与 `hash` 属于纯计算（0 副作用）；业务外部系统应通过 `capability` 拆分读/写权限。
- **动手练习**：在上面的示例中尝试移除 `can_afford` 签名上的 `effects [store.read]`，运行 `vitro check --json`，观察编译器输出的 `fix` 字段如何精准指出修复动作；然后用 `vitro edit add-effect --dry-run` 预览自动补全效果。
