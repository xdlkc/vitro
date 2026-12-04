# 第 9 章：结构化并发、同步原语与异步反应堆

面向高吞吐后端与云原生控制平面时，程序既需要**多核 CPU 并行计算与线程安全状态共享**，也需要**低开销非阻塞事件反应堆与 OS 原生网络多路复用**。本章全面讲解 Vitro `0.0.1` 的结构化并发原语、`CancelToken` / `AtomicInt` / `RwCell<T>` 同步工具、基于反应堆的 `async fn` / `.await` / `async_io`，以及 `kqueue` / `epoll` 非阻塞异步 TCP（`tcp.*_async`）。

> 本章假设你已经在[第 4 章](./04-generics-traits-and-closures.md)掌握了泛型、`Fn` 闭包与 Trait 抽象。

---

## 9.1 为什么 Vitro 并发不需要 `'a`、`Send` 或 `Sync`？

传统系统语言往往需要用户手动标注生命周期 `'a`、线程安全标记 `Send`/`Sync` 与 `Arc<Mutex<T>>` 来静态防止数据竞争；Vitro 通过四项语言级约束从源头消除了这层心智负担：

| 设计支柱 | Vitro 机制 | 并发收益 |
| --- | --- | --- |
| **默认不可变值语义** | 函数参数与 `let` 绑定均为不可变值语义（`List`/`Map`/`Bytes` 底层采用 `Arc::make_mut` CoW） | 两个任务永远无法通过隐式可变引用同时写同一块内存 |
| **`let mut` 词法隔离** | `let mut` 仅限于当前局部作用域；闭包捕获自由变量时按值隔离复制 | 闭包内外各自持有独立快照，消除隐式共享竞态 |
| **受控同步原语** | 只有内建句柄 `Task<T>`、`Channel<T>`、`CancelToken`、`AtomicInt`、`RwCell<T>` 与 `Future<T>` 封装跨线程状态 | 共享通信边界显式可见 |
| **副作用穿透与双后端自动降级** | `task.spawn` / `parallel_map` 强制 `effects [task.spawn]`；闭包内部副作用自动穿透检查（`E2001`）；`--backend native` 自动生成 `Arc<dyn Fn(...) + Send + Sync>` | 源码零并发注解，同时兼顾 VM 确定性检验与原生多核吞吐 |

---

## 9.2 多核任务与通道：`Task<T>`、`task.parallel_map` 与 `Channel<T>`

### 1. `Task<T>` 与 `task.parallel_map`

- `task.spawn(f: Fn() -> T) -> Task<T>`（`effects [task.spawn]`）：在独立 OS 线程（VM 下为独立子 VM 线程）启动任务并返回句柄。
- `t.join() -> Result<T, String>`（句柄等待，不额外引入副作用）：
  1. 正常完成返回 `Ok(val)`；
  2. 子任务触发 `assert` 失败或契约违背时捕获为 `Err(...)`，不拖垮主线程；
  3. 同一句柄第二次 `.join()` 安全返回 `Err("task already joined")`。
- `task.parallel_map(items: List<T>, f: Fn(T) -> R) -> List<R>`（`effects [task.spawn]`）：按硬件并发度在多核间动态分片执行，**严格保持原始输入顺序**返回结果。

### 2. `Channel<T>` 线程安全消息通道

| 方法签名 | 行为说明 |
| --- | --- |
| `Channel::new() -> Channel<T>` | 创建无界 FIFO 通道（底层 `Mutex<VecDeque<T>> + Condvar`） |
| `ch.send(val: T) -> Result<Unit, String>` | 写入队列并唤醒等待消费者；通道关闭后写入返回 `Err(...)` |
| `ch.recv() -> Option<T>` | 阻塞等待下一条消息；通道关闭且队列排空时返回 `None` |
| `ch.recv_timeout(timeout_ms: Int) -> Option<T>` | **带超时阻塞接收**，超时未收到或通道关闭排空返回 `None`（适合工作循环周期性检查取消信号） |
| `ch.try_recv() -> Option<T>` | 非阻塞尝试读取，无消息立即返回 `None` |
| `ch.close() -> Unit` | 关闭通道并唤醒所有阻塞在 `recv()` / `recv_timeout()` 的接收方 |

下面这个完整可验证模块结合了 `task.parallel_map`、`task.spawn`、`Channel.recv_timeout` 与防重复 `.join()` 检查：

```vitro
module cookbook::ch09_tasks_and_channels

fn hash_batch(inputs: List<String>) -> List<String> effects [task.spawn] {
  task.parallel_map(inputs, |item| hash.sha256(item))
}

fn worker_drain(ch: Channel<Int>) -> Int {
  let mut sum = 0
  let mut running = true
  while running {
    match ch.recv_timeout(20) {
      Some(v) => {
        sum = sum + v
      },
      None => {
        running = false
      },
    }
  }
  sum
}

fn main() -> Result<Unit, String> effects [task.spawn, io.write] {
  let digests = hash_batch(["alpha", "beta", "gamma"])
  let ch: Channel<Int> = Channel::new()
  let worker = task.spawn(|| worker_drain(ch))
  ch.send(10)?
  ch.send(20)?
  ch.send(12)?
  ch.close()
  let total = worker.join()?
  io.println("digests=" + to_string(digests.len()) + " total=" + to_string(total))
  Ok(())
}

test "parallel_map preserves order, Channel recv_timeout works, and double-join errors" {
  let out = hash_batch(["a", "b", "c"])
  assert(out.len() == 3, "parallel_map length matches")
  assert(out[0] == hash.sha256("a") && out[2] == hash.sha256("c"), "parallel_map preserves order")

  let ch: Channel<Int> = Channel::new()
  assert(ch.try_recv() == None, "fresh channel try_recv is None")
  assert(ch.recv_timeout(5) == None, "empty channel recv_timeout returns None")

  let worker = task.spawn(|| worker_drain(ch))
  let _ = ch.send(15)
  let _ = ch.send(27)
  ch.close()
  assert(worker.join() == Ok(42), "worker summed channel items")
  let second_join = match worker.join() {
    Ok(_) => false,
    Err(msg) => msg.contains("already joined"),
  }
  assert(second_join, "double join returns error cleanly")

  let send_after_close = match ch.send(99) {
    Ok(_) => false,
    Err(_) => true,
  }
  assert(send_after_close, "send after close returns Err")
}
```

---

## 9.3 V2 同步原语：`CancelToken`、`AtomicInt` 与 `RwCell<T>`

除了通道消息传递，长驻后台循环与并发状态机还需要三类轻量同步原语（均为内建句柄，操作自身不额外引入副作用）：

1. **`CancelToken`（树状父子级联取消）**：
   - `CancelToken::new()` 创建根令牌；
   - `token.child() -> CancelToken` 派生子令牌；
   - `token.cancel()` 触发取消并**自动级联至所有子孙节点**（在父节点已取消后再调用 `.child()` 派生的子节点也会立即处于已取消状态）；
   - `token.is_cancelled() -> Bool` 非阻塞查询是否已取消。
2. **`AtomicInt`（64 位无锁原子整数）**：
   - `AtomicInt::new(val: Int)`、`load() -> Int`、`store(val: Int) -> Unit`、`fetch_add(delta: Int) -> Int`（返回递增前旧值）、`compare_exchange(expected: Int, new_val: Int) -> Bool`。
3. **`RwCell<T>`（读写锁保护状态单元）**：
   - `RwCell::new(val: T)`、`read() -> T`（共享读锁并返回当前快照）、`write(val: T) -> Unit`（独占写锁覆盖）、`update(f: Fn(T) -> T) -> T`（**在持有写锁期间原子执行 `f(old)` 并提交新值**，避免先读后写丢失更新）。

```vitro
module cookbook::ch09_sync_primitives

struct ServiceState {
  root_cancel: CancelToken,
  requests: AtomicInt,
  routes: RwCell<Map<String, Int>>,
}

fn new_state() -> ServiceState {
  let empty: Map<String, Int> = Map::new()
  ServiceState {
    root_cancel: CancelToken::new(),
    requests: AtomicInt::new(0),
    routes: RwCell::new(empty),
  }
}

fn record_hit(st: ServiceState, route: String) -> Int {
  let _ = st.requests.fetch_add(1)
  let updated = st.routes.update(|m| {
    let prev = match m[route] {
      Some(n) => n,
      None => 0,
    }
    m.set(route, prev + 1)
  })
  match updated[route] {
    Some(n) => n,
    None => 0,
  }
}

test "CancelToken hierarchy, AtomicInt CAS, and RwCell.update under concurrency" {
  let st = new_state()
  let worker_cancel = st.root_cancel.child()
  let leaf_cancel = worker_cancel.child()
  assert(!leaf_cancel.is_cancelled(), "fresh hierarchy not cancelled")

  let t1 = task.spawn(|| {
    let mut i = 0
    while i < 5 {
      let _ = record_hit(st, "/health")
      i = i + 1
    }
    true
  })
  let t2 = task.spawn(|| {
    let mut i = 0
    while i < 5 {
      let _ = record_hit(st, "/health")
      i = i + 1
    }
    true
  })
  assert(t1.join() == Ok(true) && t2.join() == Ok(true), "concurrent RwCell.update workers finished")
  assert(st.requests.load() == 10, "AtomicInt counted all 10 requests")
  assert(st.routes.read()["/health"] == Some(10), "RwCell.update serialized map updates without lost increments")

  // AtomicInt compare_exchange
  assert(st.requests.compare_exchange(10, 100), "CAS succeeds when expected == 10")
  assert(!st.requests.compare_exchange(10, 200), "CAS fails when value already changed")
  assert(st.requests.load() == 100, "AtomicInt retains 100")

  // CancelToken cascades from parent to all descendants
  st.root_cancel.cancel()
  assert(worker_cancel.is_cancelled() && leaf_cancel.is_cancelled(), "cancel cascades down tree")
  let late_child = st.root_cancel.child()
  assert(late_child.is_cancelled(), "child spawned after parent cancel starts cancelled")
}
```

---

## 9.4 `async fn`、`.await` 与事件反应堆（`async_io`）

### 1. `async fn`、`Future<T>` 与 `block_on`

- 声明 `async fn fetch(id: Int) -> Result<String, String>` 时，函数体及 `?` 按 `Result<String, String>` 校验，而调用方获得的返回值类型自动为 **`Future<Result<String, String>>`**。
- 在 `async fn` 或 `test` 块中，使用 **`fut.await`**（`vitro fmt` 规范写法；亦兼容前缀 `await fut`）挂起等待结果；使用 `fut.is_ready()` 可非阻塞探测就绪状态。
- 在普通同步 `fn` 中不允许直接写 `.await`（否则报 `E2003`），应声明 `effects [async.io]` 并通过 **`async_io.block_on(fut)`** 同步桥接驱动完成；`async fn main()` 则由运行时自动等待。

### 2. `async_io` 反应堆原语全览（`effects [async.io]`）

| 方法签名 | 说明 |
| --- | --- |
| `async_io.sleep_ms(ms: Int) -> Future<Unit>` | 单后台 `TimerReactor` 异步定时休眠 |
| `async_io.yield_now() -> Future<Unit>` | 让出当前协程一次调度 |
| `async_io.read_text(path)` / `async_io.write_text(path, content)` | 异步读取 / 写入文本文件（返回 `Future<Result<..., String>>`） |
| `async_io.http_get(url)` / `http_post(url, body, content_type)` / `http_request(method, url, headers, body)` | 非阻塞 HTTP/HTTPS 客户端请求 |
| `async_io.http_serve(port, max_requests, handler)` | 同步绑定端口并在反应堆事件循环中异步处理至多 `max_requests` 个 HTTP 请求 |
| `async_io.join_all(futures: List<Future<T>>) -> Future<List<T>>` | 并发等待全部 `Future` 完成，按原顺序返回结果列表 |
| `async_io.race(futures: List<Future<T>>) -> Future<Result<T, String>>` | 竞速等待首个完成的 `Future` 并返回其结果 |
| `async_io.with_timeout(fut: Future<T>, timeout_ms: Int) -> Future<Result<T, String>>` | 限时等待 `Future`，超时返回 `Err(...)` |
| `async_io.select_index(futs: List<Future<T>>) -> Future<Int>` | 基于 `on_ready` 回调立即唤醒，返回首个就绪 `Future` 的下标 |
| `async_io.block_on(future: Future<T>) -> T` | 在同步函数中阻塞驱动 `Future<T>` 到完成 |

> **Mock 写法避坑指南**：在 `test` 中编写 `mock async_io { ... }` 时，若使用 `async fn`，编译器已自动把返回值包装为 `Future<...>`，因此签名的返回类型**直接写内部类型**（如 `async fn read_text(path: String) -> Result<String, String>`），切勿再手动外包一层 `Future<...>`！

```vitro
module cookbook::ch09_async_reactor

async fn fetch_config_value(path: String) -> Result<String, String>
  effects [async.io]
{
  async_io.yield_now().await
  async_io.read_text(path).await
}

fn load_pair_sync(p1: String, p2: String) -> List<Result<String, String>>
  effects [async.io]
{
  async_io.block_on(async_io.join_all([fetch_config_value(p1), fetch_config_value(p2)]))
}

test "async_io join_all, with_timeout, select_index, race, and mock async_io" {
  mock async_io {
    async fn read_text(path: String) -> Result<String, String> {
      Ok("cfg:" + path)
    }
    async fn http_get(url: String) -> Result<String, String> {
      Ok("{\"status\":\"ok\",\"url\":\"" + url + "\"}")
    }
  }

  let pair = load_pair_sync("a.toml", "b.toml")
  assert(pair.len() == 2 && pair[0] == Ok("cfg:a.toml") && pair[1] == Ok("cfg:b.toml"), "block_on + join_all + mock async_io")

  let body = async_io.http_get("https://status.example.com").await
  assert(body == Ok("{\"status\":\"ok\",\"url\":\"https://status.example.com\"}"), "mock async_io http_get")

  // Real timer reactor combinators: select_index, race, and with_timeout
  let winner = async_io.select_index([async_io.sleep_ms(200), async_io.sleep_ms(5)]).await
  assert(winner == 1, "select_index picks fastest future")

  let raced = async_io.race([async_io.sleep_ms(200), async_io.sleep_ms(5)]).await
  assert(raced == Ok(()), "race returns first completed result")

  let timed = async_io.with_timeout(async_io.sleep_ms(200), 10).await
  let is_timeout_err = match timed {
    Ok(_) => false,
    Err(_) => true,
  }
  assert(is_timeout_err, "with_timeout returns Err when deadline expires")
}
```

---

## 9.5 OS 原生 `kqueue` / `epoll` 非阻塞异步 TCP（`tcp.*_async`）

当服务需要直接操作字节帧（例如 Redis 协议、自定义 RPC 或零信任网关）时，`tcp` 能力同时提供了**阻塞/超时接口**（`effects [net.tcp]`）与 **OS 原生非阻塞事件驱动接口**（`effects [net.tcp, async.io]`）：

| 类别 | 方法签名 | 所需 `effects` | 实现机制 |
| --- | --- | --- | --- |
| 同步 TCP / Unix | `tcp.{listen(addr), local_addr(lid), accept(lid, timeout_ms), connect(addr, timeout_ms), read(cid, max), write(cid, data), close(hid), listen_unix(path), connect_unix(path, timeout_ms)}` | `net.tcp` | 纯 `std` 阻塞/超时 TCP 与 Unix 域套接字（`#[cfg(unix)]`） |
| 异步反应堆 TCP | `tcp.accept_async(lid: Int) -> Future<Result<Int, String>>` / `tcp.read_async(cid: Int, max_bytes: Int) -> Future<Result<Bytes, String>>` / `tcp.write_async(cid: Int, data: Bytes) -> Future<Result<Int, String>>` | `net.tcp, async.io` | 基于 macOS/BSD `kqueue`、Linux `epoll`（其他平台回退 `poll`）非阻塞 I/O 反应堆与有界 M:N 工作池（VM `2..=16`、Native `2..=32` 线程） |

同样注意：在 `mock tcp { ... }` 中覆写 `accept_async`、`read_async`、`write_async` 时，使用 `async fn` 只需写出内部 `Result<...>` 返回类型。下面展示一个完整可验证的异步协议处理函数与全链路 `mock tcp` 离线测试：

```vitro
module cookbook::ch09_async_tcp

async fn handle_one_ping(lid: Int, cancel: CancelToken) -> Result<Int, String>
  effects [net.tcp, async.io]
{
  if cancel.is_cancelled() {
    return Ok(0)
  }
  let conn = tcp.accept_async(lid).await?
  let req = tcp.read_async(conn, 1024).await?
  let req_text = req.to_string()?
  let reply = if req_text.trim() == "PING" {
    Bytes::from_string("+PONG\r\n")
  } else {
    Bytes::from_string("-ERR unknown\r\n")
  }
  let wrote = tcp.write_async(conn, reply).await?
  let _ = tcp.close(conn)?
  Ok(wrote)
}

test "mock tcp verifies kqueue/epoll async accept/read/write offline" {
  mock tcp {
    async fn accept_async(listener_id: Int) -> Result<Int, String> {
      Ok(listener_id + 10)
    }
    async fn read_async(conn_id: Int, max_bytes: Int) -> Result<Bytes, String> {
      assert(conn_id == 17 && max_bytes == 1024, "expected conn_id and max_bytes")
      Ok(Bytes::from_string("PING\r\n"))
    }
    async fn write_async(conn_id: Int, data: Bytes) -> Result<Int, String> {
      assert(data == Bytes::from_string("+PONG\r\n"), "writes PONG reply")
      Ok(data.len())
    }
    fn close(handle_id: Int) -> Result<Unit, String> {
      Ok(())
    }
  }

  let cancel = CancelToken::new()
  let wrote = handle_one_ping(7, cancel).await
  assert(wrote == Ok(7), "mocked async TCP handler wrote 7 bytes")

  cancel.cancel()
  assert(handle_one_ping(7, cancel).await == Ok(0), "cancelled listener short-circuits")
}
```

---

## 小结与练习

- **核心要点**：`Task<T>`、`task.parallel_map` 与 `Channel<T>`（含 `.recv_timeout`）负责多核计算与流水线调度；`CancelToken`、`AtomicInt` 与 `RwCell<T>`（含 `.update`）提供树状取消与共享状态协调；`async fn` / `.await` / `async_io` 组合子与 `kqueue`/`epoll` 异步 `tcp.*_async` 在显式 `effects [async.io]` 边界内完成高并发非阻塞 I/O。
- **动手练习**：扩展本节的 `handle_one_ping` 示例，使用 `async_io.with_timeout(tcp.read_async(conn, 1024), 50)` 为异步读包加上 50 ms 读超时保护，并用 `vitro test` 验证超时与正常两条路径。

---

- **上一章**：[第 8 章：多文件工程、包依赖与数据 I/O](./08-modules-packages-and-data-io.md)
- **下一章**：[第 10 章：云原生系统标准库与外部互操作](./10-systems-stdlib-and-interop.md)
