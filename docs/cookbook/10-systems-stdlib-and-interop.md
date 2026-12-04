# 第 10 章：云原生系统标准库与外部互操作

构建边缘网关、存储引擎或服务网格代理时，往往需要直接处理二进制协议帧、加密认证、TLS/mTLS 传输、Protobuf/gRPC/WebSocket 报文、压缩校验、线性正则、OpenTelemetry 观测、持久化落盘以及受控的 C FFI 边界。在传统生态中，这些能力通常散落于十几个第三方库；而在 **Vitro 0.0.1** 中，它们全部作为**纯 Rust `std` 零外部依赖**的一等原语内置于语言与标准能力中，且每一项有副作用的能力都严格受 `effects [...]` 与 `mock` 沙箱管控。

---

## 10.1 二进制缓冲与位 Framing：`Bytes`、`ByteBuf` 与 `bits`

### 1. 不可变 CoW 切片 `Bytes` vs 可变构建器 `ByteBuf`

- **`Bytes`（不可变写时复制，`Arc<Vec<u8>>`）**：适合跨线程传递、协议解析切片与零拷贝快照。常用构造与方法：
  - 构造：`Bytes::new()`、`Bytes::from_string(s)`、`Bytes::from_list(xs: List<Int>)`、`Bytes::from_hex(h) -> Result<Bytes, String>`
  - 方法：`.len()`、`.is_empty()`、`.get(i) -> Option<Int>`、`.slice(start, end) -> Bytes`、`.concat(other) -> Bytes`、`.push(b) -> Bytes`、`.to_string() -> Result<String, String>`、`.to_hex()`、`.to_list()`、`.starts_with(prefix)`、`.find(needle) -> Option<Int>`
- **`ByteBuf`（可变线性构建器，`Arc<Mutex<Vec<u8>>>`）**：适合在拼装多段二进制协议头与载荷时避免多次中间分配：
  - 构造：`ByteBuf::new()`、`ByteBuf::with_capacity(cap)`
  - 方法：`.write_bytes(b)`、`.write_string(s)`、`.write_u8(v)`、`.write_u32_be(v)`、`.len()`、`.clear()`、`.freeze() -> Bytes`
- **`bits`（0 副作用纯位运算与大端 `u32` 工具）**：
  - `bits.{and(a, b), or(a, b), xor(a, b), not(a), shl(a, n), shr(a, n)}`
  - `bits.u32_be(b: Bytes, offset: Int) -> Result<Int, String>` 与 `bits.put_u32_be(n: Int) -> Bytes`

下面这个完整可验证模块展示了如何用 `ByteBuf`、`bits` 与 `Bytes` 编解码一个带魔数、版本位标志和长度头的二进制帧：

```vitro
module cookbook::ch10_bytes_bits

struct BinaryFrame {
  version: Int,
  flags: Int,
  payload: Bytes,
}

fn encode_frame(version: Int, flags: Int, payload: Bytes) -> Bytes
  requires version >= 0 && version <= 15
  requires flags >= 0 && flags <= 15
{
  let ver_flags = bits.or(bits.shl(version, 4), bits.and(flags, 15))
  let buf = ByteBuf::with_capacity(10 + payload.len())
  buf.write_string("VT01")
  buf.write_u8(ver_flags)
  buf.write_u32_be(payload.len())
  buf.write_bytes(payload)
  let out = buf.freeze()
  buf.clear()
  out
}

fn decode_frame(raw: Bytes) -> Result<BinaryFrame, String> {
  if raw.len() < 9 {
    return Err("frame too short")
  }
  if !raw.starts_with(Bytes::from_string("VT01")) {
    return Err("invalid magic")
  }
  let vf = match raw.get(4) {
    Some(v) => v,
    None => 0,
  }
  let version = bits.shr(vf, 4)
  let flags = bits.and(vf, 15)
  let payload_len = bits.u32_be(raw, 5)?
  if 9 + payload_len > raw.len() {
    return Err("truncated payload")
  }
  Ok(BinaryFrame {
    version: version,
    flags: flags,
    payload: raw.slice(9, 9 + payload_len),
  })
}

test "ByteBuf, bits, and Bytes framing round-trip" {
  let body = Bytes::from_string("hello-frame")
  let packed = encode_frame(2, 5, body)
  let dec = match decode_frame(packed) {
    Ok(f) => f,
    Err(e) => {
      assert(false, "decode failed: " + e)
      BinaryFrame { version: 0, flags: 0, payload: Bytes::new() }
    },
  }
  assert(dec.version == 2 && dec.flags == 5, "packed nibble version & flags")
  assert(dec.payload == body, "payload intact")
  assert(bits.u32_be(bits.put_u32_be(305419896), 0) == Ok(305419896), "put_u32_be/u32_be roundtrip")
}
```

---

## 10.2 密码学原语与传输安全：`crypto` 与 `tls`

### 1. `crypto` 密码学套件

`crypto` 中的确定性算法均为 **0 副作用纯能力**（但同时支持在 `test` 中通过 `mock crypto` 覆写）；只有读取操作系统熵源 `/dev/urandom` 的 `crypto.random_bytes(len)` 需要声明 **`effects [sys.random]`**：

| 方法签名 | 所需 `effects` | 说明 |
| --- | --- | --- |
| `crypto.hmac_sha256(key: Bytes, data: Bytes) -> Bytes` / `hmac_sha256_hex(...) -> String` | 无 | HMAC-SHA256 消息认证码 |
| `crypto.constant_time_eq(a: Bytes, b: Bytes) -> Bool` | 无 | 恒定时间字节比较，防止时序侧信道攻击 |
| `crypto.base64_encode(b)` / `base64_decode(s)` / `base64url_encode(b)` / `base64url_decode(s)` | 无 | 标准 Base64 与无填充 Base64URL 编解码 |
| `crypto.jwt_sign_hs256(payload_json: String, secret: String) -> Result<String, String>` | 无 | 签发 HS256 JWT |
| `crypto.jwt_verify_hs256(token: String, secret: String) -> Result<String, String>` | 无 | 校验 HS256 签名并返回载荷 JSON 字符串 |
| `crypto.aead_encrypt(key32: Bytes, nonce12: Bytes, aad: Bytes, plaintext: Bytes) -> Result<Bytes, String>` | 无 | RFC 8439 ChaCha20-Poly1305 AEAD 加密（输出 `ciphertext \|\| tag16`） |
| `crypto.aead_decrypt(key32: Bytes, nonce12: Bytes, aad: Bytes, ciphertext: Bytes) -> Result<Bytes, String>` | 无 | 验证 AAD 与 16 字节 Poly1305 标签后解密 |
| `crypto.random_bytes(len: Int) -> Result<Bytes, String>` | `sys.random` | 读取 `/dev/urandom` 生成密码学安全随机字节 |

### 2. TLS 与双向认证 mTLS（`tls`）

`tls` 能力统一声明 **`effects [net.tcp]`**（基于纯 `std` 与系统 `openssl s_client` 桥接，不可用时显式报错），并在测试沙箱中完整支持 `mock tls`：

- `tls.connect(host: String, port: Int, ca_cert_path: String) -> Result<Int, String>`
- `tls.connect_mtls(host: String, port: Int, ca_cert: String, client_cert: String, client_key: String) -> Result<Int, String>`
- `tls.read(conn_id: Int, max_bytes: Int) -> Result<Bytes, String>`
- `tls.write(conn_id: Int, data: Bytes) -> Result<Int, String>`
- `tls.close(conn_id: Int) -> Result<Unit, String>`

```vitro
module cookbook::ch10_crypto_and_tls

fn seal_and_send_mtls(
  host: String,
  port: Int,
  key32: Bytes,
  nonce12: Bytes,
  secret_msg: String,
  jwt_secret: String,
) -> Result<Bytes, String>
  effects [net.tcp]
{
  let token = crypto.jwt_sign_hs256("{\"sub\":\"edge-node-1\"}", jwt_secret)?
  let aad = Bytes::from_string(token)
  let sealed = crypto.aead_encrypt(key32, nonce12, aad, Bytes::from_string(secret_msg))?
  let cid = tls.connect_mtls(host, port, "/etc/ssl/ca.pem", "/etc/ssl/cli.crt", "/etc/ssl/cli.key")?
  let _ = tls.write(cid, sealed)?
  let reply = tls.read(cid, 4096)?
  let _ = tls.close(cid)?
  Ok(reply)
}

test "AEAD + HMAC + JWT + Base64URL and mock tls mTLS verify offline" {
  let key = crypto.hmac_sha256(Bytes::from_string("root"), Bytes::from_string("kdf"))
  let nonce = Bytes::from_list([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12])
  let aad = Bytes::from_string("tenant-a")
  let plain = Bytes::from_string("sensitive-payload")
  let sealed = match crypto.aead_encrypt(key, nonce, aad, plain) {
    Ok(c) => c,
    Err(_) => Bytes::new(),
  }
  assert(crypto.aead_decrypt(key, nonce, aad, sealed) == Ok(plain), "ChaCha20-Poly1305 AEAD roundtrip")
  let wrong_aad = match crypto.aead_decrypt(key, nonce, Bytes::from_string("tenant-b"), sealed) {
    Ok(_) => false,
    Err(_) => true,
  }
  assert(wrong_aad, "AEAD rejects mismatched AAD")

  let mac_a = crypto.hmac_sha256(key, plain)
  let mac_b = crypto.hmac_sha256(key, plain)
  assert(crypto.constant_time_eq(mac_a, mac_b), "constant_time_eq matches identical MACs")

  let b64u = crypto.base64url_encode(Bytes::from_string("vitro-jwt"))
  assert(crypto.base64url_decode(b64u) == Ok(Bytes::from_string("vitro-jwt")), "base64url roundtrip")

  let tok = match crypto.jwt_sign_hs256("{\"role\":\"admin\"}", "s3cr3t") {
    Ok(t) => t,
    Err(_) => "",
  }
  let verified_claims = match crypto.jwt_verify_hs256(tok, "s3cr3t") {
    Ok(c) => c,
    Err(_) => "",
  }
  assert(verified_claims.contains("\"role\":\"admin\""), "HS256 JWT verifies claims")

  mock tls {
    fn connect_mtls(
      host: String,
      port: Int,
      ca_cert: String,
      client_cert: String,
      client_key: String,
    ) -> Result<Int, String> {
      assert(host == "mtls.internal" && port == 8443, "mTLS endpoint")
      Ok(9001)
    }
    fn write(conn_id: Int, data: Bytes) -> Result<Int, String> {
      assert(conn_id == 9001 && data.len() > 16, "AEAD ciphertext + 16B tag sent")
      Ok(data.len())
    }
    fn read(conn_id: Int, max_bytes: Int) -> Result<Bytes, String> {
      Ok(Bytes::from_string("ACK"))
    }
    fn close(conn_id: Int) -> Result<Unit, String> {
      Ok(())
    }
  }

  let res = seal_and_send_mtls("mtls.internal", 8443, key, nonce, "telemetry", "s3cr3t")
  assert(res == Ok(Bytes::from_string("ACK")), "mock mTLS client exchange ok")
}
```

---

## 10.3 线协议、压缩、线性正则与 RFC 3339 时间（`proto` / `compress` / `regex` / `time`）

以下四组能力全部为**纯函数（0 副作用）**，纯 `std` 实现，可直接嵌入纯业务逻辑或后端中间件管道：

| 能力 | 核心方法签名 | 说明 |
| --- | --- | --- |
| `proto` | `encode_varint` / `decode_varint(b, offset) -> Result<List<Int>, String>` | Protobuf v3 Base-128 变长整数（`decode_varint` 返回 `[value, next_offset]`） |
| `proto` | `encode_field_varint(n, v)` / `encode_field_bytes(n, b)` / `encode_field_string(n, s)` / `decode_fields(b) -> Result<Map<String, List<Bytes>>, String>` | Protobuf v3 字段编码与未知模式通用字段解析（按字段号字符串键返回列表） |
| `proto` | `grpc_frame(payload)` / `grpc_unframe(frame)` / `ws_encode_frame(opcode, payload, masked)` / `ws_decode_frame(frame)` | gRPC 5 字节长度前缀帧与 RFC 6455 WebSocket 帧（`ws_decode_frame` 返回 `"fin"`/`"opcode"`/`"payload_hex"`/`"payload_text"`/`"consumed"`） |
| `compress` | `lz4_compress(data)` / `lz4_decompress(data, max_size)` / `crc32(data) -> Int` | 纯 `std` LZ4 块压缩/解压（带解压上限防炸弹）与 IEEE 802.3 CRC32 |
| `regex` | `is_match(pat, text)` / `find(pat, text)` / `find_all(pat, text)` / `replace_all(pat, text, repl)` | 线性时间 Thompson NFA 引擎，免疫灾难性回溯 ReDoS（支持 `.`、`\d`/`\w`/`\s`、字符类、`\|`、`*`/`+`/`?`、`()`、`^`/`$`） |
| `time` | `format_rfc3339(epoch_ms)` / `parse_rfc3339(s)` / `add_ms(ms, delta)` / `diff_ms(a, b)` | UTC RFC 3339 时间戳格式化/解析与毫秒算术 |

```vitro
module cookbook::ch10_wire_compress_regex_time

test "proto, grpc/ws framing, lz4+crc32, Thompson regex, and RFC 3339 time" {
  // 1. Protobuf v3 fields + gRPC framing
  let pb = proto.encode_field_string(1, "/v1/events").concat(proto.encode_field_varint(2, 200))
  let grpc_pkt = proto.grpc_frame(pb)
  let unframed = match proto.grpc_unframe(grpc_pkt) {
    Ok(b) => b,
    Err(_) => Bytes::new(),
  }
  let fields = match proto.decode_fields(unframed) {
    Ok(m) => m,
    Err(_) => Map::new(),
  }
  let f1 = match fields["1"] {
    Some(xs) => xs[0].to_string(),
    None => Err("missing field 1"),
  }
  assert(f1 == Ok("/v1/events"), "Protobuf field 1 decoded from gRPC frame")

  // 2. WebSocket frame round-trip
  let ws_wire = proto.ws_encode_frame(1, Bytes::from_string("pong"), true)
  let ws_map = match proto.ws_decode_frame(ws_wire) {
    Ok(m) => m,
    Err(_) => Map::new(),
  }
  assert(ws_map["opcode"] == Some("1") && ws_map["payload_text"] == Some("pong"), "WebSocket frame decoded")

  // 3. LZ4 + CRC32
  let repetitive = Bytes::from_string("region=us-east,service=edge,region=us-east,service=edge,region=us-east")
  let compressed = compress.lz4_compress(repetitive)
  let checksum = compress.crc32(compressed)
  assert(checksum != 0, "CRC32 computed")
  assert(compress.lz4_decompress(compressed, 4096) == Ok(repetitive), "LZ4 round-trip")

  // 4. Linear-time Thompson NFA regex & RFC 3339 time
  assert(regex.is_match("^/v[0-9]+/events/[a-z-]+$", "/v2/events/edge-sync") == Ok(true), "regex route match")
  assert(regex.replace_all("secret=[A-Za-z0-9]+", "url?secret=abc123&ok=1", "secret=[MASK]") == Ok("url?secret=[MASK]&ok=1"), "regex redaction")

  let ts = 1733241600250
  let iso = time.format_rfc3339(ts)
  assert(time.parse_rfc3339(iso) == Ok(ts), "RFC 3339 format/parse roundtrip")
  assert(time.diff_ms(time.add_ms(ts, 5000), ts) == 5000, "time arithmetic")
}
```

---

## 10.4 可观测性、持久化二进制存储与信号捕获（`otel` / 二进制 `fs` / `sys`）

1. **`otel`（`effects [obs.trace]`）**：轻量级 OpenTelemetry 追踪跨度与指标收集器，支持在测试中用 `mock otel` 检验埋点：
   - `otel.span_start(name: String, attrs: Map<String, String>) -> Int`
   - `otel.span_end(span_id: Int, status: String) -> Unit`
   - `otel.metric_inc(name: String, delta: Int, labels: Map<String, String>) -> Unit`
   - `otel.metric_gauge(name: String, value: Float, labels: Map<String, String>) -> Unit`
   - `otel.export_json() -> String`
2. **持久化二进制 `fs`**：
   - 读取（`effects [fs.read]`）：`fs.read_bytes(path) -> Result<Bytes, String>`、`fs.read_range(path, offset, len) -> Result<Bytes, String>`；
   - 写入与刷盘（`effects [fs.write]`）：`fs.write_bytes(path, data)`、`fs.append_bytes(path, data)`（底层执行 `sync_data`）、`fs.sync(path)`（执行 `File::sync_all` 确保持久化落盘）。
3. **进程信息与 POSIX 信号捕获（`sys`）**：
   - `sys.pid() -> Int`（`effects [sys.info]`）
   - `sys.install_signal_trap(name: String) -> Result<Unit, String>` 与 `sys.signal_triggered(name: String) -> Bool`（`effects [sys.signal]`，支持 `"SIGINT"`、`"SIGTERM"`、`"SIGHUP"`、`"SIGUSR1"`、`"SIGUSR2"`）。

```vitro
module cookbook::ch10_otel_fs_sys

fn checkpoint_wal(wal_path: String, record: Bytes) -> Result<Int, String>
  effects [fs.write, obs.trace, sys.info, sys.signal]
{
  let pid = sys.pid()
  let labels: Map<String, String> = Map::new().set("pid", to_string(pid))
  let span = otel.span_start("wal.append", labels)
  if sys.signal_triggered("SIGTERM") {
    otel.span_end(span, "CANCELLED")
    return Err("shutting down on SIGTERM")
  }
  fs.append_bytes(wal_path, record)?
  fs.sync(wal_path)?
  otel.metric_inc("wal.records_written", 1, labels)
  otel.metric_gauge("wal.last_record_bytes", 16.0, labels)
  otel.span_end(span, "OK")
  Ok(record.len())
}

test "mock otel, binary fs, and sys verify durable WAL checkpoint offline" {
  mock sys {
    fn pid() -> Int {
      4242
    }
    fn signal_triggered(name: String) -> Bool {
      false
    }
  }
  mock fs {
    fn append_bytes(path: String, data: Bytes) -> Result<Unit, String> {
      assert(path == "/var/lib/app.wal" && data.len() == 4, "append wal bytes")
      Ok(())
    }
    fn sync(path: String) -> Result<Unit, String> {
      Ok(())
    }
    fn read_range(path: String, offset: Int, len: Int) -> Result<Bytes, String> {
      Ok(Bytes::from_string("WAL1"))
    }
  }
  mock otel {
    fn span_start(name: String, attrs: Map<String, String>) -> Int {
      assert(attrs["pid"] == Some("4242"), "pid attached to span")
      1
    }
    fn span_end(span_id: Int, status: String) -> Unit {
      assert(status == "OK", "span finished OK")
    }
    fn metric_inc(name: String, delta: Int, labels: Map<String, String>) -> Unit {
      ()
    }
    fn metric_gauge(name: String, value: Float, labels: Map<String, String>) -> Unit {
      ()
    }
    fn export_json() -> String {
      "{\"spans\":[{\"name\":\"wal.append\"}]}"
    }
  }

  assert(checkpoint_wal("/var/lib/app.wal", Bytes::from_string("WAL1")) == Ok(4), "WAL append+sync ok")
  assert(fs.read_range("/var/lib/app.wal", 0, 4) == Ok(Bytes::from_string("WAL1")), "mock read_range ok")
  assert(otel.export_json().contains("wal.append"), "mock otel export_json ok")
}
```

---

## 10.5 显式不安全边界：`ffi`（`effects [ffi.unsafe]`）

当工程确实需要复用现有 C/C++ 动态库或运行独立语言编写的二进制插件时，Vitro 通过 **`ffi` 能力与强制的 `effects [ffi.unsafe]` 权限标记**将其严格隔离在可审计边界内——只要团队在 CI 中运行 `vitro audit --json`，就能立刻追踪到全工程里每一个直接或间接调用了 `ffi.unsafe` 的函数。

| 方法签名 | 所需 `effects` | 底层契约与 ABI 约定 |
| --- | --- | --- |
| `ffi.call_c(lib_path: String, symbol: String, args: List<Int>) -> Result<Int, String>` | `ffi.unsafe` | POSIX `dlopen`/`dlsym`/`dlclose`，支持 `0..=4` 个 64 位整型参数（`extern "C" fn(...) -> i64`） |
| `ffi.call_c_bytes(lib_path: String, symbol: String, input: Bytes, out_cap: Int) -> Result<Bytes, String>` | `ffi.unsafe` | 字节缓冲区 ABI：`extern "C" fn(*const u8, usize, *mut u8, usize) -> isize`（返回写入长度或负错误码） |
| `ffi.exec_plugin(binary: String, stdin_bytes: Bytes, timeout_ms: Int) -> Result<Bytes, String>` | `ffi.unsafe` | 拉起子进程写入 `stdin` 并带毫秒级超时读取 `stdout`（超时或非零退出码返回 `Err`） |

下面演示 C ABI 封装与沙箱子进程插件调用，并通过 `mock ffi` 在测试中彻底隔离本地动态库依赖：

```vitro
module cookbook::ch10_ffi_interop

fn invoke_native_hash_c(lib: String, seed: Int) -> Result<Int, String>
  effects [ffi.unsafe]
{
  ffi.call_c(lib, "fast_mix64", [seed, 42])
}

fn transform_via_c_bytes(lib: String, payload: Bytes) -> Result<Bytes, String>
  effects [ffi.unsafe]
{
  ffi.call_c_bytes(lib, "codec_transform", payload, 4096)
}

fn run_external_validator(bin_path: String, doc: Bytes) -> Result<String, String>
  effects [ffi.unsafe]
{
  let out = ffi.exec_plugin(bin_path, doc, 500)?
  out.to_string()
}

test "mock ffi verifies C ABI and subprocess plugin boundaries deterministically" {
  mock ffi {
    fn call_c(lib_path: String, symbol: String, args: List<Int>) -> Result<Int, String> {
      assert(lib_path.contains(".dylib") || lib_path.contains(".so"), "shared lib path")
      assert(symbol == "fast_mix64" && args.len() == 2, "symbol and 2 i64 args")
      Ok(args[0] + args[1])
    }
    fn call_c_bytes(lib_path: String, symbol: String, input: Bytes, out_cap: Int) -> Result<Bytes, String> {
      assert(out_cap >= input.len(), "sufficient out_cap")
      Ok(input.concat(Bytes::from_string(":ok")))
    }
    fn exec_plugin(binary: String, stdin_bytes: Bytes, timeout_ms: Int) -> Result<Bytes, String> {
      assert(timeout_ms == 500, "bounded plugin timeout")
      Ok(Bytes::from_string("valid:" + to_string(stdin_bytes.len())))
    }
  }

  assert(invoke_native_hash_c("/opt/lib/libmix.so", 100) == Ok(142), "mock ffi.call_c ok")
  assert(transform_via_c_bytes("/opt/lib/libcodec.so", Bytes::from_string("raw")) == Ok(Bytes::from_string("raw:ok")), "mock ffi.call_c_bytes ok")
  assert(run_external_validator("/usr/local/bin/schema-check", Bytes::from_string("{}")) == Ok("valid:2"), "mock ffi.exec_plugin ok")
}
```

---

## 小结与练习

- **核心要点**：`Bytes`/`ByteBuf`/`bits` 为协议解析与构造提供了 CoW 值语义与零拷贝构建能力；`crypto`/`tls`/`proto`/`compress`/`regex`/`time` 全部纯 `std` 内置；`otel`、`fs`（二进制+`sync`）、`sys` 与 `ffi` 则把观测、持久化、信号处理与不安全互操作全部纳入显式 `effects [...]` 和 `mock` 沙箱边界内。
- **动手练习**：结合 `ByteBuf`、`compress.lz4_compress`、`compress.crc32` 与 `crypto.hmac_sha256` 设计一个带 4 字节 CRC32 和 32 字节 HMAC 校验的二进制快照格式，编写对应的 `test` 校验篡改任意一个字节时能准确返回 `Err(...)`，并运行 `vitro audit` 确认纯编码路径不含任何特权副作用。

---

- **上一章**：[第 9 章：结构化并发、同步原语与异步反应堆](./09-concurrency-and-async-reactor.md)
- **下一章**：[第 11 章：后端语言深度横评与实测基准报告](./11-backend-benchmark-comparison.md)
