# 第 4 章：自定义泛型、一等函数类型与闭包管道

在早期 v1.0 时代，只有内建的 `List<T>`、`Map<K, V>`、`Option<T>` 与 `Result<T, E>` 具备泛型参数。到了 **Vitro 0.0.1**，语言在保持零生命周期负担的前提下全面支持**用户自定义泛型**与**一等公民函数类型（`Fn(...) -> ...`）**，让你可以用极少量的样板代码写出高复用数据结构与函数式转换管道。

---

## 4.1 自定义泛型：`struct`、`enum`、`type` 与 `fn`

你可以在顶层声明的名字后面使用尖括号 `<T>` 或 `<L, R>` 声明类型参数：

- **泛型结构体**：`struct Page<T> { items: List<T>, total: Int }`
- **泛型枚举**：`enum Either<L, R> { Left(L), Right(R) }`
- **泛型类型别名**：`type PairList<A, B> = List<Either<A, B>>`
- **泛型函数**：`fn identity<T>(x: T) -> T { x }`

### 类型推导与错误检查

- 调用泛型函数 `identity(42)` 或构造结构体 `Page { items: [1, 2], total: 2 }` 时，类型检查器会自动从实参推导类型参数；如果传入空列表等上下文不足的情况（如 `Page { items: [], total: 0 }`），通过变量注解 `let empty_p: Page<Int> = ...` 即可完成双向推导。
- 如果提供的泛型实参数量不匹配（例如 `Box<Int, String>`）、声明重复的类型参数（如 `fn bad<T, T>`），或实例化后的字段/参数类型冲突，检查器会分别报 `E2003` 与 `E1002`。

> **提示**：Vitro 坚持零魔法原则——目前泛型聚焦于**参数化多态（类型安全的容器与组合子）**，不引入复杂的特质/继承层级或隐式转换。在原生 AOT 编译后端（`vitro-codegen`）中，编译器会自动分析每个泛型结构体/函数体内用到的相等或排序操作，按需为其推导对应的 Rust trait 约束（`Clone`、`PartialEq`、`PartialOrd`、`Ord`）。

---

## 4.2 一等公民函数类型与闭包

Vitro `0.0.1` 将函数和闭包提升为一等公民值，对应类型语法为：

```text
Fn(ArgType1, ArgType2) -> ReturnType
```

如果省略 `-> ReturnType`，默认返回 `Unit`（即 `Fn(Int)` 等价于 `Fn(Int) -> Unit`）；无参数函数类型写作 `Fn() -> Int`。

### 闭包的四种常见写法

1. **隐式类型参数（由期望类型推导）**：`|x| x + 1`
2. **显式参数类型注解**：`|x: Int, y: Int| x + y`
3. **零参数闭包**：`|| 42`
4. **多语句块体闭包**：`|n| { let doubled = n * 2; doubled + 1 }`

不仅匿名闭包，**顶层命名函数**（例如 `fn double(n: Int) -> Int`）也可以直接作为函数值传入接受 `Fn(Int) -> Int` 的高阶函数！

### 词法捕获与高阶工厂

闭包可以自由捕获外层作用域中的局部变量（按值语义捕获），甚至可以作为返回值从函数中返回（闭包工厂）：

```text
fn make_adder(base: Int) -> Fn(Int) -> Int {
  |x| base + x
}
```

### 闭包中的副作用约束

Vitro 绝不允许通过闭包“偷渡”副作用：如果传入 `.filter(...)` 或普通函数变量中的闭包体调用了 `io.println(...)` 等带副作用的能力，外层所在函数**必须**在自己的 `effects [...]` 中声明该副作用，否则静态检查器仍会精确报出 `E2001`。

---

## 4.3 `List` 函数式管道：`map`、`filter`、`fold`、`join`

结合闭包，Vitro `0.0.1` 为 `List<T>` 提供了四个常用的高阶组合子：

| 方法 | 签名 | 用途 |
| --- | --- | --- |
| `.map(f)` | `Fn(T) -> U` → `List<U>` | 将每个元素映射为新类型元素 |
| `.filter(pred)` | `Fn(T) -> Bool` → `List<T>` | 过滤保留返回 `true` 的元素 |
| `.fold(init, f)` | `init: A`, `Fn(A, T) -> A` → `A` | 从左向右将列表归约为单一累计值 |
| `.join(sep)` | `sep: String` → `String` | 仅限 `List<String>` 使用，用分隔符连接成字符串（非字符串列表调用报 `E2003`） |

---

## 4.4 完整可运行示例：泛型分页器与日志指标管道

```vitro
module cookbook::ch04_generics_closures

struct Page<T> {
  items: List<T>,
  page_num: Int,
  total: Int,
}

enum Either<L, R> {
  Left(L),
  Right(R),
}

fn first_or<T>(xs: List<T>, fallback: T) -> T {
  match xs.get(0) {
    Some(v) => v,
    None => fallback,
  }
}

fn map_page<A, B>(page: Page<A>, transform: Fn(A) -> B) -> Page<B> {
  Page {
    items: page.items.map(transform),
    page_num: page.page_num,
    total: page.total,
  }
}

fn make_threshold_checker(min_ms: Int) -> Fn(Int) -> Bool {
  |latency| latency >= min_ms
}

fn apply_twice(x: Int, f: Fn(Int) -> Int) -> Int {
  f(f(x))
}

fn double(n: Int) -> Int {
  n * 2
}

fn main() -> Unit effects [io.write] {
  let raw_latencies = [12, 45, 8, 120, 65]
  let is_slow = make_threshold_checker(50)
  let slow_labels = raw_latencies.filter(is_slow).map(|ms| to_string(ms) + "ms")
  let slow_sum = raw_latencies.filter(is_slow).fold(0, |acc, ms| acc + ms)

  let page = Page { items: raw_latencies, page_num: 1, total: 5 }
  let doubled_page = map_page(page, double)
  let top = first_or(doubled_page.items, 0)

  let e: Either<Int, String> = Either::Left(apply_twice(3, double))
  let bonus = match e {
    Either::Left(n) => n,
    Either::Right(msg) => msg.len(),
  }

  io.println(
    "slow=[" + slow_labels.join(",") + "] sum=" + to_string(slow_sum) + " top=" + to_string(top) + " bonus=" + to_string(bonus),
  )
}

test "ch04 generics closures and pipelines" {
  let nums = [1, 2, 3, 4]
  let zero: Fn() -> Int = || 10
  let total = nums.map(|x: Int| x * 2).filter(|x| x >= 6).fold(zero(), |a, b| a + b)
  assert(total == 24, "10 + 6 + 8 = 24")

  let p: Page<Int> = Page { items: [5, 10], page_num: 1, total: 2 }
  let labeled = map_page(p, |n| "#" + to_string(n))
  assert(labeled.items.join("|") == "#5|#10", "map_page preserves metadata and transforms items")

  let empty_nums: List<Int> = []
  assert(first_or(empty_nums, 99) == 99, "fallback on empty list")
}
```

---

## 小结与练习

- **核心要点**：`<T>` 支持结构体、枚举、别名与函数级别的类型参数；`Fn(A) -> B` 统一表达顶层函数引用与词法捕获闭包；`map`/`filter`/`fold`/`join` 配合双向类型推导让数据处理管道既简洁又零运行时隐式反射。
- **动手练习**：实现一个泛型函数 `pick_either<A, B>(flag: Bool, left: A, right: B) -> Either<A, B>`，再编写一个高阶函数将其映射为展示字符串并在 `test` 中断言两侧分支。
