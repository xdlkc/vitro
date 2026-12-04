# 第 13 章：综合实战——多文件服务与系统级旗舰案例

在前十二章中，我们系统学习了 Vitro `0.0.1` 的核心语法、泛型与 Trait、显式副作用、契约模糊测试、*In Vitro* 沙箱回放、多文件包管理、结构化并发与异步反应堆、系统级标准库，以及双后端构建与 Agent 工程工作流。本章作为全书的综合压轴实战，分为 **Part A** 与 **Part B** 两部分：

- **Part A**：剖析仓库中经典的 4 模块后端服务工程 **[examples/task_hub](../../examples/task_hub/vitro.toml)**，展示分层建模、跨模块可见性、能力边界与完整工具链演练；
- **Part B**：深入拆解仓库中实际落地的三大系统级旗舰单文件服务——**[examples/mini_redis.vt](../../examples/mini_redis.vt)**、**[examples/k8s_reconciler.vt](../../examples/k8s_reconciler.vt)** 与 **[examples/cloud_gateway.vt](../../examples/cloud_gateway.vt)**，演示 Vitro 如何用零外部依赖纯 `std` 栈构建持久化协议引擎、控制面协调器与零信任加密网关。

---

## Part A：多文件后端工程 `examples/task_hub` 逐层剖析

### 13.1 工程结构与模块依赖 DAG

`examples/task_hub` 是一个集成了精化类型校验、泛型分页、JSON 解析、SHA-256 摘要计算、优先级过滤、审计能力边界与跨模块单元测试的任务中心服务：

```text
examples/task_hub/
├── vitro.toml        # 包清单：name = "task_hub", version = "0.0.1", entry = "src/main.vt"
└── src/
    ├── models.vt     # 领域模型层：精化类型、枚举、结构体与泛型分页容器 Page<T>
    ├── store.vt      # 存储与解析层：JSON 解析、SHA-256 摘要与 audit_sink 能力边界
    ├── service.vt    # 业务服务层：requires/ensures 契约、filter/map 闭包管道与审计编排
    └── main.vt       # 入口层：组装任务流水线、记录结构化日志并输出 JSON
```

模块依赖关系呈清晰的有向无环图（DAG），不会触发循环导入 `E1003`：

```mermaid
flowchart TD
  Main["main.vt (module main)"] --> Models["models.vt (module models)"]
  Main --> Service["service.vt (module service)"]
  Main --> Store["store.vt (module store)"]
  Service --> Models
  Service --> Store
  Store --> Models
```

### 13.2 清单与领域模型层（`vitro.toml` + `src/models.vt`）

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
- **精化类型防线**：`Title` 要求非空字符串，`Priority` 限定 `1..=5`，嵌在 `Task` 字段中并在跨模块构造与模糊测试中自动校验；
- **泛型分页容器**：`pub struct Page<T>` 与 `pub fn make_page<T>(...)` 将分页元数据与具体业务条目解耦；
- **穷尽标签转换**：`status_label` 通过穷尽 `match` 保证未来扩充 `TaskStatus` 时编译器通过 `E2002` 精确标出待补分支。

### 13.3 解析、哈希与能力边界层（`src/store.vt`）

[examples/task_hub/src/store.vt](../../examples/task_hub/src/store.vt) 通过具名导入引入模型，并把外部审计写成显式 `pub capability audit_sink`：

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
  let status = parse_status(json.get_str(raw, "status"))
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

权限与可见性隔离要点：
- `parse_status` 未加 `pub`，属于 `store` 私有辅助函数，外部模块尝试导入会触发 `E1004`；
- `parse_task` 仅使用纯能力 `json.parse_object`、`json.get_str`、`json.get_int` 与 `hash.sha256`，签名无需声明 `effects`，并通过 `?` 在 JSON 非法或字段越界时提前返回 `Err`；
- `record_audit` 显式声明 `effects [audit.write]`，单元测试中通过内联 `mock audit_sink` 完成零外部依赖验证。

### 13.4 业务编排与入口装配（`src/service.vt` + `src/main.vt`）

[examples/task_hub/src/service.vt](../../examples/task_hub/src/service.vt) 聚焦过滤、映射、分页与审计编排：
- `filter_priority(tasks: List<Task>, min_priority: Int) -> List<Task>`：通过 `requires min_priority >= 1 && min_priority <= 5` 保护阈值，并在体内用 `tasks.filter(|t| t.priority >= min_priority)` 筛选；
- `format_summaries(tasks: List<Task>) -> List<String>`：使用 `tasks.map(...)` 与 `status_label` 格式化输出；
- `paginate_priority(tasks, min_priority, page_num) -> Page<Task>`：同时声明 `requires` 与 `ensures |p| p.page == page_num && p.total >= 0`；
- `publish_priority_audit(tasks, min_priority) -> Int`：唯一声明 `effects [audit.write]` 的服务函数，触发 `record_audit`。

入口 [examples/task_hub/src/main.vt](../../examples/task_hub/src/main.vt) 串联起整个主干：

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
  let payload = json.object([json.pair("project", json.stringify_str("task_hub")), json.pair("total", json.stringify_int(page.total)), json.pair("page", json.stringify_int(page.page)), json.pair("items", json.stringify_str(summary_line))])
  log.info("task_hub.summary", payload)
  io.println(payload)
  Ok(())
}
```

### 13.5 `task_hub` 全链路 CLI 演练

```bash
# 1. 增量静态检查、依赖树与工程元数据
vitro check --cache examples/task_hub
vitro tree examples/task_hub
vitro metadata --json examples/task_hub

# 2. 格式检查、API 文档与影响面查询
vitro fmt --check examples/task_hub
vitro doc examples/task_hub
vitro query --impact examples/task_hub/src/models.vt Task

# 3. 跨模块单测 + 契约模糊测试（共 7 条：3 单测 + 4 属性测试）与轨迹录制
vitro test --trace-dir target/task_hub_traces examples/task_hub
vitro replay --source examples/task_hub target/task_hub_traces/trace_task_hub_main_and_mocked_priority_audit_succeed.json

# 4. VM 运行、Bundle 打包与原生 AOT（复用 libvitro_prelude.rlib）
vitro run examples/task_hub
vitro build examples/task_hub
vitro build --release --backend native examples/task_hub
```

---

## Part B：三大系统级旗舰服务深入解析

仓库的 `examples/` 目录下内置了三个面向基础设施、云原生控制面与零信任边缘网关的完整旗舰样例，均可通过 `vitro check`、`vitro audit`、`vitro test`（含 `SplitMix64` 属性模糊测试）与 `vitro build --backend native` 端到端验证。

```mermaid
flowchart LR
  S1["mini_redis.vt (RESP2 + 二进制 AOF + TCP + Signal)"] --> Core["共性架构: 代数状态 + 显式 effects + Atomic/RwCell/CancelToken"]
  S2["k8s_reconciler.vt (Controller + Channel + async_io + HTTP)"] --> Core
  S3["cloud_gateway.vt (ByteBuf + JWT/AEAD + Proto/LZ4 + async TCP + OTel)"] --> Core
```

---

### 13.6 案例一：`examples/mini_redis.vt` —— 持久化内存键值引擎

[examples/mini_redis.vt](../../examples/mini_redis.vt)（`module demo::mini_redis`）用 540 余行纯 Vitro 实现了一个支持 **RESP2 协议解析、TTL 惰性过期、二进制 AOF 持久化与回放、回环 TCP 服务及优雅退出**的 Mini Redis 服务器。

#### 1. 核心状态与并发模型

- **协议与命令 ADT**：`enum RespFrame`（`Simple`、`ErrFrame`、`Integer`、`Bulk(Option<String>)`）与 `enum RedisCmd`（`Ping`、`Set { key, val, ttl_ms }`、`Get`、`Del`、`Quit`）把所有线协议响应和合法命令建模为不可遗漏的穷尽枚举；
- **无锁统计 + 读写锁键值存储**：`struct RedisMetrics` 使用 4 个 `AtomicInt`（`hits`、`misses`、`writes`、`expirations`）原子计数；`struct MiniRedis` 通过 `RwCell<Map<String, KvEntry>>` 持有支持并发读取与安全更新的状态快照，配合 `CancelToken` 实现父子取消树传播。

#### 2. 零拷贝 `Bytes` 切片与二进制 AOF 帧编码

`parse_resp_args` 与 `read_crlf_line` 直接在不可变 CoW `Bytes` 上通过 `.slice()`、`.starts_with()`、`.find()` 解析 RESP2 批量数组；持久化层 `encode_aof_record` 与 `decode_aof_records` 使用 `bits` 模块进行大端序封包与校验：

```text
// Binary AOF record format (examples/mini_redis.vt):
//   [4B magic+flags: (0xA0F1_0000 | op)] [4B key_len] [4B val_len] [4B ttl_ms] [key bytes] [val bytes]
pub fn encode_aof_record(
  op: Int,
  key: String,
  val: String,
  ttl_ms: Int,
) -> Bytes
  requires op >= 1 && op <= 2
{
  let kb = Bytes::from_string(key)
  let vb = Bytes::from_string(val)
  let header_tag = bits.or(bits.shl(41201, 16), bits.and(op, 255))
  ...
  bits.put_u32_be(header_tag).concat(bits.put_u32_be(kb.len()))...
}
```

注意契约 `requires op >= 1 && op <= 2`：`vitro test` 会自动对 `encode_aof_record` 与 `encode_resp_command` 生成 24 轮满足前置条件的 `SplitMix64` 属性模糊测试用例。

#### 3. 副作用分层与离线 Mock 验证

- `apply_command` 仅声明 `effects [fs.write]`，在 `persist == true` 时执行 `fs.append_bytes` + `fs.sync`；
- `replay_aof` 声明 `effects [fs.read, fs.write]`，启动时以 `persist = false` 重建内存表；
- `serve_loop` 声明 `effects [net.tcp, fs.write, clock.now, sys.signal]`，在 `while` 循环中同时检查 `!db.cancel.is_cancelled()` 与 `!sys.signal_triggered("SIGTERM")`；
- `main` 通过 `sys.install_signal_trap("SIGTERM")`、`tcp.listen("127.0.0.1:0")` 与 `task.spawn` 启动回环客户端完成端到端闭环。
- **离线单元测试**：3 个显式 `test` 块覆盖纯协议 round-trip、真实回环 TCP + TTL + AOF 重载，以及 `mock tcp` + `mock fs` + `mock sys` 全离线模拟测试。

---

### 13.7 案例二：`examples/k8s_reconciler.vt` —— Kubernetes 风格 Pod 协调控制器

[examples/k8s_reconciler.vt](../../examples/k8s_reconciler.vt)（`module demo::k8s_reconciler`）演示了声明式控制面的经典范式：**纯函数调谐决策（带前后置契约）+ 多路异步事件监听 + 工作队列消费者 + 优雅停机**。

#### 1. 纯决策核 `plan_reconcile` 与双向契约

控制器将期望状态与观测状态之间的决策逻辑完全隔离为零副作用纯函数 `plan_reconcile`（返回 `ReconcileAction`：`NoOp`、`CreatePod`、`UpdateStatus`、`DeletePod`、`RequeueAfterMs`），并为其编写了与 `match` 结构同构的 `ensures` 后置契约：

```text
pub fn plan_reconcile(
  desired_replicas: Int,
  ready_replicas: Int,
  observed: PodPhase,
  deleting: Bool,
  pod_name: String,
) -> ReconcileAction
  requires desired_replicas >= 0
  requires ready_replicas >= 0
  ensures |act| match act {
    ReconcileAction::NoOp => !deleting && ready_replicas == desired_replicas,
    ReconcileAction::CreatePod(_) => !deleting && desired_replicas > ready_replicas,
    ReconcileAction::UpdateStatus { .. } => !deleting,
    ReconcileAction::DeletePod(_) => deleting,
    ReconcileAction::RequeueAfterMs { .. } => true,
  }
```

这使得静态模糊测试 `contract_fuzz::plan_reconcile` 能自动验证任意合法副本数与阶段组合下都不违反控制器不变量。

#### 2. `async_io` 多路复用与 `Channel` 工作队列协同

- **事件监视（`watch_apiserver_events`）**：使用 `async fn`（`effects [async.io]`）结合 `async_io.select_index([...]).await` 竞速多个事件源，并用 `async_io.with_timeout(..., 1000).await` 防止无限阻塞；
- **有界响应的工作队列（`reconcile_worker`）**：从 `Channel<String>` 中以 `queue.recv_timeout(25)` 消费 Pod 名称，定期唤醒以响应 `cancel.is_cancelled()`，然后调用 `fetch_pod_from_apiserver`（`http.get` + `json.parse_object`）与 `apply_action`（`http.post` + `ReconcileMetrics` 原子计数）；
- **内置测试 API Server**：`async fn main()` 使用 `alloc_ephemeral_port()` 分配临时端口，启动 `async_io.http_serve(port, 6, ...)` 响应 3 次 `GET` 与 3 次 `POST`，最后通过 `root_cancel.cancel()` 与 `queue.close()` 干净回收工作线程。
- **离线 Mock**：包含 `mock http` 驱动离线工作队列的单元测试（无需真实启动 HTTP 服务器）。

---

### 13.8 案例三：`examples/cloud_gateway.vt` —— 零信任云原生边缘网关

[examples/cloud_gateway.vt](../../examples/cloud_gateway.vt)（`module demo::cloud_gateway`）把 Vitro 的生产级系统标准库串联成一条完整的加密遥测接入管道。

#### 1. 安全、压缩与多协议打包流水线

在 `seal_gateway_frame` 与 `open_gateway_frame` 中，一条遥测报文依次穿过以下纯 `std` 原语：

1. **身份与策略鉴权**：`build_auth_headers` / `verify_auth_token` 使用 `crypto.jwt_sign_hs256` / `crypto.jwt_verify_hs256` 校验 HS256 JWT，并用 `validate_route`（线性时间 NFA `regex.is_match`）拦截非法路由，`redact_tokens`（`regex.replace_all`）脱敏日志；
2. **时戳与 Protobuf/LZ4 编码**：`time.format_rfc3339` / `parse_rfc3339` 处理标准时间戳，`proto.encode_field_string` / `encode_field_bytes` 组装 Protobuf 字段，随后经 `compress.lz4_compress` 压缩与 `compress.crc32` 计算校验和；
3. **AEAD 加密 + HMAC + `ByteBuf` 零拷贝拼帧**：使用 `crypto.aead_encrypt`（ChaCha20-Poly1305，携带 `route + "|" + tenant` AAD）与 `crypto.hmac_sha256`（验证时使用恒定时间比较 `crypto.constant_time_eq`），最后通过可变写入缓冲 `ByteBuf::with_capacity` 写入魔数 `"VGW1"`、长度、CRC32、12 字节 nonce、32 字节 MAC 与密文，`.freeze()` 冻结后外包 `proto.grpc_frame`。

#### 2. 异步网络、`otel` 可观测性与离线验证

```text
async fn run_gateway_server(
  lid: Int,
  cfg: GatewayConfig,
  token: String,
  route: String,
  cancel: CancelToken,
) -> Result<Int, String>
  effects [net.tcp, async.io, obs.trace]
{
  if cancel.is_cancelled() {
    return Ok(0)
  }
  let conn = tcp.accept_async(lid).await?
  let header_bytes = tcp.read_async(conn, 65536).await?
  let ack_ws = handle_wire_request(cfg, token, route, header_bytes)?
  let wrote = tcp.write_async(conn, ack_ws).await?
  let _ = tcp.close(conn)?
  Ok(wrote)
}
```

- `run_gateway_server` 与 `send_gateway_request` 组合 `effects [net.tcp, async.io]`（OS 原生 `kqueue`/`epoll`/`poll` 非阻塞 TCP），由 `main` 中的 `async_io.block_on(...)` 驱动；
- `handle_wire_request` 通过 `effects [obs.trace]` 上报 `otel.span_start`、`otel.metric_inc`、`otel.metric_gauge` 与 `otel.span_end`，最终通过 `proto.ws_encode_frame` 返回 WebSocket ACK；
- 4 项测试覆盖 **AEAD 尾字节篡改拦截**、`mock tcp` + `mock otel` 全异步离线服务端测试、`mock crypto` 覆写 JWT/HMAC，以及 `seal_gateway_frame` 的 24 轮 `SplitMix64` 契约模糊测试。

### 13.9 旗舰案例联合检查、审计与构建命令

```bash
# 1. 一键静检、安全审计与全部单测/模糊测试
vitro check --cache examples/mini_redis.vt examples/k8s_reconciler.vt examples/cloud_gateway.vt
vitro audit --json examples/mini_redis.vt
vitro test examples/mini_redis.vt examples/k8s_reconciler.vt examples/cloud_gateway.vt

# 2. 剖析与原生 AOT 编译（共享 libvitro_prelude.rlib 缓存）
vitro profile --json examples/cloud_gateway.vt
vitro build --release --backend native examples/cloud_gateway.vt -o /tmp/cloud_gateway
/tmp/cloud_gateway
```

---

## 全书总结

恭喜你读完全新编排的 **《Vitro 实战指南》（13 章）**！从基础语法与值语义起步，穿过代数类型、泛型 Trait、显式副作用、精化契约、*In Vitro* 沙箱回放、多文件包与数据 I/O、结构化并发与异步反应堆、系统级标准库、五语言基准实测、双后端调试与 Agent 工作流，到最终的 `task_hub`、`mini_redis`、`k8s_reconciler` 与 `cloud_gateway` 综合实战，你已经掌握了 **Vitro `0.0.1`** 从开发期毫秒级安全验证到生产级高性能原生部署的完整工程能力。

> 上一章：[第 12 章：双后端构建、调试剖析与 Agent 工作流](./12-toolchain-debug-and-agent-workflow.md) · 返回 [目录](./README.md) · 深入阅读 [Vitro 0.0.1 语言规范](../architecture/spec-v2.md)
