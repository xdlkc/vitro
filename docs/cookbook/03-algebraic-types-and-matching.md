# 第 3 章：代数数据类型、模式匹配与可恢复错误

现实世界的后端业务充满了“要么成功返回订单，要么返回余额不足、权限失效或网络超时”这样的状态分支。如果语言允许 `null` 随处穿透、或允许调用方忽略错误码，漏洞就会在分支遗漏处滋生。Vitro 用**结构体（`struct`）、枚举（`enum`）、穷尽 `match` 与 `Option<T>` / `Result<T, E>`** 从语言层根除这类缺陷。

---

## 3.1 `struct`：聚合产品类型

结构体用于把多个具名字段组合为单一的值类型：

- 定义语法：`struct Name { field1: Type1, field2: Type2 }`；
- 构造语法：`Name { field1: val1, field2: val2 }`（所有字段必须显式提供，不支持隐式默认值或遗漏字段）；
- 访问字段：`order.amount`；
- 跨模块导出：在多文件工程中需要加上 `pub struct` 才能被其他模块引用。

---

## 3.2 `enum`：三种变体形式

Vitro 的枚举（和类型 / Tagged Union）支持三种变体在同一枚举内自由混用：

1. **单元变体（Unit）**：不携带附加数据，如 `Pending`。
2. **元组变体（Tuple）**：按位置携带一个或多个值，如 `Failed(String)`、`Range(Int, Int)`。
3. **结构体变体（Struct）**：携带具名字段，语义清晰且自解释，如 `Rejected { code: Int, reason: String }`。

在表达式中构造或匹配自定义枚举变体时，需使用 `EnumName::Variant` 限定路径；而内建的 `Some(v)`、`None`、`Ok(v)`、`Err(e)` 可以直接使用短名称。

---

## 3.3 穷尽 `match` 与 `E2002`

`match` 是 Vitro 最重要的控制流与解构工具：

```text
match outcome {
  RouteOutcome::Served { cost, .. } => cost,
  RouteOutcome::Skipped(_) => 0,
  // 若漏掉 RouteOutcome::Rejected，编译器立即报错 E2002！
}
```

### 为什么 `E2002` 是 AI Agent 的好朋友？

当业务演进需要给枚举新增一个变体（例如给 `OrderState` 增加 `Refunded`）时，静态检查器会立刻扫描全模块甚至整个工程中的所有 `match`，对每一处未覆盖新变体的匹配点精确报错 **`E2002`**，并列出缺失的变体名称。

模式匹配支持的写法包括：
- **通配符与绑定**：`_` 忽略值，`x` 绑定值；
- **字面量模式**：匹配 `Int`、`Bool`、`String` 字面量；
- **嵌套变体解构**：如 `Ok(Some(user))`、`Err(AuthErr::Expired)`；
- **结构体变体局部匹配**：`Variant { code, .. }` 仅提取关心的字段，用 `..` 忽略其余字段，也支持字段重命名 `Variant { code: status_code }`。

---

## 3.4 `Option<T>`、`Result<T, E>` 与 `?` 传播

Vitro 没有 `null`、`nil` 或 `undefined`，也没有隐式异常抛出机制：

- **`Option<T>`（`Some(T)` / `None`）**：表示“值可能不存在”，常见于 `List.get(i)`、`Map.get(k)`、`m[k]`、`env.get(k)`、`json.get_str(...)`。
- **`Result<T, E>`（`Ok(T)` / `Err(E)`）**：表示“操作可能以明确错误 `E` 失败”，常见于 `parse_int`、`fs.read_text`、`json.parse_object`、`http.get`。

### 错误传播运算符 `?`

在返回 `Result<T, E>` 的函数内部，如果某个表达式返回 `Result<U, E>`，可以在其末尾加上 `?`：
- 如果是 `Ok(v)`，自动解包得到 `v` 并继续向下执行；
- 如果是 `Err(e)`，立即从当前函数返回 `Err(e)`（在进入函数尾前同样会检查 `ensures` 契约！）。

同理，在返回 `Option<T>` 的函数内部，也可以对 `Option<U>` 表达式使用 `?`：遇到 `None` 时立即早退返回 `None`。

> 如果在返回普通类型（如 `Int`）的函数内误用 `?`，或者两个 `Result` 的错误类型 `E` 不兼容，检查器会报错 **`E2003`**。当函数同时携带返回类型、副作用与契约时，头部子句顺序必须严格写作 `-> Result<T, E> effects [...] requires ... ensures ...`（详见第 6 章）。

---

## 3.5 完整可运行示例：订单解析与状态流转

```vitro
module cookbook::ch03_adt

struct OrderInput {
  order_id: String,
  cents_text: String,
  vip: Bool,
}

enum OrderError {
  EmptyOrderId,
  InvalidAmount(String),
  TooSmall { min_cents: Int, actual_cents: Int },
}

enum OrderDecision {
  Approved { order_id: String, final_cents: Int },
  ManualReview(String),
}

fn parse_positive_cents(raw: String) -> Result<Int, OrderError> {
  let cents = match parse_int(raw) {
    Ok(n) => n,
    Err(reason) => { return Err(OrderError::InvalidAmount(reason)) },
  }
  if cents < 100 {
    return Err(OrderError::TooSmall {
      min_cents: 100,
      actual_cents: cents,
    })
  }
  Ok(cents)
}

fn process_order(input: OrderInput) -> Result<OrderDecision, OrderError> {
  let clean_id = input.order_id.trim()
  if clean_id.len() == 0 {
    return Err(OrderError::EmptyOrderId)
  }
  let cents = parse_positive_cents(input.cents_text)?
  let discounted = if input.vip { cents * 9 / 10 } else { cents }
  if discounted >= 100000 {
    return Ok(OrderDecision::ManualReview(clean_id))
  }
  Ok(OrderDecision::Approved {
    order_id: clean_id,
    final_cents: discounted,
  })
}

fn format_error(err: OrderError) -> String {
  match err {
    OrderError::EmptyOrderId => "empty order id",
    OrderError::InvalidAmount(msg) => "invalid amount: " + msg,
    OrderError::TooSmall { min_cents, actual_cents } => {
      "amount " + to_string(actual_cents) + " < min " + to_string(min_cents)
    },
  }
}

fn main() -> Unit effects [io.write] {
  let req = OrderInput {
    order_id: " ORD-2026 ",
    cents_text: "2500",
    vip: true,
  }
  match process_order(req) {
    Ok(OrderDecision::Approved { order_id, final_cents }) => {
      io.println("approved " + order_id + ": " + to_string(final_cents))
    },
    Ok(OrderDecision::ManualReview(id)) => {
      io.println("review " + id)
    },
    Err(err) => {
      io.println("error: " + format_error(err))
    },
  }
}

test "ch03 adt matching and ? propagation" {
  let ok_res = process_order(OrderInput {
    order_id: "ord-1",
    cents_text: "1000",
    vip: true,
  })
  assert(
    ok_res == Ok(OrderDecision::Approved { order_id: "ord-1", final_cents: 900 }),
    "vip discount applied",
  )

  let small_res = process_order(OrderInput {
    order_id: "ord-2",
    cents_text: "50",
    vip: false,
  })
  match small_res {
    Err(OrderError::TooSmall { actual_cents, .. }) => {
      assert(actual_cents == 50, "captures actual_cents")
    },
    _ => assert(false, "expected TooSmall"),
  }
}
```

---

## 小结与练习

- **核心要点**：`struct` 聚合字段、`enum` 描述有限状态集合、`match` 强制穷尽性（`E2002`）、`Option` / `Result` + `?` 让每条异常路径显式出现在签名和分支中。
- **动手练习**：在上面的示例里给 `OrderError` 增加一个变体 `BlacklistedUser(String)`，然后运行 `vitro check`，观察编译器如何通过 `E2002` 精准定位需要同步更新的 `match` 分支。
- **导航**：上一章：[第 2 章：基础语法、值语义、CoW 与二进制原语](./02-syntax-and-types.md) · 下一章：[第 4 章：泛型、Trait 接口、关联类型与闭包](./04-generics-traits-and-closures.md)
