# 第 6 章：精化类型、前后置契约与属性模糊测试

在多数编程语言中，业务约束（例如“转账金额必须大于 0 且不超过 1 亿元”、“账号 ID 长度必须恰好为 16 个字符”、“分页大小必须在 1 到 100 之间”）往往散落在注释或分散的 `if` 校验里，既容易漏写，也难以被静态查询或自动测试工具利用。Vitro 把**精化类型（Refinement Types）与函数契约（`requires` / `ensures`）**提升为语言一等公民，并内置了确定性 **`SplitMix64` 属性模糊测试**。

---

## 6.1 精化类型别名（Refinement Type Aliases）

使用 `type Name = BaseType(constraint)` 可以为任意基础类型附加上下界或谓词约束：

```text
type Money = Int(1..=1_000_000_00)
type Timestamp = Int(0..)
type NonNeg = Int(value >= 0)
type AccountId = String(len == 16)
type NonEmptyTags = List<String>(len >= 1)
```

### 约束表达式支持哪些变量与语法？

1. **区间约束**：直接写 `Range` 表达式，例如 `Int(1..=100)`、`Int(0..)`（`>= 0`）、`Int(..100)`（`< 100`）。
2. **谓词布尔表达式**：
   - 使用 `value`、`it` 或 `self` 指代当前待检验的值自身（例如 `Int(value >= 0 && value % 2 == 0)`）；
   - 当底层类型为 `String`、`List<T>` 或 `Map<K, V>` 时，内置绑定 `len` 表示其长度（例如 `String(len >= 1 && len <= 64)`）。
3. **检查时机**：在 VM（`vitro run` / `vitro test`）与原生 AOT 可执行文件（`vitro build`）中，每次函数调用的**参数入口**与**返回值出口**都会自动执行精化校验，包含嵌套在结构体字段、枚举变体、`Option<T>`、`Result<T, E>` 与集合中的精化类型。一旦违反，运行时立即中止并报 `RefinementViolation`。

---

## 6.2 `requires` 与 `ensures` 契约

除了附加在类型上的不变量，函数签名还支持声明跨参数的关系前置条件（`requires`）与返回值后置条件（`ensures`）。

> **语法顺序规则**：函数头部子句必须严格按 **`effects [...]` → `requires ...` → `ensures ...`** 的顺序书写（完整格式：`[pub] [async] fn name<T: Bound>(params) -> Ret effects [...] requires <cond> ensures |r| <cond> { ... }`）。把 `requires`/`ensures` 写在 `effects [...]` 之前会触发语法错误 `E0001`。

- **`requires <BoolExpr>`**：所有函数参数均在作用域内；可写多个 `requires` 子句，在函数入口按声明顺序逐条校验。
- **`ensures |res| <BoolExpr>`**（也支持无绑定表达式）：将函数返回值绑定到闭包参数 `res`。无论函数通过**尾表达式**、显式 **`return`** 还是 **`?` 早退**返回，在 VM 与 `--backend native` 原生二进制中都会强制检验全部 `ensures` 子句！

```text
fn safe_divide(a: Int, b: Int) -> Int
  effects [log.write]
  requires b != 0
  ensures |res| res * b + (a % b) == a
{
  log.info("math.div", to_string(a) + "/" + to_string(b))
  a / b
}
```

> 使用 `vitro query --json <file.vt>` 时，每个函数条目都会报告 `contracts` 数量，AI Agent 可以一眼识别核心不变量。

---

## 6.3 确定性 `SplitMix64` 属性模糊测试

当你运行 `vitro test` 时，测试引擎不仅执行所有显式编写的 `test "..." { ... }` 用例，还会**自动筛选并模糊测试**满足以下条件的同步非泛型函数（自动跳过 `async fn` 与带 `<T>` 类型参数的泛型函数）：

1. 函数签名至少包含一条 `requires`、`ensures` 或精化类型参数（含结构体/枚举嵌套精化字段）；
2. 函数体内部仅调用纯函数/纯能力（如 `json`、`hash`、`bits`）、输出记录（`io`、`log`），或者所调用的带副作用能力已被 `mock` 完整覆写。

### 模糊测试如何工作？

- 引擎使用固定基种子（`0x5649_5452_4F5F_564D`）与函数名 FNV-1a 哈希（及模块索引）初始化确定性 **`SplitMix64`** 伪随机数生成器（完全可复现，不依赖系统随机熵）；
- 从 `requires` 与精化约束中提取边界整数提示（如 `0`、`1`、`-1`、区间端点 `±1`），尝试生成满足精化类型与全部 `requires` 前置条件的参数组合；
- 默认对每个符合条件的函数自动执行 **24 轮**（`DEFAULT_FUZZ_ITERATIONS = 24`）调用，并验证函数不会触发契约违约或未捕获运行时异常；
- 如果发现反例，立即在测试报告中输出 `counterexample`（例如 `from = "...", to = "..."`）并保存完整 `TraceDocument` JSON，供 `vitro replay` 离线单步复现！

---

## 6.4 完整可运行示例：费率计算与余额扣减契约

```vitro
module cookbook::ch06_contracts

type RateBps = Int(0..=10000)

type PositiveAmount = Int(1..=1_000_000)

type CurrencyCode = String(len == 3)

struct Quote {
  currency: CurrencyCode,
  gross: PositiveAmount,
  fee: Int,
  net: Int,
}

fn calc_fee(amount: PositiveAmount, bps: RateBps) -> Int
  ensures |fee| fee >= 0 && fee <= amount
{
  (amount * bps) / 10000
}

fn build_quote(currency: CurrencyCode, gross: PositiveAmount, bps: RateBps) -> Quote
  ensures |q| q.fee >= 0 && q.net >= 0 && q.fee + q.net == q.gross
{
  let fee = calc_fee(gross, bps)
  let net = gross - fee
  Quote {
    currency: currency,
    gross: gross,
    fee: fee,
    net: net,
  }
}

fn transfer_between(src_balance: Int, dst_balance: Int, amount: PositiveAmount) -> Int
  requires src_balance >= amount
  requires dst_balance >= 0
  ensures |new_total| new_total == src_balance + dst_balance
{
  let next_src = src_balance - amount
  let next_dst = dst_balance + amount
  next_src + next_dst
}

fn main() -> Unit effects [io.write] {
  let q = build_quote("USD", 10000, 250)
  let total = transfer_between(5000, 1200, 800)
  io.println(
    q.currency + " gross=" + to_string(q.gross) + " fee=" + to_string(q.fee) + " net=" + to_string(q.net) + " total=" + to_string(total),
  )
}

test "ch06 refinement and contract validation" {
  let q = build_quote("CNY", 2500, 100)
  assert(q.fee == 25, "1% fee of 2500 is 25")
  assert(q.net == 2475, "net is 2475")
  assert(transfer_between(1000, 500, 400) == 1500, "conservation of balance")
}
```

在运行 `vitro test` 检查上面文件时，除了你手写的 `test "ch06 refinement and contract validation"` 之外，测试引擎还会自动生成 `contract_fuzz::calc_fee`、`contract_fuzz::build_quote` 与 `contract_fuzz::transfer_between` 三个 24 轮属性模糊测试任务！

---

## 小结与练习

- **核心要点**：精化类型别名在边界自动拦截非法数据；`effects [...] requires ... ensures ...` 保持严格子句顺序并在出入口校验不变量；`vitro test` 通过确定性 `SplitMix64` 自动对符合条件的同步非泛型契约函数执行 24 轮属性模糊测试。
- **动手练习**：尝试在 `calc_fee` 中故意把 `/ 10000` 改成 `/ 100`（这会在 `bps > 100` 时使 `fee > amount`），运行 `vitro test` 观察 `SplitMix64` 如何自动抓出反例！验证完毕后再改回 `/ 10000`。
- **导航**：上一章：[第 5 章：显式副作用、能力边界与特权审计](./05-effects-and-capabilities.md) · 下一章：[第 7 章：*In Vitro* 沙箱：Mock、测试与轨迹回放](./07-testing-mocking-and-replay.md)
