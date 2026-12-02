# 第 2 章：基础语法、值语义、控制流与集合

Vitro 的基础语法借鉴了 Rust 的清晰表达式风格，但在内存模型上做了刻意减法：**默认不可变值语义 + 显式局部可变性（`let mut`）**。你不需要在业务逻辑中声明生命周期 `'a` 或手动管理指针借用，从而把注意力集中到数据流转、控制流完整性以及类型安全上。

---

## 2.1 基础类型与变量绑定

Vitro 内建以下基础标量类型：

| 类型 | 说明 | 示例字面量 |
| --- | --- | --- |
| `Int` | 64 位有符号整数（`i64`），支持下划线分隔符 | `42`、`-7`、`1_000_000` |
| `Float` | 64 位双精度浮点数（`f64`） | `3.14`、`-0.5`、`1.0` |
| `Bool` | 布尔值 | `true`、`false` |
| `String` | UTF-8 字符串，支持 `\n`、`\r`、`\t`、`\\`、`\"` | `"hello\nvitro"` |
| `Unit` | 单元类型 `()`，函数省略 `->` 时的默认返回值 | `()` |
| `Range` | 整数区间，`a..b`（半开）或 `a..=b`（闭区间） | `0..5`、`1..=10` |

### 不可变绑定与 `let mut`

默认情况下，`let` 声明的变量不可重新赋值；只有显式使用 `let mut` 声明的局部绑定才允许修改。对不可变变量重新赋值会在静态检查阶段报错 `E2004`。

- **隐式类型转换不存在**：`Int` 与 `Float` 不会自动混算，不同类型相加会直接触发 `E2003`；需要将数值或布尔值格式化为文本时，请显式调用 `to_string(x)`（支持 `Int`、`Float`、`Bool`、`String`）。
- **分号可选**：语句末尾的分号 `;` 可以省略；在块 `{ ... }` 的末尾，不带分号的表达式就是该块的返回值。

下面演示错误示例（不可变绑定赋值触发 `E2004`）：

```text
module demo::mutability_err

fn bad() -> Int {
  let count = 1
  count = 2 // error[E2004]: cannot assign to immutable variable `count`
  count
}
```

### 值语义的直觉

在 Vitro 中，包括结构体、`List<T>` 与 `Map<K, V>` 在内的所有值都遵循**值语义（Value Semantics）**：

- 赋值或传参不会让两处代码意外共享同一份暗中修改的可变引用；
- 调用 `xs.push(v)` 或 `m.set(k, v)` 会返回一个包含更新结果的新集合值，因此需要配合 `let mut` 重新接住返回值：`xs = xs.push(v)`。

---

## 2.2 表达式与控制流

### `if / else` 表达式

`if / else` 既可以作分支语句，也可以直接作为表达式返回值（此时两个分支的返回类型必须兼容）：

- 条件表达式必须为 `Bool`（不存在“非零即真”或“空字符串为假”的隐式转换）。
- 支持 `else if` 链式分支。
- 在 `if`、`while`、`for` 的条件或迭代头部位置，直接书写裸结构体字面量需要用括号括起（格式器会自动处理），避免 `{` 与代码块定界符产生二义性。

### `while` 与 `for` 循环

- **`while cond { ... }`**：当 `cond` 为 `true` 时反复执行循环体。
- **`for var in iter { ... }`**：支持遍历 `Range`（如 `0..5`、`1..=5`）以及 `List<T>`。循环变量 `var` 自动推导为元素类型且默认不可变。
- **`break` 与 `continue`**：仅允许在 `while` 或 `for` 循环体内使用。如果在循环外使用，或试图跨越嵌套 `mock` 函数边界跳转，静态检查器会报错 `E2003`。

### 控制流分析：全路径返回与不可达警告（`W3002`）

Vitro v2 的静态检查器引入了严谨的控制流分析（CFA）：

1. **全路径确定返回（`E2003`）**：如果函数声明了非 `Unit` 返回类型，编译器会验证**每一条可达控制路径**是否都能给出返回值。例如只有 `if` 没有 `else` 且末尾没有尾表达式，或者仅在 `while cond { return 1 }` 里写返回（因为循环可能一次都不执行），都会触发 `E2003`。
2. **不可达代码检测（`W3002`）**：如果在 `return`、`break`、`continue` 或双分支都显式 `return` 的 `if / else` 之后继续编写语句或尾表达式，编译器会发出 `warning[W3002]` 提醒清理死代码。

```text
module demo::cfa_err

fn missing_else(flag: Bool) -> Int {
  if flag {
    return 1
  }
  // error[E2003]: function `missing_else` expects return type `Int`,
  //               but not all control paths return a value
}

fn dead_code() -> Int {
  return 10
  let x = 20 // warning[W3002]: unreachable statement
  x
}
```

---

## 2.3 内建纯函数与 `String` / `List` / `Map`

Vitro 提供一组零副作用的全局纯函数与内建集合方法，它们可以在任何纯函数或契约中使用，不需要在 `effects [...]` 中声明副作用：

### 全局纯函数

- `assert(cond: Bool, msg: String) -> Unit`：断言条件为真，失败则终止当前运行/测试并附带 `msg`。
- `to_string(x) -> String`：将 `Int`、`Float`、`Bool` 或 `String` 转为字符串。
- `min(a: Int, b: Int) -> Int`、`max(a: Int, b: Int) -> Int`：返回两个整数中的较小值或较大值。
- `parse_int(s: String) -> Result<Int, String>`：安全解析十进制整数字符串（自动忽略首尾空白）。

### `String` 方法

- `+`：字符串拼接，如 `"hello, " + name`。
- `.len() -> Int`：返回字节长度。
- `.contains(s: String) -> Bool` / `.starts_with(s: String) -> Bool`：子串与前缀判断。
- `.trim() -> String` / `.to_upper() -> String` / `.to_lower() -> String`：空白裁剪与大小写转换。
- `.split(sep: String) -> List<String>` / `.replace(from: String, to: String) -> String`（v2 新增）：按分隔符切分或全量替换子串。

### `List<T>` 与 `Map<K, V>`

- **`List<T>`**：
  - `xs[i]`：下标访问返回 `T`（越界会在运行时报错）。
  - `.get(i: Int) -> Option<T>`：安全下标访问，越界时返回 `None`。
  - `.len() -> Int`、`.is_empty() -> Bool`、`.push(v: T) -> List<T>`。
  - v2 高阶方法 `.map(...)`、`.filter(...)`、`.fold(...)` 与字符串专用 `.join(sep)` 将在第 4 章详细展开。
- **`Map<K, V>`**：
  - `Map::new() -> Map<K, V>`：创建空映射。
  - `m[k]` 或 `.get(k: K) -> Option<V>`：查找键对应的值（不抛异常，缺失返回 `None`）。
  - `.set(k: K, v: V) -> Map<K, V>`、`.remove(k: K) -> Map<K, V>`、`.contains_key(k: K) -> Bool`、`.len() -> Int`。

---

## 2.4 完整可运行示例：文本词频与统计

下面是一个完全自包含、可直接通过 `vitro check`、`vitro run` 与 `vitro test` 的完整示例，串联了不可变/可变绑定、`for`/`while`/`break`/`continue`、`String` 方法与 `Map` 值语义操作：

```vitro
module cookbook::ch02_basics

fn count_valid_tokens(raw: String) -> Map<String, Int> {
  let parts = raw.replace(";", ",").split(",")
  let mut counts: Map<String, Int> = Map::new()
  for item in parts {
    let token = item.trim().to_lower()
    if token.len() == 0 || token.starts_with("#") {
      continue
    }
    let prev = match counts[token] {
      Some(n) => n,
      None => 0,
    }
    counts = counts.set(token, prev + 1)
  }
  counts
}

fn find_first_over(xs: List<Int>, limit: Int) -> Option<Int> {
  let mut idx = 0
  let mut found: Option<Int> = None
  while idx < xs.len() {
    let val = xs[idx]
    idx = idx + 1
    if val <= limit {
      continue
    }
    found = Some(val)
    break
  }
  found
}

fn sum_range_inclusive(lo: Int, hi: Int) -> Int {
  let mut total = 0
  for n in lo..=hi {
    total = total + n
  }
  total
}

fn main() -> Unit effects [io.write] {
  let counts = count_valid_tokens(" Rust, vitro ; #skip, RUST, Vitro ")
  let rust_cnt = match counts.get("rust") {
    Some(n) => n,
    None => 0,
  }
  let first = match find_first_over([3, 7, 12, 5], 10) {
    Some(v) => v,
    None => -1,
  }
  let total = sum_range_inclusive(1, 5)
  io.println(
    "rust=" + to_string(rust_cnt) + ", first=" + to_string(first) + ", sum=" + to_string(total),
  )
}

test "ch02 basics and collections" {
  let counts = count_valid_tokens("API, api; #ignore, db")
  assert(counts["api"] == Some(2), "api should appear twice")
  assert(counts["db"] == Some(1), "db should appear once")
  assert(!counts.contains_key("#ignore"), "comment token skipped")
  assert(find_first_over([1, 2, 15, 20], 10) == Some(15), "finds first > 10")
  assert(sum_range_inclusive(1, 5) == 15, "1..=5 sums to 15")
}
```

---

## 小结与练习

- **核心要点**：默认 `let` 不可变、显式 `let mut`、值语义集合更新需要回赋、`if`/`match` 表达式要求所有可执行路径都有一致的返回值。
- **动手练习**：尝试在上面的示例中新增一个函数 `normalize_tags(raw: String) -> List<String>`，将输入按逗号切分、去除空白与空字符串，并在 `test` 块中用 `assert` 验证结果长度与元素内容。
