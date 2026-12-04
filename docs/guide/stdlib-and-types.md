# 内建类型、纯函数与标准能力参考

本文档完整列出 **Vitro `0.0.1`** 的内建类型系统、无副作用纯函数与集合/并发/系统句柄方法，以及内置标准能力（覆盖 `io`、`sys_clock`、`fs`、`log`、`env`、`task`、`async_io`、`tcp`、`tls`、`sys`、`ffi`、`otel`、`crypto`、`bits`、`proto`、`compress`、`regex`、`time`、`json`、`hash`、`http`、`sqlite`、`pg`）的精确签名与所需 `effects [...]` 声明。所有签名均核对自 `crates/vitro-check/src/checker.rs`、`crates/vitro-check/src/types.rs`、`crates/vitro-vm/src/stdlib.rs` 与 [Vitro 0.0.1 语言规范](../architecture/spec-v2.md)。

> 返回 [用户文档首页](./README.md) · 查看 [CLI 命令与工程结构参考](./cli-reference.md)

---

## 1. 内建类型（Built-in Types）

Vitro 采用静态强类型与默认不可变值语义（`let` 不可变绑定，局部可变需显式写 `let mut`），**不存在 `null` 或隐式类型转换**。

| 类型 | 语义说明 | 构造或典型用法 |
| --- | --- | --- |
| `Int` | 64 位有符号整数 | `42`、`1_000`；支持精化别名如 `type Port = Int(1..=65535)` |
| `Float` | 64 位 IEEE-754 浮点数 | `3.14`、`0.5` |
| `Bool` | 布尔类型 | `true`、`false` |
| `String` | UTF-8 不可变字符串 | `"hello"`；支持 `+` 拼接及精化约束如 `String(len >= 1)` |
| `Unit` | 空值类型（对应无返回值的函数结果） | `()`；函数签名省略 `->` 时默认返回 `Unit` |
| `Option<T>` | 显式可空值容器（替代 `null`） | `Some(v)`、`None`；通过穷尽 `match` 解包 |
| `Result<T, E>` | 显式可恢复错误容器 | `Ok(v)`、`Err(e)`；支持 `?` 提前传播错误与穷尽 `match` |
| `List<T>` | 值语义动态数组（底层采用 `Arc::make_mut` 写时复制 CoW） | `[1, 2, 3]`、`[]`（需类型标注或上下文推导）；`xs = xs.push(v)` |
| `Map<K, V>` | 值语义有序字典（底层采用 `Arc::make_mut` CoW） | `Map::new()`、`m.set(k, v)`、`m[k]` |
| `Range` | 半开或闭区间整数迭代范围 | `0..n`、`1..=10`，用于 `for i in 0..n { ... }` |
| `Fn(P1, ...) -> R` | 一等公民函数与闭包类型（省略 `->` 默认返回 `Unit`） | `\|x\| x * 2`、`\|a: Int, b: Int\| a + b`、`\|\| 42` |
| `Task<T>` | 结构化并发任务句柄（独立 OS 线程 / 子 VM 执行） | `task.spawn(\|\| ...)` 返回；通过 `.join()` 等待结果 |
| `Channel<T>` | 线程安全无界 FIFO 消息通道 | `Channel::new()`；支持跨线程 `.send` / `.recv` / `.try_recv` / `.close` |
| `Future<T>` | 异步计算句柄（由 `async fn` 或 `async_io.*`/`tcp.*_async` 返回） | `fut.await`（`vitro fmt` 规范形式）或 `await fut`、`.is_ready()`、`async_io.block_on(fut)` |
| `Bytes` | 不可变 CoW 二进制字节缓冲区（底层 `Arc<Vec<u8>>`） | `Bytes::new()`、`Bytes::from_string(s)`、`Bytes::from_list(xs)`、`Bytes::from_hex(h)` |
| `ByteBuf` | 可变线性字节构建器（底层 `Arc<Mutex<Vec<u8>>>`） | `ByteBuf::new()`、`ByteBuf::with_capacity(cap)`、`.write_bytes(b)`、`.freeze()` |
| `CancelToken` | 树状父子传播协作取消令牌 | `CancelToken::new()`、`.child()`、`.cancel()`、`.is_cancelled()` |
| `AtomicInt` | 线程安全 64 位原子整数 | `AtomicInt::new(v)`、`.load()`、`.store(v)`、`.fetch_add(d)`、`.compare_exchange(exp, new)` |
| `RwCell<T>` | 读写锁保护的线程安全状态单元 | `RwCell::new(v)`、`.read()`、`.write(v)`、`.update(f)` |
| `dyn Trait` | 堆分配对象安全 Trait 对象（`Arc<dyn Trait + Send + Sync>`），支持异构集合动态分发 | `let shapes: List<dyn Shape> = [rect, circle]`（注意：`dyn Trait` 要求 Trait 不含关联类型，且方法参数与返回值不含 `Self`，否则报 `E2003`） |

> [!NOTE]
> `List<T>` 与 `Map<K, V>` 在语言层面保持严格的**值语义**——在虚拟机和原生 Rust 后端均通过 `Arc::make_mut` 实现写时复制（CoW）。赋值快照（如 `let snapshot = xs`）后继续 `xs = xs.push(v)` 不会污染 `snapshot`，同时避免了全量深拷贝的开销。

---

## 2. 纯内建函数与类型方法（0 副作用）

以下函数与方法均属于纯计算原语，调用时**无需声明任何 `effects [...]`**。

### 2.1 全局纯函数

| 函数签名 | 说明 |
| --- | --- |
| `assert(cond: Bool, msg: String) -> Unit` | 运行时断言（失败时在测试/模糊测试或执行中报错并附带 `msg`） |
| `to_string(x) -> String` | 将 `Int`、`Float`、`Bool` 或 `String` 转为字符串（其他类型报 `E2003`） |
| `min(a: Int, b: Int) -> Int` | 返回两个整数中的较小值 |
| `max(a: Int, b: Int) -> Int` | 返回两个整数中的较大值 |
| `parse_int(s: String) -> Result<Int, String>` | 自动去除首尾空白并解析十进制整数；失败返回 `Err(...)` |

### 2.2 `String` 方法

| 方法签名 | 说明 |
| --- | --- |
| `s + other -> String` | 字符串拼接 |
| `s.len() -> Int` | 返回字符串长度 |
| `s.contains(sub: String) -> Bool` | 判断是否包含子串 `sub` |
| `s.starts_with(prefix: String) -> Bool` | 判断是否以 `prefix` 开头 |
| `s.trim() -> String` | 去除首尾空白字符 |
| `s.to_upper() -> String` | 转为大写 |
| `s.to_lower() -> String` | 转为小写 |
| `s.split(sep: String) -> List<String>` | 按分隔符切分为字符串列表 |
| `s.replace(from: String, to: String) -> String` | 替换全部匹配的子串 |

### 2.3 `List<T>` 方法

| 方法/操作签名 | 说明 |
| --- | --- |
| `xs[i] -> T` | 下标访问元素 |
| `xs.len() -> Int` | 返回列表元素个数 |
| `xs.is_empty() -> Bool` | 判断列表是否为空 |
| `xs.get(i: Int) -> Option<T>` | 安全下标读取，越界返回 `None` |
| `xs.push(v: T) -> List<T>` | 追加元素并返回新列表（CoW 值语义，需写 `xs = xs.push(v)`） |
| `xs.map(f: Fn(T) -> U) -> List<U>` | 映射每个元素并生成新列表（支持高阶函数副作用穿透检查） |
| `xs.filter(pred: Fn(T) -> Bool) -> List<T>` | 过滤保留满足谓词的元素 |
| `xs.fold(init: A, f: Fn(A, T) -> A) -> A` | 从初始值 `init` 开始左折叠归约 |
| `xs.join(sep: String) -> String` | 仅限 `List<String>` 调用，用分隔符拼接字符串（非字符串列表报 `E2003`） |

### 2.4 `Map<K, V>` 方法

| 方法/操作签名 | 说明 |
| --- | --- |
| `Map::new() -> Map<K, V>` | 创建空字典（建议标注类型如 `let m: Map<String, Int> = Map::new()`） |
| `m[k] -> Option<V>` | 按键索引查找（返回 `Option<V>`） |
| `m.get(k: K) -> Option<V>` | 按键读取，不存在返回 `None` |
| `m.set(k: K, v: V) -> Map<K, V>` | 写入/覆盖键值并返回新字典（CoW 值语义，需写 `m = m.set(k, v)`） |
| `m.remove(k: K) -> Map<K, V>` | 移除键并返回新字典 |
| `m.contains_key(k: K) -> Bool` | 判断键是否存在 |
| `m.len() -> Int` | 返回键值对数量 |

### 2.5 `Task<T>`、`Channel<T>` 与 `Future<T>` 句柄方法

这些句柄方法直接操作并发/异步对象本身，不直接引入新的外部能力声明（等待与生成它们的 `task.spawn` / `async_io.*` 才需要对应 `effects`；注意 `.await` / `await` 语法必须在 `async fn` 或 `test` 块中使用）：

| 句柄与方法签名 | 说明 |
| --- | --- |
| `t.join() -> Result<T, String>` | 阻塞等待 `Task<T>` 完成；若子任务 panic 返回 `Err`，重复调用返回 `"task already joined"` 错误 |
| `Channel::new() -> Channel<T>` | 构造线程安全的无界 FIFO 消息通道 |
| `ch.send(val: T) -> Result<Unit, String>` | 发送值并唤醒等待接收方；通道已关闭时返回 `Err(...)` |
| `ch.recv() -> Option<T>` | 阻塞接收，直到收到消息或通道关闭且队列排空后返回 `None` |
| `ch.recv_timeout(timeout_ms: Int) -> Option<T>` | 带毫秒超时的阻塞接收，超时或排空关闭返回 `None` |
| `ch.try_recv() -> Option<T>` | 非阻塞尝试读取一条消息，当前无消息返回 `None` |
| `ch.close() -> Unit` | 关闭通道并唤醒全部阻塞在 `recv()` 上的消费者 |
| `fut.is_ready() -> Bool` | 查询 `Future<T>` 是否已就绪 |
| `fut.await -> T`（或 `await fut`） | 在 `async fn` / `test` 中挂起当前协程等待 `Future<T>` 完成 |

### 2.6 `Bytes`、`ByteBuf` 与并发同步句柄方法

| 句柄与方法签名 | 说明 |
| --- | --- |
| `Bytes::new()` / `from_string(s)` / `from_list(xs)` / `from_hex(h) -> Result<Bytes, String>` | 构造不可变 CoW 字节切片 |
| `b.len()` / `.is_empty()` / `.get(i)` / `.slice(s, e)` / `.concat(other)` / `.push(byte)` / `.to_string()` / `.to_hex()` / `.to_list()` / `.starts_with(p)` / `.find(needle)` | 纯值语义字节切片、拼接与转换 |
| `ByteBuf::new()` / `with_capacity(cap: Int)` | 构造可变零拷贝帧构建器 |
| `buf.write_bytes(b)` / `.write_string(s)` / `.write_u8(v)` / `.write_u32_be(v)` / `.len()` / `.clear()` / `.freeze() -> Bytes` | 原地追加写入并冻结导出不可变 `Bytes` |
| `CancelToken::new()` / `.cancel()` / `.is_cancelled()` / `.child()` | 树状传播的取消令牌（父级取消自动级联至所有子孙节点） |
| `AtomicInt::new(v)` / `.load()` / `.store(v)` / `.fetch_add(d)` / `.compare_exchange(exp, new)` | 线程安全原子整数操作 |
| `RwCell::new(v)` / `.read()` / `.write(v)` / `.update(f: Fn(T) -> T) -> T` | 读写锁保护共享状态；`.update` 持有写锁期间原子更新 |

---

## 3. 标准能力（Standard Capabilities）

标准能力无需手动编写 `capability` 声明即可直接使用，且均支持通过 `mock <cap> { ... }` 在 `test` 中确定性覆写和 `--trace-dir` 录制回放。除纯计算能力 `json` 与 `hash` 外，调用任意有副作用的方法都必须在所属函数的 `effects [...]` 中显式声明对应权限（漏写报 `E2001`，并附带 `vitro edit add-effect` 自动修复建议）。

### 3.1 基础 I/O、时钟、文件、日志与进程环境

| 能力 | 方法签名 | 所需 `effects` | 说明 |
| --- | --- | --- | --- |
| `io` | `io.println(msg: String) -> Unit` | `io.write` | 向标准输出打印一行（沙箱测试/轨迹中自动捕获至 `stdout`） |
| `sys_clock` | `sys_clock.now_ms() -> Int` | `clock.now` | 获取当前系统毫秒时间戳 |
| `fs` | `fs.read_text(path: String) -> Result<String, String>` | `fs.read` | 读取 UTF-8 文本文件 |
| `fs` | `fs.exists(path: String) -> Bool` | `fs.read` | 判断路径是否存在 |
| `fs` | `fs.write_text(path: String, content: String) -> Result<Unit, String>` | `fs.write` | 写入或覆盖文本文件 |
| `log` | `log.info(event: String, detail: String) -> Unit` | `log.write` | 记录结构化 INFO 日志 |
| `log` | `log.warn(event: String, detail: String) -> Unit` | `log.write` | 记录结构化 WARN 日志 |
| `env` | `env.args() -> List<String>` | `env.read` | 获取进程命令行参数（支持 `vitro run -- <args...>` 传参） |
| `env` | `env.get(key: String) -> Option<String>` | `env.read` | 读取指定环境变量 |

### 3.2 结构化 JSON、位运算、协议、压缩、正则、时间与密码学（纯能力）

`json`、`hash`、`bits`、`proto`、`compress`、`regex`、`time` 以及 `crypto` 的确定性密码学原语属于**纯能力（Pure Capabilities）**，调用时无需在 `effects [...]` 中声明副作用（仅 `crypto.random_bytes` 需声明 `effects [sys.random]`）：

| 能力 | 方法签名 | 所需 `effects` | 说明 |
| --- | --- | --- | --- |
| `json` | `json.encode(val: T) -> String` | 无 | 将任意 `struct`、`enum`、`List`、`Map` 或基础类型序列化为紧凑 JSON |
| `json` | `json.encode_pretty(val: T) -> String` | 无 | 序列化为带缩进的美化 JSON 字符串 |
| `json` | `json.decode::<T>(raw: String) -> Result<T, String>` | 无 | 使用 Turbofish `::<T>` 反序列化为强类型结构体/枚举/集合 |
| `json` | `json.parse_object(raw: String) -> Result<Map<String, String>, String>` | 无 | 解析扁平 JSON 对象为字符串字典 |
| `json` | `json.parse_list(raw: String) -> Result<List<String>, String>` | 无 | 解析 JSON 数组元素列表 |
| `json` | `json.get_str(raw: String, key: String) -> Option<String>` | 无 | 读取 JSON 对象顶层字符串字段 |
| `json` | `json.get_int(raw: String, key: String) -> Option<Int>` | 无 | 读取顶层整数字段 |
| `json` | `json.get_bool(raw: String, key: String) -> Option<Bool>` | 无 | 读取顶层布尔字段 |
| `json` | `json.get_float(raw: String, key: String) -> Option<Float>` | 无 | 读取顶层浮点字段 |
| `json` | `json.get_path(raw: String, path: String) -> Option<String>` | 无 | 按路径表达式读取嵌套 JSON 字段值 |
| `json` | `json.stringify_str(s: String) -> String` / `json.stringify_int(n: Int) -> String` | 无 | 底层 JSON 字符串/整数转义辅助 |
| `json` | `json.pair(k: String, v: String) -> String` / `json.object(pairs: List<String>) -> String` | 无 | 底层键值对与对象拼装辅助 |
| `hash` | `hash.sha256(input: String) -> String` | 无 | 纯 `std` FIPS 180-4 算法计算 64 位小写十六进制 SHA-256 摘要 |
| `bits` | `bits.{and, or, xor, not, shl, shr}` / `u32_be(b, off)` / `put_u32_be(n)` | 无 | 整数位运算与大端 `u32` 编解码 |
| `crypto` | `hmac_sha256` / `hmac_sha256_hex` / `constant_time_eq` / `base64_encode` / `base64_decode` / `base64url_encode` / `base64url_decode` / `jwt_sign_hs256` / `jwt_verify_hs256` / `aead_encrypt` / `aead_decrypt` | 无 | HMAC-SHA256、恒定时间比对、Base64/URL、HS256 JWT 与 RFC 8439 ChaCha20-Poly1305 AEAD（支持 `mock crypto`） |
| `crypto` | `crypto.random_bytes(len: Int) -> Result<Bytes, String>` | `sys.random` | 读取 `/dev/urandom` 生成密码学安全随机字节 |
| `proto` | `encode_varint` / `decode_varint` / `encode_field_varint` / `encode_field_bytes` / `encode_field_string` / `decode_fields` / `grpc_frame` / `grpc_unframe` / `ws_encode_frame` / `ws_decode_frame` | 无 | Protobuf v3 编解码、gRPC 长度前缀帧与 RFC 6455 WebSocket 帧编解码 |
| `compress` | `compress.lz4_compress(data)` / `lz4_decompress(data, max_size)` / `crc32(data)` | 无 | 纯 `std` LZ4 块压缩/解压缩与 IEEE 802.3 CRC32 |
| `regex` | `regex.{is_match, find, find_all, replace_all}` | 无 | 线性时间 Thompson NFA 正则匹配与替换（无回溯 ReDoS） |
| `time` | `time.{format_rfc3339, parse_rfc3339, add_ms, diff_ms}` | 无 | UTC RFC 3339 时间戳格式化/解析与毫秒运算 |

### 3.3 同步 HTTP / HTTPS 客户端与并发服务端（`http`）

`http` 能力在类型检查器中统一归属 `net.http` 副作用，客户端同时支持 `http://`（纯 `std` `TcpStream`）与 `https://`（系统 `curl` 桥接）：

| 方法签名 | 所需 `effects` | 说明 |
| --- | --- | --- |
| `http.get(url: String) -> Result<String, String>` | `net.http` | 发起同步 GET 请求，返回响应正文 |
| `http.post(url: String, body: String, content_type: String) -> Result<String, String>` | `net.http` | 发起同步 POST 请求，显式传入请求体与 `Content-Type` |
| `http.request(method: String, url: String, headers: Map<String, String>, body: String) -> Result<Map<String, String>, String>` | `net.http` | 发起通用 HTTP/HTTPS 请求，返回包含 `"status"` 与 `"body"` 键的字典 |
| `http.respond_once(port: Int, status: Int, body: String) -> Result<String, String>` | `net.http` | 在 `127.0.0.1:<port>` 监听并响应单个请求（返回请求信息） |
| `http.serve(port: Int, max_requests: Int, handler: Fn(String, String) -> String) -> Result<Int, String>` | `net.http` | 绑定 `127.0.0.1:<port>` 并接收最多 `max_requests` 个请求，为每条连接派生独立 OS 线程执行 `handler(method, path)`，返回实际服务的请求数 |

### 3.4 结构化多线程并发（`task`）

| 方法签名 | 所需 `effects` | 说明 |
| --- | --- | --- |
| `task.sleep_ms(ms: Int) -> Unit` | `clock.sleep` | 阻塞休眠指定毫秒数 |
| `task.spawn(f: Fn() -> T) -> Task<T>` | `task.spawn` | 在独立 OS 线程（VM 下为独立子 VM 线程）启动任务并返回 `Task<T>` |
| `task.parallel_map(items: List<T>, f: Fn(T) -> R) -> List<R>` | `task.spawn` | 按硬件并发度并行映射列表元素，**严格保持原始输入顺序**返回结果 |

### 3.5 异步反应堆与非阻塞 I/O（`async_io`）

`async_io` 基于单后台定时器反应堆与非阻塞 `TcpStream` 状态机实现，所有方法在类型检查器中统一声明 `effects [async.io]`：

| 方法签名 | 所需 `effects` | 说明 |
| --- | --- | --- |
| `async_io.sleep_ms(ms: Int) -> Future<Unit>` | `async.io` | 异步定时器休眠（不阻塞其他并行 Future） |
| `async_io.yield_now() -> Future<Unit>` | `async.io` | 让出当前异步任务执行权 |
| `async_io.read_text(path: String) -> Future<Result<String, String>>` | `async.io` | 异步读取文本文件 |
| `async_io.write_text(path: String, content: String) -> Future<Result<Unit, String>>` | `async.io` | 异步写入文本文件 |
| `async_io.http_get(url: String) -> Future<Result<String, String>>` | `async.io` | 非阻塞发起 HTTP/HTTPS GET 请求 |
| `async_io.http_post(url: String, body: String, content_type: String) -> Future<Result<String, String>>` | `async.io` | 非阻塞发起 HTTP/HTTPS POST 请求 |
| `async_io.http_request(method: String, url: String, headers: Map<String, String>, body: String) -> Future<Result<Map<String, String>, String>>` | `async.io` | 异步通用 HTTP/HTTPS 请求，返回含 `"status"` 与 `"body"` 的字典 |
| `async_io.http_serve(port: Int, max_requests: Int, handler: Fn(String, String) -> String) -> Future<Result<Int, String>>` | `async.io` | 在反应堆事件循环中异步并发处理最多 `max_requests` 个 HTTP 请求 |
| `async_io.join_all(futures: List<Future<T>>) -> Future<List<T>>` | `async.io` | 并发等待全部 `Future` 完成，按原顺序返回结果列表 |
| `async_io.race(futures: List<Future<T>>) -> Future<Result<T, String>>` | `async.io` | 竞速等待首个完成的 `Future` 并返回其结果 |
| `async_io.with_timeout(fut: Future<T>, timeout_ms: Int) -> Future<Result<T, String>>` | `async.io` | 限时等待 `Future`，超时返回 `Err` |
| `async_io.select_index(futs: List<Future<T>>) -> Future<Int>` | `async.io` | 多路 `Future` 就绪索引选择（基于 `on_ready` 监听立即唤醒） |
| `async_io.block_on(future: Future<T>) -> T` | `async.io` | 同步阻塞桥梁：在普通同步函数中驱动并等待 `Future<T>` 完成 |

> [!TIP]
> 在 `test` 中编写 `mock async_io { ... }` 或 `mock tcp` 中的 `async fn`（如 `accept_async`/`read_async`/`write_async`）时，请记住 `async fn` 语法本身已经把返回值包装为 `Future<...>`，因此 Mock 方法签名的返回类型应写为内部类型（例如 `async fn sleep_ms(_ms: Int) -> Unit { () }` 或 `async fn accept_async(lid: Int) -> Result<Int, String> { ... }`），而不是再套一层 `Future<...>`。

### 3.6 底层网络、TLS、可观测性、系统信号与 FFI（`tcp` / `tls` / `otel` / `sys` / `ffi`）

| 能力 | 方法签名 | 所需 `effects` | 说明 |
| --- | --- | --- | --- |
| `tcp` | `tcp.{listen, local_addr, accept, connect, read, write, close, listen_unix, connect_unix}` | `net.tcp` | 阻塞/超时 TCP 与 Unix 域套接字（支持 `mock tcp`） |
| `tcp` | `tcp.{accept_async(lid), read_async(cid, max), write_async(cid, data)}` | `net.tcp, async.io` | 基于 OS `kqueue`/`epoll` 反应堆与有界 M:N 工作池的非阻塞异步 TCP（支持 `mock tcp`） |
| `tls` | `tls.{connect, connect_mtls, read, write, close}` | `net.tcp` | TLS 与 mTLS 客户端接口（`openssl s_client` 桥接，支持 `mock tls`） |
| `otel` | `otel.{span_start, span_end, metric_inc, metric_gauge, export_json}` | `obs.trace` | OpenTelemetry 追踪跨度与指标收集器（支持 `mock otel`） |
| `sys` | `sys.pid() -> Int` / `sys.{install_signal_trap, signal_triggered}` | `sys.info` / `sys.signal` | 进程 ID 与 POSIX 信号捕获（支持 `mock sys`） |
| `ffi` | `ffi.{call_c, call_c_bytes, exec_plugin}` | `ffi.unsafe` | POSIX `dlopen`/`dlsym`/`dlclose` 与带超时子进程插件执行（支持 `mock ffi`） |

### 3.7 关系型数据库：SQLite 与 PostgreSQL（`sqlite` / `pg`）

`sqlite`（通过本地 `sqlite3` CLI `-json` 桥接，支持 `":memory:"` 内存库与磁盘库）与 `pg`（纯 `std` `TcpStream` 实现 PostgreSQL Wire Protocol v3.0，支持 `trust` / `password` / `md5` 认证）共享统一的强类型参数化接口：

| 能力 | 方法签名 | 所需 `effects` | 说明 |
| --- | --- | --- | --- |
| `sqlite` | `sqlite.query(db_path: String, sql: String) -> Result<List<Map<String, String>>, String>` | `db.read` | 执行只读查询并返回行字典列表 |
| `sqlite` | `sqlite.query_params(db_path: String, sql: String, params: List<String>) -> Result<List<Map<String, String>>, String>` | `db.read` | 使用 `?` 占位符安全绑定参数执行查询 |
| `sqlite` | `sqlite.exec(db_path: String, sql: String) -> Result<Int, String>` | `db.write` | 执行建表或变更 SQL，返回受影响行数 |
| `sqlite` | `sqlite.exec_params(db_path: String, sql: String, params: List<String>) -> Result<Int, String>` | `db.write` | 使用 `?` 占位符参数化执行写操作 |
| `pg` | `pg.query(conn_url: String, sql: String) -> Result<List<Map<String, String>>, String>` | `db.read` | 使用 Simple Query 协议执行查询（`conn_url` 如 `"postgres://user:pass@host:5432/db"`） |
| `pg` | `pg.query_params(conn_url: String, sql: String, params: List<String>) -> Result<List<Map<String, String>>, String>` | `db.read` | 自动将 `?` 占位符转为 `$1`、`$2` 并通过 Extended Query（Parse/Bind/Execute）安全发送 |
| `pg` | `pg.exec(conn_url: String, sql: String) -> Result<Int, String>` | `db.write` | 执行 DDL/DML 并返回受影响行数 |
| `pg` | `pg.exec_params(conn_url: String, sql: String, params: List<String>) -> Result<Int, String>` | `db.write` | 通过 Extended Query 协议参数化执行写操作 |

---

## 4. 延伸阅读

- [第 4 章：泛型、Trait 接口与闭包管道](../cookbook/04-generics-traits-and-closures.md)
- [第 8 章：多文件工程、包管理与数据 I/O（JSON/HTTPS/SQLite/PG）](../cookbook/08-modules-packages-and-data-io.md)
- [第 9 章：结构化并发、同步原语与异步反应堆](../cookbook/09-concurrency-and-async-reactor.md)
- [第 10 章：云原生系统标准库与互操作（Bytes/Crypto/TLS/Proto/OTel/FFI）](../cookbook/10-systems-stdlib-and-interop.md)
- [第 12 章：双后端构建、DAP 调试、审计剖析与 Agent 工作流](../cookbook/12-toolchain-debug-and-agent-workflow.md)
- [第 13 章：综合系统服务实战（`task_hub`、`mini_redis`、`k8s_reconciler` 与 `cloud_gateway`）](../cookbook/13-capstone-systems-services.md)
