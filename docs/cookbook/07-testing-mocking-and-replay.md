# 第 7 章：*In Vitro* 沙箱：Mock、测试与轨迹回放

Vitro 名字中的 *In Vitro*（体外实验）指的是：**外部依赖不该是测试的阻碍，而应是被隔离在玻璃器皿内、完全可控且可录制回放的确定性过程**。本章介绍 Vitro 内建的 `mock` 覆写机制、`test` 沙箱、JSON 轨迹（Trace）录制以及 `vitro replay` 离线回放与偏移检测。

---

## 7.1 `mock` 机制：模块级与测试内联覆写

在 Vitro 中，无论是自定义 `capability`（如 `db`、`kv`、`wal`），还是标准内建能力（如 `sys_clock`、`fs`、`http`、`env`、`task`），都可以被 `mock` 块无缝接管：

```text
mock sys_clock {
  fn now_ms() -> Int {
    1700000000000
  }
}
```

### 解析与优先级规则

1. **静态签名一致性校验**：`vitro check` 会检查 `mock <cap>` 的目标能力是否存在（不存在报 `E1001`），以及每个 Mock 方法的参数个数、参数类型、返回类型是否与能力声明完全兼容（不兼容报 `E2003`）。
2. **动态覆盖顺序**：
   - 模块顶层的 `mock` 会接管该模块内（以及多文件项目中对应能力的）调用；同能力若有多个模块级 `mock`，**后声明者生效**；
   - 在 `test "..." { ... }` 块内部编写的内联 `mock` 语句，会在该测试作用域内**优先覆盖**模块级 `mock`（同样遵守后声明覆盖前者）。
3. **测试隔离与 AOT 剥离**：`vitro build` 生成原生二进制时会自动忽略所有 `test` 与 `mock` 声明，因此测试桩绝对不会意外混入生产可执行文件。

---

## 7.2 `test` 块与 Trace 轨迹录制

在 `test "名称" { ... }` 块中：
- 免除 `effects [...]` 声明限制，可直接调用任何带副作用函数与能力；
- 配合 `assert(cond, msg)` 验证预期结果；
- 若调用了未 Mock 的外部能力（或内建真实能力），VM 会忠实记录每一次能力调用事件。

### `TraceDocument` 结构（`schema_version: "0.1"`）

当你运行 `vitro test --trace-dir traces/ <path>`，或某个测试用例执行失败时，VM 会生成一份标准的 `TraceDocument` JSON：

- 记录目标文件、模块名、测试名称（`target_kind` 为 `"test"` 或 `"fn"`）、入参、返回结果/错误、捕获的 `stdout` 与 `logs`；
- 在 `events` 数组中按顺序记录每次外部能力调用的 `seq`、能力名 `capability`、方法名 `method`、参数列表 `args` 与返回值 `result`。

---

## 7.3 `vitro replay`：离线确定性回放与偏移检测

有了 `trace.json` 之后，即使你删除了测试时用到的真实文件、断开了网络，或者当前系统时间早已改变，仍然可以执行离线回放：

```bash
vitro replay traces/trace_my_test.json
vitro replay --source updated.vt traces/trace_my_test.json
```

### 回放引擎如何工作？

在 Replay 模式下，VM **完全不调用**真实文件系统、时钟、网络或环境变量，而是严格按序消费 `trace.json` 里的 `events`：

1. 每当代码执行到能力调用 `cap.method(args...)` 时，回放器取出下一条录制事件；
2. 比对能力名、方法名与参数列表是否与录制时完全一致；若一致，直接注入当时录制的 `result`；
3. 如果代码重构后多调了一次能力、少调了一次能力、或者传参发生变化，回放器立即终止并报告 **`TraceMismatch`**（`matched: false` 及精确 `mismatch_reason`）！

这为 AI Agent 修改线上 Bug 提供了黄金闭环：**先把线上或失败测试的 `trace.json` 拿来做基线回放复现，修复代码后再用 `--source` 回放验证预期行为变化**。

---

## 7.4 完整可运行示例：可重放的限流器测试

```vitro
module cookbook::ch07_sandbox_replay

struct QuotaCheck {
  allowed: Bool,
  remaining: Int,
  checked_at: Int,
}

capability quota_store {
  fn get_used(client: String) -> Int effects [quota.read]
  fn inc_used(client: String) -> Int effects [quota.write]
}

fn check_and_consume(client: String, max_quota: Int) -> QuotaCheck
  effects [clock.now, quota.read, quota.write, log.write]
  requires max_quota >= 1
  ensures |res| res.remaining >= 0
{
  let ts = sys_clock.now_ms()
  let used = quota_store.get_used(client)
  if used >= max_quota {
    log.warn("quota.denied", client)
    return QuotaCheck {
      allowed: false,
      remaining: 0,
      checked_at: ts,
    }
  }
  let next_used = quota_store.inc_used(client)
  let left = max(0, max_quota - next_used)
  log.info("quota.allowed", client)
  QuotaCheck {
    allowed: true,
    remaining: left,
    checked_at: ts,
  }
}

mock sys_clock {
  fn now_ms() -> Int {
    1700000001000
  }
}

mock quota_store {
  fn get_used(client: String) -> Int {
    if client == "vip" {
      1
    } else {
      5
    }
  }
  fn inc_used(client: String) -> Int {
    if client == "vip" {
      2
    } else {
      6
    }
  }
}

test "ch07 module mock and inline mock override" {
  let r1 = check_and_consume("vip", 5)
  assert(r1.allowed && r1.remaining == 3, "vip has 3 remaining")
  assert(r1.checked_at == 1700000001000, "uses module mock clock")

  mock sys_clock {
    fn now_ms() -> Int {
      2000000000000
    }
  }
  mock quota_store {
    fn get_used(client: String) -> Int {
      5
    }
    fn inc_used(client: String) -> Int {
      6
    }
  }

  let r2 = check_and_consume("vip", 5)
  assert(!r2.allowed && r2.remaining == 0, "inline mock denies when used == max")
  assert(r2.checked_at == 2000000000000, "inline mock overrides clock")
}
```

---

## 小结与练习

- **核心要点**：`mock` 在静态期检查签名兼容，在运行时按“模块级 → 测试内联”层级覆盖；`--trace-dir` 录制结构化 `TraceDocument`；`vitro replay` 在零外部 I/O 下精确复现并检测行为偏移（`TraceMismatch`）。
- **动手练习**：将上面的示例保存为 `ch07_demo.vt`，运行 `vitro test --trace-dir /tmp/vt_traces ch07_demo.vt`，查看 `/tmp/vt_traces/` 下生成的 JSON 轨迹文件，并运行 `vitro replay` 验证 `matched: true` 与 `events_replayed`。
