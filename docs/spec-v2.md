# Vitro 0.0.1 语言规范

本文档定义 **Vitro 0.0.1** 在 [Vitro v1.0 规范](./spec-v1.md) 基础上的语言特性、多文件模块与路径依赖工程、`vitro.lock` 锁文件、泛型与闭包类型系统、控制流分析（CFA）、保留注释格式化、标准库扩展、零 `rustc` Bundle 运行时以及 Cargo 对齐工具链规范。

> 早期历史规范参见 [spec-v0.md](./spec-v0.md) 与 [spec-v1.md](./spec-v1.md)。

---

## 1. 版本定位与核心能力

Vitro `0.0.1` 在保留“零隐式魔法、显式副作用、一等契约、确定性沙箱、纯 `std` 零外部依赖”核心设计的基础上，补齐了构建多文件后端服务与独立包工程所需的完整语言与工具链能力：

1. **多文件工程、本地路径依赖与可见性边界**：支持 `vitro.toml`（`[package]` 与 `[dependencies]`）、`vitro.lock`（`sha256:` 内容校验和）、`import` 语句、`pub` 导出修饰符，以及循环导入检测（`E1003`）与私有符号访问检查（`E1004`）。
2. **自定义泛型与 Trait 接口**：`struct`、`enum`、`type` 别名与 `fn` 支持类型参数列表 `<T, U>` 与 Trait 约束 `<T: TraitA + TraitB>`；支持 `[pub] trait` 接口定义（含默认方法体 `fn foo(self) -> ... { ... }`、关联类型 `type Item`、`Self` 与 `Self::Assoc`）、`impl Trait for Type`（含 `type Item = Concrete`，可用于 `struct`/`enum` 以及原生类型）、`dyn Trait` 对象安全动态分发（`List<dyn Trait>`）、固有 `impl Type`、受约束泛型关联类型投影 `T::Assoc` 以及调用点自动类型推导。
3. **一等公民函数类型、闭包与 `async`/`await` 异步 I/O**：引入 `Fn(A, B) -> R` 与 `Future<T>` 类型语法，支持零参/带参/块体闭包；支持 `async fn`、后缀 `expr.await`（`vitro fmt` 规范写法）与前缀 `await expr`、`Future.is_ready()`、`async fn main()` 自动等待，以及纯 `std` 事件反应堆能力 `async_io.*`（`effects [async.io]`）。
4. **控制流分析（CFA）**：提供全路径确定返回检查（`E2003`）与不可达代码警告（`W3002`）。
5. **保留注释的幂等格式化**：词法器与格式化器（`vitro fmt` / `vitro edit`）完整保留 `//` 单行注释与行尾注释，同时保持 `format(format(x)) == format(x)` 的幂等性。
6. **`0.0.1` 标准库、写时复制（CoW）集合、关系型数据库与异步 I/O**：`List<T>` 与 `Map<K, V>` 采用基于 `Arc::make_mut` 的写时复制值语义并运行于纯 `std` 栈式字节码 VM；提供 `json.{encode, encode_pretty, decode::<T>, parse_object, parse_list, get_str, get_int, get_bool, get_float, get_path}`、HTTPS 支持的 `http.{get, post, request, serve, respond_once}` 与 `async_io.{http_get, http_post, http_request, ...}`、嵌入式 `sqlite.*` 与纯 `std` Wire Protocol v3.0 `pg.*`，以及结构化并发 `Task<T>`/`Channel<T>`/`task.parallel_map`。
7. **独立 Cargo 对齐 CLI、`vitro lsp` 与双构建后端**：Rust（Edition 2024，纯 `std`）仅作为编译器与字节码 VM 的自举宿主语言；`vitro` 提供 19 个 Cargo 对齐子命令（含 `vitro lsp [--stdio]` 纯 `std` 语言服务器），默认 `vitro build`（`--backend bundle`）无需 `rustc` 即可产出可执行 Bundle，同时保留 `--backend native` 用于生成 AOT 原生机器码。

---

## 2. 词法、语法与格式化

### 2.1 关键字列表

在 v1.0 关键字集合基础上包含模块导入、可见性、Trait/动态分发与异步关键字 `import`、`pub`、`trait`、`dyn`、`impl`、`async`、`await`：

```text
module  import  pub  capability  type  struct  enum  trait  dyn  impl
fn  async  await  effects  requires  ensures  let  mut  if  else
match  while  for  in  break  continue  return  test  mock  true  false
```

### 2.2 顶层导入、Trait 与可见性语法

```text
Item           := ImportDecl
                | "pub"? CapabilityDecl
                | "pub"? TypeAliasDecl
                | "pub"? StructDecl
                | "pub"? EnumDecl
                | "pub"? TraitDecl
                | ImplDecl
                | "pub"? FnDecl
                | TestDecl
                | MockDecl

ImportDecl     := "import" Path ( "::" "*" | "::" "{" IdentList "}" )? ";"?
TypeParams     := "<" TypeParam ( "," TypeParam )* ","? ">"
TypeParam      := Ident ( ":" Ident ( "+" Ident )* )?

TypeAliasDecl  := "type" Ident TypeParams? "=" TypeExpr ( "(" Expr ")" )? ";"?
StructDecl     := "struct" Ident TypeParams? "{" FieldList? "}"
EnumDecl       := "enum" Ident TypeParams? "{" VariantList? "}"
TraitDecl      := "trait" Ident "{" ( AssocTypeDecl | TraitMethod )* "}"
AssocTypeDecl  := "type" Ident ";"?
TraitMethod    := "async"? "fn" Ident TypeParams? "(" MethodParamList? ")" ( "->" TypeExpr )?
                  EffectsClause?
                  ( Block | ";"? )
ImplDecl       := "impl" ( Ident "for" )? TypeExpr "{" ( AssocTypeBind | ImplMethod )* "}"
AssocTypeBind  := "type" Ident "=" TypeExpr ";"?
ImplMethod     := "pub"? "async"? "fn" Ident TypeParams? "(" MethodParamList? ")" ( "->" TypeExpr )?
                  EffectsClause?
                  ( "requires" Expr )*
                  ( "ensures" Expr )*
                  Block
MethodParamList:= "self" ( "," ParamList )? | ParamList
FnDecl         := "async"? "fn" Ident TypeParams? "(" ParamList? ")" ( "->" TypeExpr )?
                  EffectsClause?
                  ( "requires" Expr )*
                  ( "ensures" Expr )*
                  Block
```

- `test` 仅作为关键字保留在顶层 `TestDecl` 与模块路径段中（例如 `module test::...` 合法）；`async` 允许在 `effects [async.io]` 中作为能力路径段使用。
- `pub` 可修饰 `capability`、`type`、`struct`、`enum`、`trait`、`fn` 与 `impl` 固有方法，未加 `pub` 的顶层符号默认仅在当前模块内可见（模块私有）。
- `expr.await`（`vitro fmt` 规范写法）与前缀 `await expr` 仅允许出现在 `async fn` 与 `test` 块中，在同步函数内调用触发 `E2003`；同步代码可通过 `async_io.block_on(fut)` 桥接等待。
- `async fn` 对调用方返回 `Future<T>`，函数体内返回 `T`（`?` 亦按 `T` 校验）；`async fn main()` 在 VM 与 `--backend native` 均会自动等待完成。
- `<T: TraitA + TraitB>` 在调用点检查实参类型是否实现了所有必需 Trait（缺失触发 `E2003`）；`Self` 在 `trait` 与 `impl` 签名中解析为当前实现类型。

### 2.3 一等函数类型与闭包语法

```text
TypeExpr       := "dyn" Path
                | "Fn" "(" TypeList? ")" ( "->" TypeExpr )?
                | Path ( "<" TypeList ">" )?

ClosureExpr    := "||" Expr
                | "|" ClosureParamList "|" Expr
ClosureParam   := Ident ( ":" TypeExpr )?
```

- `Fn(A, B)` 省略 `->` 时默认返回类型为 `Unit`。
- 闭包支持隐式推断参数类型（`|x| x + 1`）、显式参数类型注解（`|x: Int| x + 1`）、多参数（`|a, b| a + b`）、零参数（`|| 42`）以及语句块体（`|n| { io.println(to_string(n)); n > 0 }`）。

### 2.4 保留注释的规范格式化

- `vitro_syntax` 提供 `Comment { text: String, span: Span }` 与 `lex_with_comments` / `Parser::new_with_comments`（同时保留 `lex` / `Parser::new` 接口）。
- `format_module` 在保持 2 空格缩进、运算符优先级自动加括号与文件尾换行规范的前提下，将独立行注释和行尾 `//` 注释精确归位到对应声明、字段、变体、语句、契约及匹配分支周围，严格满足 `format(format(x)) == format(x)`。
- `vitro edit` 的 `apply_add_effect`、`replace_fn_body`、`add_enum_variant` 均适配注释保留，确保语义编辑后不丢失或串位注释。

---

## 3. 多文件工程、依赖管理与锁文件

### 3.1 `vitro.toml` 项目清单

多文件 Vitro 工程在根目录放置 `vitro.toml`：

```toml
[package]
name = "task_hub"
version = "0.0.1"
entry = "src/main.vt"

[dependencies]
shared_models = { path = "../shared_models" }
```

- `[package]` 节与 `name` 字段为必填；缺失 `[package]`、缺失 `name` 或语法格式错误均报告 `E0001`。
- `version` 默认 `"0.0.1"`，`entry` 默认 `"src/main.vt"`。
- `[dependencies]` 支持内联表语法 `dep = { path = "../dep" }` 以及简写字符串语法 `dep = "../dep"`；空路径或缺失 `path` 均报 `E0001`。

### 3.2 `vitro.lock` 锁文件

`vitro add <name> --path <dir>` 与 `vitro remove <name>` 会同步维护工程根目录的 `vitro.lock`：

```toml
# This file is automatically generated by Vitro.
version = 1

[[package]]
name = "shared_models"
version = "0.0.1"
path = "../shared_models"
checksum = "sha256:..."
```

- `checksum` 由 `compute_package_checksum(root)` 对目标依赖目录下按字典序排序的全部 `.vt` 文件（忽略 `.git/` 与 `target/`）计算确定性 SHA-256 摘要生成。

### 3.3 传递依赖与模块解析规则（`load_program`）

当向 `check`、`run`、`test`、`build`、`doc`、`tree`、`metadata` 等命令传入工程目录、`vitro.toml` 或入口 `.vt` 文件（或在包含 `vitro.toml` 的目录中省略路径默认使用 `.`）时：

1. 若存在 `vitro.toml`，以 `<root>/src/` 与入口文件所在目录作为当前包的模块搜索根；若以包名作为 `import` 首段（如 `import task_hub::models`），会自动剥离包名前缀查找 `src/models.vt` 或 `src/models/mod.vt`。
2. 对 `[dependencies]` 中的每个依赖包执行传递解析，按 `src/<submod>.vt`、`src/lib.vt`、`src/main.vt` 解析跨包导入（例如 `import shared_models::...`）。
3. 若无 `vitro.toml`，支持基于 `src/main.vt`、`main.vt` 或相邻兄弟 `.vt` 文件解析 `import`。
4. 深度优先遍历加载全部模块与依赖；若检测到环形 `import` 依赖，在导入点报告 `E1003`（`cyclic import detected`）。

### 3.4 导入形式与可见性错误

Vitro `0.0.1` 支持三种 `import` 形式：

- **模块导入**：`import models` → 通过限定路径访问公开符号：`models::Task`、`models::make_task(...)`、`models::State::Done`、`models::repo.save(...)`。
- **具名导入**：`import models::{Task, State}` → 直接引入当前作用域；若目标符号未标记 `pub`，报告 `E1004`；若与当前作用域已有顶层符号重名，报告 `E1002`。
- **通配符导入**：`import store::*` → 导入目标模块中全部 `pub` 符号（自动跳过私有符号）。

跨模块或跨包访问未标记 `pub` 的函数、结构体、枚举、类型别名或能力时，静态检查器统一报 `E1004`。

---

## 4. 类型系统、泛型与控制流分析

### 4.1 泛型实例化与类型推导

- 支持泛型结构体 `struct Page<T>`、泛型枚举 `enum Either<L, R>`、泛型类型别名 `type PairList<A, B> = ...` 以及泛型函数 `fn identity<T>(x: T) -> T`。
- 泛型实参个数不匹配或类型参数重复声明时分别报 `E2003` 与 `E1002`。
- 调用泛型函数或构造泛型结构体/枚举时，支持根据实参及期望类型（`expected`）自动推导类型参数；若嵌套泛型约束冲突，报告 `E2003`。
- 注意：`vitro test` 中的自动契约属性模糊测试（`SplitMix64`）仅针对非泛型具体函数执行（跳过带 `type_params` 的泛型函数）。

### 4.2 一等公民 `Fn` 类型与闭包规则

- 顶层函数与匿名闭包均作为一等公民 `Fn(P1, ...) -> R` 值处理，可赋值给变量、作为参数传入高阶函数（如 `List.map`、`List.filter`、`List.fold`、`http.serve`）或作为函数返回值返回。
- 期望类型双向推导：当闭包作为参数传给 `Fn(...) -> ...` 位置或绑定到带类型注解的 `let` 变量时，可省略闭包参数类型。
- **副作用透明传递**：若闭包体内部调用了带副作用的能力或函数，该副作用会计入其外层宿主函数的 `effects [...]` 检查中（未声明则触发 `E2001`）。

### 4.3 控制流分析（CFA）

1. **全路径确定返回（Definite Return）**：声明了非 `Unit` 返回类型的函数，其所有控制流路径（包括 `if / else` 全部分支、`match` 全部分支以及循环后的后续路径）必须都有返回值或显式 `return`；缺失 `else` 分支或仅 `while` 循环体内 `return` 均报 `E2003`。
2. **不可达代码警告（`W3002`）**：在同块内紧跟 `return`、`break`、`continue` 或全分支发散的 `if`/`match` 之后的语句或尾表达式会发出 `W3002`（`unreachable statement` / `unreachable expression`）警告。

### 4.4 `0.0.1` 完整诊断码表

| 代码 | 级别 | 含义 |
| --- | --- | --- |
| `E0001` | `error` | 词法、语法、`vitro.toml` 或 `vitro.lock` 格式错误 |
| `E1001` | `error` | 未定义符号、缺失模块文件或单文件模式下无法解析 `import` |
| `E1002` | `error` | 重复定义（顶层符号、字段、变体、参数、泛型参数或导入重名） |
| `E1003` | `error` | 检测到模块或包循环 `import` |
| `E1004` | `error` | 跨模块访问未导出（非 `pub`）的私有符号 |
| `E2001` | `error` | 调用带副作用函数/能力但未在 `effects [...]` 中声明（附 `AddEffect` 修复建议） |
| `E2002` | `error` | 非穷尽 `match`（未覆盖枚举、`Result` 或 `Option` 全部分支） |
| `E2003` | `error` | 类型不匹配、泛型实参数量错误、非全路径返回、循环外 `break`/`continue`、非法 `?`、Mock 签名不匹配 |
| `E2004` | `error` | 对未使用 `let mut` 声明的不可变绑定重新赋值 |
| `W3001` | `warning` | 声明了 `effects` 但函数体内从未调用 |
| `W3002` | `warning` | `return` / `break` / `continue` 或发散控制流之后的不可达语句或表达式 |

---

## 5. 内建函数、方法与标准能力

### 5.1 纯函数与集合/字符串方法（0 副作用）

| 归属 | 签名 | 说明 |
| --- | --- | --- |
| 全局纯函数 | `parse_int(s: String) -> Result<Int, String>` | 解析十进制整数字符串（自动去除首尾空白，失败返回 `Err`） |
| `String` | `.split(sep: String) -> List<String>` | 按分隔符切分为字符串列表 |
| `String` | `.replace(from: String, to: String) -> String` | 替换全部匹配子串 |
| `List<T>` | `.map(f: Fn(T) -> U) -> List<U>` | 映射每个元素并生成新列表 |
| `List<T>` | `.filter(pred: Fn(T) -> Bool) -> List<T>` | 过滤保留满足谓词的元素 |
| `List<T>` | `.fold(init: A, f: Fn(A, T) -> A) -> A` | 从初始值 `init` 出发左折叠归约列表 |
| `List<String>` | `.join(sep: String) -> String` | 使用分隔符拼接字符串列表（非 `List<String>` 调用报 `E2003`） |

### 5.2 标准能力

| 能力 | 方法签名 | 声明副作用 | 说明 |
| --- | --- | --- | --- |
| `env` | `env.args() -> List<String>` | `effects [env.read]` | 获取进程命令行参数列表（支持 `vitro run -- <args...>` 与 Bundle 执行传参覆写） |
| `env` | `env.get(key: String) -> Option<String>` | `effects [env.read]` | 读取环境变量 |
| `json` | `json.encode(v)` / `json.encode_pretty(v)` / `json.decode::<T>(raw)` | 无（纯函数） | 结构化 `struct` / `enum` / `List` / `Map` 编解码（支持 Turbofish `::<T>`）；另含 `parse_object` / `parse_list` / `get_str` / `get_int` / `get_bool` / `get_float` / `get_path` |
| `http` | `http.get(url)` / `http.post(url, body)` / `http.request(m, url, h, b)` / `http.serve(...)` | `effects [net.connect]` / `[net.bind]` / `[net.http]` | 支持 HTTP 与 HTTPS 客户端请求、自定义请求头及响应字典（含 `"status"`/`"body"`）；`http.serve` 每连接独立线程并发处理 |
| `sqlite` | `sqlite.{query, query_params, exec, exec_params}` | `effects [db.read]` / `[db.write]` | 嵌入式 SQLite 关系型数据库接口 |
| `pg` | `pg.{query, query_params, exec, exec_params}` | `effects [db.read]` / `[db.write]` | 纯 `std` `TcpStream` PostgreSQL Wire Protocol v3.0 客户端（Simple & Extended Query + MD5/明文认证） |
| `async_io` | `async_io.{http_get, http_post, http_request, sleep_ms, yield_now, read_text, write_text, http_serve, join_all, race, block_on}` | `effects [async.io]`（及网络/文件对应细粒度权限） | 纯 `std` 非阻塞事件反应堆 + HTTP/HTTPS 异步请求 + `Future<T>` 组合子 |
| `hash` | `hash.sha256(input: String) -> String` | 无（纯函数） | 基于纯 `std` FIPS 180-4 算法计算 64 位小写十六进制 SHA-256 摘要 |
| `task` | `task.sleep_ms(ms: Int) -> Unit` | `effects [clock.sleep]` | 休眠指定毫秒数 |
| `task` | `task.spawn(f: Fn() -> T) -> Task<T>` | `effects [task.spawn]` | 在独立 OS 线程（VM 为独立子 VM 线程）启动任务并返回句柄 |
| `task` | `task.parallel_map(items: List<T>, f: Fn(T) -> R) -> List<R>` | `effects [task.spawn]` | 按硬件并发度并行映射列表，严格保持输入顺序返回结果 |
| `Task<T>` | `.join() -> Result<T, String>` | 无（纯句柄等待） | 阻塞等待任务完成；捕获子任务 Panic 为 `Err`，第二次调用报 `"task already joined"` |
| `Channel<T>` | `Channel::new() -> Channel<T>` | 无（纯构造） | 创建线程安全的无界 FIFO 消息通道（`Mutex<VecDeque<T>> + Condvar`） |
| `Channel<T>` | `.send(val: T) -> Result<Unit, String>` | 无（通道句柄方法） | 写入队列并唤醒等待接收方；通道已关闭时返回 `Err` |
| `Channel<T>` | `.recv() -> Option<T>` / `.try_recv() -> Option<T>` / `.close() -> Unit` | 无（通道句柄方法） | `recv` 阻塞至取到消息或关闭排空返回 `None`；`try_recv` 非阻塞；`close` 关闭并唤醒全部接收方 |
| `http` | `http.serve(port: Int, max_requests: Int, handler: Fn(String, String) -> String) -> Result<Int, String>` | `effects [net.http]` | 绑定 `127.0.0.1:<port>` 并接收最多 `max_requests` 个连接，为每个连接派生 OS 线程并发执行回调，全部收尾后返回服务请求数 |
| `Future<T>` | `.is_ready() -> Bool`（配合 `fut.await` / `await fut`） | 无（纯句柄查询；`await` 需在 `async fn`/`test` 中） | 查询未来值是否已就绪；`fut.await` 挂起等待结果值 `T` |
| `async_io` | `async_io.sleep_ms(ms: Int) -> Future<Unit>` / `async_io.yield_now() -> Future<Unit>` | `effects [async.io]` | 单后台定时器反应堆异步休眠 / 让出执行权 |
| `async_io` | `async_io.read_text(path: String) -> Future<Result<String, String>>` / `write_text(path: String, content: String) -> Future<Result<Unit, String>>` | `effects [async.io]` | 异步读写文本文件 |
| `async_io` | `async_io.http_get(url: String) -> Future<Result<String, String>>` | `effects [async.io]` | 非阻塞 `TcpStream` 状态机发起 HTTP GET 请求 |
| `async_io` | `async_io.http_serve(port: Int, max_requests: Int, handler: Fn(String, String) -> String) -> Future<Result<Int, String>>` | `effects [async.io]` | 同步绑定端口并在反应堆事件循环中异步并发处理最多 `max_requests` 个 HTTP 请求 |
| `async_io` | `async_io.join_all(futures: List<Future<T>>) -> Future<List<T>>` / `race(futures: List<Future<T>>) -> Future<Result<T, String>>` | `effects [async.io]` | 事件驱动并发汇总全部 `Future` 结果 / 竞速返回首个完成值 |
| `async_io` | `async_io.block_on(future: Future<T>) -> T` | `effects [async.io]` | 在同步函数中阻塞驱动 `Future<T>` 至完成 |

> 注：原有的 `io`、`sys_clock`、`fs`、`log`、`json.{stringify_str, stringify_int, pair, object}` 与 `http.{get, respond_once}` 均完整保留；其中 `json` 与 `hash` 为纯能力方法，无需在 `effects [...]` 中声明副作用。

---

## 6. VM、Bundle 运行时、原生 AOT 与 Cargo 对齐 CLI

### 6.1 多文件 VM 运行、Bundle 打包与轨迹回放（`vitro-vm`）

- 提供 `run_program_main(&LoadedProgram)`、`run_program_main_with_args(&LoadedProgram, Option<Vec<String>>)`、`run_program_tests(&LoadedProgram, trace_dir)` 与 `replay_program_trace(trace_json, &LoadedProgram)`；
- 新增零 `rustc` 的可执行 Bundle 后端：`build_bundle_executable(program, output_path, release)` 与 `exec_bundle_file(bundle_path, prog_args)`。产物由 `#!/bin/sh` 启动头（按 `VITRO_BIN` → `PATH` 中 `vitro` → `$HOME/.vitro/bin/vitro` 解析执行器并调用 `vitro __exec "$0" "$@"`）、分隔标记 `###VITRO_BUNDLE_V1###` 与确定性 JSON 负载组成（`--release` 生成紧凑 JSON，否则为格式化 JSON），在 Unix 上自动赋予 `0o755` 可执行权限；
- 支持跨模块/跨依赖函数调用、Trait 与固有方法派发、结构体/枚举构造与模式匹配、`async fn`/`.await`/`async_io` 反应堆执行、精化类型检验、属性模糊测试（测试名格式为 `contract_fuzz::<mod_path>::<fn_name>`）以及 `mock` 覆写与离线轨迹回放。

### 6.2 可选原生 AOT 编译（`vitro-codegen`）

- 提供 `emit_program_rust(&LoadedProgram)` 与 `build_program_binary(&LoadedProgram, output_path)`（通过 `--backend native` 启用）；
- 每个 `.vt` 模块编译为独立的 `pub mod __vt_mod_<idx>_<slug>`，解析 `ImportItems::{Module, All, Named}`、跨模块类型/Trait/函数/能力/精化校验，并由根 `fn main()` 委托调用入口模块的 `main()`（支持 `async fn main()` 自动驱动等待）；
- 泛型声明根据方法体需求与用户显式 `<T: TraitA + TraitB>` 约束自动合并 Rust trait 约束及 `'static` 生命周期；含 `Fn` 或 `Future<T>` 字段的结构体跳过不兼容派生以免无法编译；
- 闭包与高阶函数降级为 `std::sync::Arc<dyn Fn(...) -> ... + Send + Sync>`，并在捕获自由变量时按值语义自动克隆，从而支持直接跨 `task.spawn`、`task.parallel_map`、`async fn` 与并发 HTTP 服务线程安全传递；`Task<T>`、`Channel<T>` 与 `Future<T>` 分别降级为基于纯 `std` 的 `VitroTask<T>`、`VitroChannel<T>` 与 `VitroFuture<T>`（配合 `__VitroTimerReactor`）。

### 6.3 Cargo 对齐 CLI 工具链与内置 LSP（`vitro-cli`，`vitro 0.0.1`）

`vitro` 提供完整的 **19 个 Cargo 对齐与开发辅助子命令**（另含隐藏内部命令 `vitro __exec <bundle_file> [args...]`）。在包含 `vitro.toml` 的目录下省略路径参数时默认作用于 `.`：

- **工程与依赖管理**：
  - `vitro new <dir>`：生成 `vitro.toml`（`version = "0.0.1"`）、`src/models.vt`、`src/main.vt` 与 `.gitignore`；
  - `vitro init [dir]`：在已有目录（默认 `.`）初始化 `vitro.toml`（`0.0.1`）与 `src/main.vt`（不覆盖已有 `src/main.vt`）；
  - `vitro add <name> --path <dir>`：校验目标目录存在 `vitro.toml`，写入 `[dependencies]` 并重新生成 `vitro.lock`；
  - `vitro remove <name>`：移除 `[dependencies]` 条目并更新 `vitro.lock`；
  - `vitro tree [--json] [path]` / `vitro metadata [--json] [path]`：查看依赖与模块导入树、包元信息与入口配置；
  - `vitro clean [path]`：清理 `target/` 构建输出目录。
- **检查、运行、测试与文档**：
  - `vitro check [--json] [path...]`、`vitro test [--json] [--trace-dir <dir>] [path...]`、`vitro replay [--json] [--source <path>] <trace.json>`；
  - `vitro run [--release] [--json] [path] [-- <args...>]`：执行 `fn main()` 并透传参数给 `env.args()`；
  - `vitro doc [-o <dir>] [path]`：从 `pub` 导出项、前置注释、签名、`effects` 与契约生成 Markdown API 文档至 `target/doc/`（或 `-o <dir>`）。
- **构建、安装与语义编辑**：
  - `vitro build [--release] [--backend bundle|native] [--emit-rust] [-o <output>] [path]`：默认 `--backend bundle`（零 `rustc`），工程默认输出到 `target/debug/<pkg>` 或 `target/release/<pkg>`（`--release`）；
  - `vitro install [--backend bundle|native] [--root <dir>] [path]` / `vitro uninstall [--root <dir>] <name>`：安装或卸载产物至 `<root>/bin/<name>`（默认 `$HOME/.vitro`）；
  - `vitro fmt [--check] [path...]`、`vitro query [--json] [--impact] [path] [symbol]`、`vitro edit [--json] <add-effect|replace-fn|add-variant> [--dry-run] <file.vt> <target> <value>`；
  - `vitro lsp [--stdio]`：纯 `std` JSON-RPC 2.0（`Content-Length` 帧封装）语言服务器，提供实时诊断、`hover`、跨模块 `definition`、`documentSymbol`、点号能力补全、`formatting` 与 `E2001` 一键 `codeAction`。
