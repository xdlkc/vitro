# 第 4 章：泛型、Trait 接口、关联类型与闭包

在 **Vitro 0.0.1** 中，抽象复用围绕两条互补的主线展开：**参数化泛型 + `trait` 接口多态**，以及 **一等公民 `Fn` 函数类型 + 闭包管道**。语言在保持**零生命周期 `'a`、零隐式反射**的前提下，完整支持自定义泛型 `<T>`、多约束 `<T: A + B>`、Trait 默认方法、关联类型（`type Item` / `Self::Item` / `T::Assoc`）以及对象安全的 `dyn Trait` 动态分发。

---

## 4.1 自定义泛型：`struct`、`enum`、`type` 与 `fn`

你可以在顶层声明的名字后面使用尖括号 `<T>` 或 `<L, R>` 声明类型参数：

- **泛型结构体**：`struct Page<T> { items: List<T>, total: Int }`
- **泛型枚举**：`enum Either<L, R> { Left(L), Right(R) }`
- **泛型类型别名**：`type PairList<A, B> = List<Either<A, B>>`
- **泛型函数**：`fn identity<T>(x: T) -> T { x }`

### 双向类型推导与错误检查

- 调用泛型函数 `identity(42)` 或构造结构体 `Page { items: [1, 2], total: 2 }` 时，类型检查器会自动从实参推导类型参数；遇到空列表等上下文不足的场景（如 `Page { items: [], total: 0 }`），通过变量注解 `let empty_p: Page<Int> = ...` 即可完成双向推导。
- 如果提供的泛型实参数量不匹配（例如 `Box<Int, String>`）或实例化后的字段/参数类型冲突，检查器会报 **`E2003`**；如果声明重复的类型参数（如 `fn bad<T, T>`），会报 **`E1002`**。

---

## 4.2 一等公民 `Fn` 类型、闭包与 `List` 管道

Vitro `0.0.1` 将顶层函数与匿名闭包统一为一等公民值，类型语法为：

```text
Fn(ArgType1, ArgType2) -> ReturnType
```

如果省略 `-> ReturnType`，默认返回 `Unit`（即 `Fn(Int)` 等价于 `Fn(Int) -> Unit`）；无参数函数类型写作 `Fn() -> Int`。

### 闭包的四种常见写法与捕获语义

1. **隐式参数类型（双向推导）**：`|x| x + 1`
2. **显式参数类型注解**：`|x: Int, y: Int| x + y`
3. **零参数闭包**：`|| 42`
4. **多语句块体闭包**：`|n| { let doubled = n * 2; doubled + 1 }`

顶层命名函数（例如 `fn double(n: Int) -> Int`）也可以直接作为函数值传给接受 `Fn(Int) -> Int` 的高阶函数。闭包按值语义捕获外层局部变量（在原生 AOT 后端降级为 `Arc<dyn Fn(...) + Send + Sync>`），可安全返回作为闭包工厂或跨线程传递：

```text
fn make_adder(base: Int) -> Fn(Int) -> Int {
  |x| base + x
}
```

### 副作用透明传递（`E2001`）

Vitro 不允许通过闭包“偷渡”副作用：如果传入 `.filter(...)`、`.map(...)` 或普通函数变量中的闭包体调用了 `io.println(...)` 等带副作用的能力，外层宿主函数**必须**在自己的 `effects [...]` 中声明对应副作用，否则静态检查器直接报 `E2001`。

### `List<T>` 函数式管道

| 方法 | 签名 | 用途 |
| --- | --- | --- |
| `.map(f)` | `Fn(T) -> U` → `List<U>` | 将每个元素映射为新类型元素 |
| `.filter(pred)` | `Fn(T) -> Bool` → `List<T>` | 过滤保留返回 `true` 的元素 |
| `.fold(init, f)` | `init: A`, `Fn(A, T) -> A` → `A` | 从左向右将列表归约为单一累计值 |
| `.join(sep)` | `sep: String` → `String` | 仅限 `List<String>` 使用，用分隔符连接成字符串（非字符串列表调用报 `E2003`） |

---

## 4.3 `trait`、`impl`、原生类型扩展与 `<T: A + B>` 约束

当你需要让不同领域类型（甚至内建原生类型）共享统一接口并在泛型中约束它们时，可以使用 `trait` 与 `impl`：

- **声明接口**：`trait Name { ... }`（跨模块导出使用 `pub trait`），方法体写签名加 `;`（或省略分号），支持不可变值接收者 `self`、返回 `Self`、`effects [...]` 与 `requires`/`ensures` 契约。
- **实现接口与固有方法**：`impl TraitName for TargetType { ... }` 为类型实现 Trait；`impl TargetType { ... }` 为类型挂载固有方法（支持 `pub fn`）。
- **原生类型扩展**：不仅 `struct` 与 `enum`，`Int`、`Float`、`Bool`、`String` 等原生类型也可以直接 `impl Trait for Int` 或添加固有方法！
- **多 Trait 约束 `<T: TraitA + TraitB>`**：使用 `+` 组合多个约束边界；调用方传入未实现全部必需 Trait 的实参时，静态检查器在调用点立即报 `E2003`。

```vitro
module cookbook::ch04_traits_bounds

pub trait Auditable {
  fn audit_tag(self) -> String
}

pub trait Weighted {
  fn weight(self) -> Int
}

pub trait Bumpable {
  fn bump(self, delta: Int) -> Self
}

struct WorkItem {
  code: String,
  points: Int,
}

impl Auditable for WorkItem {
  fn audit_tag(self) -> String {
    "audit:" + self.code
  }
}

impl Weighted for WorkItem {
  fn weight(self) -> Int {
    self.points
  }
}

impl Bumpable for Int {
  fn bump(self, delta: Int) -> Self {
    self + delta
  }
}

impl WorkItem {
  pub fn scale(self, factor: Int) -> WorkItem {
    WorkItem { code: self.code, points: self.points * factor }
  }
}

fn format_checked<T: Auditable + Weighted>(item: T) -> String {
  item.audit_tag() + "(" + to_string(item.weight()) + ")"
}

test "multi-bound generics and primitive trait impl" {
  let item = WorkItem { code: "ORD-7", points: 3 }.scale(2)
  assert(format_checked(item) == "audit:ORD-7(6)", "multi-bound dispatch")
  assert(10.bump(5) == 15, "primitive Int trait impl")
}
```

---

## 4.4 默认方法、关联类型与 `dyn Trait` 对象安全

为了支撑真实的系统抽象，Vitro 的 Trait 系统还提供三项关键特性：

### 1. Trait 默认方法

在 `trait` 中直接为方法编写默认实现体（可通过 `self.other()` 调用同一 Trait 中的其它必需方法）；`impl` 块既可以直接继承默认实现，也可以按需覆盖：

```text
trait Formatter {
  fn raw(self) -> String
  fn tagged(self) -> String {
    "[v2] " + self.raw()
  }
}
```

### 2. 关联类型（Associated Types）与 `T::Assoc` 投影

- 在 `trait` 中声明 `type Item`（在方法签名中使用 `Self::Item`）；
- 在 `impl Container for Cell` 中绑定具体类型 `type Item = Int`；
- 在受约束泛型函数 `fn unwrap_item<T: Container>(box_val: T) -> T::Assoc` 中直接投影返回对应关联类型，在调用点自动还原为具体类型。

### 3. `dyn Trait` 动态分发与对象安全规则（`E2003`）

当集合需要存放不同具体类型的同一接口实现时（例如异构列表 `List<dyn Formatter>`），使用 `dyn Trait` 类型（在原生 AOT 后端映射为 `Arc<dyn Trait + Send + Sync>`）。

静态检查器会对 `dyn Trait` 自动执行**对象安全（Object Safety）检查**，以下三种情况均会直接报错 **`E2003`**：

1. **包含关联类型**：Trait 中声明了 `type Item`；
2. **缺少 `self` 接收者**：Trait 中存在没有 `self` 参数的静态方法；
3. **签名按值引用 `Self`**：方法参数或返回值中出现了 `Self`（例如 `fn bump(self, d: Int) -> Self`）。

```text
// 以下 Trait 因包含关联类型或返回 Self，均不可用于 `List<dyn ...>`：
trait NotObjectSafe {
  type Output
  fn clone_self(self) -> Self
}

fn bad_dyn(xs: List<dyn NotObjectSafe>) -> Int {
  // error[E2003]: trait `NotObjectSafe` cannot be made into `dyn NotObjectSafe` ...
  xs.len()
}
```

---

## 4.5 完整可运行示例：泛型分页、闭包管道、关联类型与 `dyn Trait`

下面这份自包含模块把本章全部要素串在了一起：泛型 `Page<T>`、闭包工厂与 `map`/`filter`/`fold`/`join` 管道、Trait 默认方法、关联类型 `type Output` + `T::Output` 投影，以及异构 `List<dyn Formatter>` 动态分发：

```vitro
module cookbook::ch04_unified

struct Page<T> {
  items: List<T>,
  page_num: Int,
}

trait Formatter {
  fn raw(self) -> String

  fn tagged(self) -> String {
    "[v2] " + self.raw()
  }
}

trait Accumulator {
  type Output

  fn finish(self) -> Self::Output
}

struct Metric {
  name: String,
  ms: Int,
}

struct Alert {
  level: String,
}

struct SumBox {
  total: Int,
}

impl Formatter for Metric {
  fn raw(self) -> String {
    "metric:" + self.name + "=" + to_string(self.ms) + "ms"
  }
}

impl Formatter for Alert {
  fn raw(self) -> String {
    "alert:" + self.level
  }

  fn tagged(self) -> String {
    "[URGENT] " + self.raw()
  }
}

impl Accumulator for SumBox {
  type Output = Int

  fn finish(self) -> Self::Output {
    self.total
  }
}

fn map_page<A, B>(page: Page<A>, f: Fn(A) -> B) -> Page<B> {
  Page {
    items: page.items.map(f),
    page_num: page.page_num,
  }
}

fn make_threshold(min_ms: Int) -> Fn(Int) -> Bool {
  |latency| latency >= min_ms
}

fn read_assoc<T: Accumulator>(acc: T) -> T::Output {
  acc.finish()
}

fn render_all(items: List<dyn Formatter>) -> String {
  let mut parts: List<String> = []
  for item in items {
    parts = parts.push(item.tagged())
  }
  parts.join(" | ")
}

fn main() -> Unit effects [io.write] {
  let raw_ms = [12, 45, 8, 120, 65]
  let is_slow = make_threshold(50)
  let slow_sum = raw_ms.filter(is_slow).fold(0, |acc, v| acc + v)
  let box_total: Int = read_assoc(SumBox { total: slow_sum })

  let page = map_page(Page { items: raw_ms.filter(is_slow), page_num: 1 }, |v| {
    Metric { name: "api", ms: v }
  })
  let dyn_items: List<dyn Formatter> = [page.items[0], Alert { level: "high" }]
  io.println(render_all(dyn_items) + " | sum=" + to_string(box_total))
}

test "ch04 generics closures traits assoc types and dyn dispatch" {
  let nums = [1, 2, 3, 4]
  let zero: Fn() -> Int = || 10
  let total = nums.map(|x: Int| x * 2).filter(|x| x >= 6).fold(zero(), |a, b| a + b)
  assert(total == 24, "pipeline 10 + 6 + 8 = 24")

  let p: Page<Int> = Page { items: [5, 10], page_num: 1 }
  let labeled = map_page(p, |n| "#" + to_string(n))
  assert(labeled.items.join("|") == "#5|#10", "generic Page map")

  let items: List<dyn Formatter> = [
    Metric { name: "qps", ms: 40 },
    Alert { level: "high" },
  ]
  assert(
    render_all(items) == "[v2] metric:qps=40ms | [URGENT] alert:high",
    "dyn Trait + default method override",
  )

  let out: Int = read_assoc(SumBox { total: 42 })
  assert(out == 42, "associated type projection T::Output")
}
```

---

## 小结与练习

- **核心要点**：`<T>` 与 `<T: A + B>` 提供零生命周期的静态多态；`Fn(A) -> B` 与闭包结合 `map`/`filter`/`fold`/`join` 构建透明可检的数据管道；Trait 默认方法、关联类型（`Self::Item` / `T::Assoc`）与对象安全的 `dyn Trait` 覆盖从接口抽象到异构集合的全部需求。
- **动手练习**：为 `Metric` 实现 `Accumulator`（设定 `type Output = String`），再调用 `read_assoc` 验证泛型关联类型投影能够自动推导出 `String`。
- **导航**：上一章：[第 3 章：代数数据类型、模式匹配与可恢复错误](./03-algebraic-types-and-matching.md) · 下一章：[第 5 章：显式副作用、能力边界与特权审计](./05-effects-and-capabilities.md)
