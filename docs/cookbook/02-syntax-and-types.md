# 第 2 章：基础语法、值语义、CoW 与二进制原语

Vitro 的基础语法借鉴了 Rust 的清晰表达式风格，但在内存模型上做了刻意减法：**默认不可变值语义 + 显式局部可变性（`let mut`）+ `Arc::make_mut` 写时复制（CoW）**。你不需要在业务逻辑中声明生命周期 `'a` 或手动管理指针借用，同时集合与二进制缓冲区仍能保持均摊 $O(1)$ 追加与零污染快照语义。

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
| `Bytes` | 不可变 CoW 二进制字节缓冲区（底层 `Arc<Vec<u8>>`） | `Bytes::from_string("ok")` |
| `ByteBuf` | 可变线性字节帧构建器（底层 `Arc<Mutex<Vec<u8>>>`，`.freeze()` 导出 `Bytes`） | `ByteBuf::new()` |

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

### 值语义与 `Arc::make_mut` 写时复制（CoW）

在 Vitro 中，包括结构体、`List<T>`、`Map<K, V>` 与 `Bytes` 在内的所有值都遵循严格**值语义（Value Semantics）**，底层通过 `Arc::make_mut` 实现写时复制（Copy-on-Write）：

- **零深拷贝快照隔离**：`let snapshot = xs` 仅复制 `Arc` 引用计数（$O(1)$），两处绑定不会互相污染；当后续执行 `xs = xs.push(v)` 时，若仍有 `snapshot` 共享底层数据，`Arc::make_mut` 才按需克隆分离，保证 `snapshot` 保持原样。
- **自更新原地快路径**：当不存在其他活跃快照（`Arc` 引用计数为 1）且代码写作 `xs = xs.push(v)`、`m = m.set(k, v)` 或 `m = m.remove(k)` 时，字节码 VM（专用 `ListPushLocal`/`MapSetLocal`/`MapRemoveLocal` 指令）与原生 AOT 后端（`std::mem::take` + `__vt_push_owned`/`__vt_set_owned`）均会直接通过 `Arc::make_mut` **原地修改缓冲区**，将循环内 10,000 次追加从 $O(N^2)$ 降至均摊 $O(N)$。
- **显式帧构建器 `ByteBuf`**：在高频拼装二进制协议包（多次写入字节、字符串或大端 `u32`）时，可使用线性可变构建器 `ByteBuf::new()` / `ByteBuf::with_capacity(cap)` 原地追加，最后通过 `.freeze()` 冻结为不可变 CoW 的 `Bytes`。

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

Vitro `0.0.1` 的静态检查器提供了严谨的控制流分析（CFA）：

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

## 2.3 内建纯函数、集合与二进制原语（`Bytes` / `ByteBuf` / `bits`）

Vitro 提供一组零副作用的全局纯函数、集合方法以及纯二进制原语，它们可以在任何纯函数或契约中使用，不需要在 `effects [...]` 中声明副作用：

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
- `.split(sep: String) -> List<String>` / `.replace(from: String, to: String) -> String`：按分隔符切分或全量替换子串。

### `List<T>` 与 `Map<K, V>`

- **`List<T>`**（`Arc<Vec<T>>` CoW）：
  - `xs[i]`：下标访问返回 `T`（越界会在运行时报错）。
  - `.get(i: Int) -> Option<T>`：安全下标访问，越界时返回 `None`。
  - `.len() -> Int`、`.is_empty() -> Bool`、`.push(v: T) -> List<T>`。
  - 高阶方法 `.map(...)`、`.filter(...)`、`.fold(...)` 与字符串专用 `.join(sep)` 将在第 4 章详细展开。
- **`Map<K, V>`**（`Arc<BTreeMap<K, V>>` CoW）：
  - `Map::new() -> Map<K, V>`：创建空映射。
  - `m[k]` 或 `.get(k: K) -> Option<V>`：查找键对应的值（不抛异常，缺失返回 `None`）。
  - `.set(k: K, v: V) -> Map<K, V>`、`.remove(k: K) -> Map<K, V>`、`.contains_key(k: K) -> Bool`、`.len() -> Int`。

### 二进制原语：`Bytes`、`ByteBuf` 与 `bits`

在网络协议、文件帧与密码学计算中，Vitro 提供零副作用的二进制原语族：

- **`Bytes`（不可变 CoW 字节缓冲区）**：
  - 构造：`Bytes::new()`、`Bytes::from_string(s: String)`、`Bytes::from_list(xs: List<Int>)`、`Bytes::from_hex(hex: String) -> Result<Bytes, String>`。
  - 查询与转换：`.len() -> Int`、`.is_empty() -> Bool`、`.get(i: Int) -> Option<Int>`、`.slice(start: Int, end: Int) -> Bytes`、`.concat(other: Bytes) -> Bytes`、`.push(b: Int) -> Bytes`、`.to_string() -> Result<String, String>`、`.to_hex() -> String`、`.to_list() -> List<Int>`、`.starts_with(prefix: Bytes) -> Bool`、`.find(needle: Bytes) -> Option<Int>`。
- **`ByteBuf`（可变线性字节构建器）**：
  - 构造：`ByteBuf::new()`、`ByteBuf::with_capacity(cap: Int)`。
  - 写入与冻结：`.write_bytes(b: Bytes)`、`.write_string(s: String)`、`.write_u8(v: Int)`、`.write_u32_be(v: Int)`、`.len() -> Int`、`.clear()`、`.freeze() -> Bytes`。
- **`bits`（位运算与大端编解码）**：
  - 整数位运算：`bits.and(a, b)`、`bits.or(a, b)`、`bits.xor(a, b)`、`bits.not(a)`、`bits.shl(a, n)`、`bits.shr(a, n)`。
  - 大端 `u32`：`bits.u32_be(b: Bytes, offset: Int) -> Result<Int, String>`、`bits.put_u32_be(n: Int) -> Bytes`。

---

## 2.4 完整可运行示例：词频统计、CoW 快照与二进制帧打包

下面两个独立可运行的示例分别演示了基础集合/控制流，以及 CoW 快照隔离与 `ByteBuf` / `Bytes` / `bits` 二进制帧编解码：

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

第二个示例展示 `Arc::make_mut` CoW 快照隔离，以及 `ByteBuf`、`Bytes` 与 `bits` 如何零副作用完成帧头拼装与解析：

```vitro
module cookbook::ch02_cow_and_bytes

fn encode_packet(flags: Int, payload: Bytes) -> Bytes {
  let buf = ByteBuf::with_capacity(6 + payload.len())
  buf.write_u8(bits.and(flags, 255))
  buf.write_u8(1)
  buf.write_u32_be(payload.len())
  buf.write_bytes(payload)
  buf.freeze()
}

fn decode_payload_len(frame: Bytes) -> Result<Int, String> {
  if frame.len() < 6 {
    return Err("frame too short")
  }
  bits.u32_be(frame, 2)
}

test "cow snapshot isolation and binary framing" {
  let mut xs = [10, 20]
  let snapshot = xs
  xs = xs.push(30)
  assert(snapshot.len() == 2 && xs.len() == 3, "List CoW keeps snapshot intact")

  let mut m: Map<String, Int> = Map::new().set("a", 1)
  let m_snap = m
  m = m.set("b", 2)
  assert(!m_snap.contains_key("b") && m.len() == 2, "Map CoW keeps snapshot intact")

  let payload = Bytes::from_string("ping")
  let frame = encode_packet(bits.or(1, bits.shl(1, 2)), payload)
  assert(frame.get(0) == Some(5), "flags byte = 0b101")
  assert(decode_payload_len(frame) == Ok(4), "u32_be length matches")
  assert(frame.slice(6, frame.len()).to_string() == Ok("ping"), "payload roundtrips")
}
```

---

## 小结与练习

- **核心要点**：默认 `let` 不可变、显式 `let mut`、基于 `Arc::make_mut` 的值语义 CoW 兼顾快照安全与循环原地追加性能、`Bytes`/`ByteBuf`/`bits` 构成纯二进制处理底座。
- **动手练习**：扩展 `encode_packet`，为帧尾追加一个由 `bits.put_u32_be(payload.len())` 生成的简单校验字段，并在 `test` 中用 `Bytes.slice` 验证。
- **导航**：上一章：[第 1 章：环境准备、Hello Vitro 与 CLI 工具链](./01-getting-started.md) · 下一章：[第 3 章：代数数据类型、模式匹配与可恢复错误](./03-algebraic-types-and-matching.md)
