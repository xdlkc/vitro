# Vitro v1.0 语言规范（Language Specification）

本文档定义 **Vitro v1.0** 的完整语言语法、类型与副作用系统、内建库与标准能力、精化与契约验证机制、确定性沙箱 VM 与轨迹回放、原生 AOT 编译、AST 级语义编辑协议，以及完整 CLI 工具链。

> 早期 Phase 0/1 原型规范见 [spec-v0.md](./spec-v0.md)。

---

## 1. 架构概览与工作区 Crate 划分

Vitro v1.0 编译器与工具链基于 **Rust（Edition 2024，Resolver 3，零外部 crate 依赖）** 实现，全部 6 个工作区 crate 均仅依赖 Rust 标准库（`std`）：

| Crate | 职责 |
| --- | --- |
| `vitro-syntax` | 词法分析器（`lex`）、行列 `Span` 索引、AST、递归下降解析器（`parse_module`）与规范格式化器（`format_module`） |
| `vitro-check` | 静态类型、副作用边界、可变性、循环控制流与穷尽 `match` 检查器；符号与影响面查询（`query_module`、`query_impact`） |
| `vitro-vm` | 确定性沙箱解释器（`run_main`、`run_function`）、测试与 `SplitMix64` 契约模糊测试器（`run_tests`）及轨迹回放器（`replay_trace`） |
| `vitro-codegen` | Rust 源码生成（`emit_rust`）与调用 `rustc --edition 2024 -O` 生成独立原生可执行文件（`build_native_binary`） |
| `vitro-edit` | 基于 AST 的语义编辑与规范化重排协议（`format_source`、`apply_add_effect`、`replace_fn_body`、`add_enum_variant`） |
| `vitro-cli` | `vitro` 命令行入口，集成 `check`、`query`、`run`、`test`、`replay`、`build`、`fmt`、`edit` 8 个子命令 |

---

## 2. 词法与语法规范（`.vt`）

### 2.1 关键字

```text
module  capability  type  struct  enum  fn  effects  requires  ensures
let  mut  if  else  match  while  for  in  break  continue  return
test  mock  true  false
```

- 注释：支持 `//` 单行注释。
- 整数字面量支持下划线分隔符（如 `1_000_000_00`）；浮点字面量格式为 `1.0`、`3.14`；字符串支持 `\n`、`\r`、`\t`、`\\`、`\"` 转义。
- `module` 头部路径支持 `Ident ( "::" Ident )*`（兼容 `module test::...` 命名空间）。

### 2.2 顶层声明

```text
Module         := "module" Path Item*
Item           := CapabilityDecl
                | TypeAliasDecl
                | StructDecl
                | EnumDecl
                | FnDecl
                | TestDecl
                | MockDecl

CapabilityDecl := "capability" Ident "{" CapMethod* "}"
CapMethod      := "fn" Ident "(" ParamList? ")" ( "->" TypeExpr )? EffectsClause? ";"?

TypeAliasDecl  := "type" Ident "=" TypeExpr ( "(" Expr ")" )? ";"?
StructDecl     := "struct" Ident "{" FieldList? "}"
EnumDecl       := "enum" Ident "{" VariantList? "}"

FnDecl         := "fn" Ident "(" ParamList? ")" ( "->" TypeExpr )?
                  EffectsClause?
                  ( "requires" Expr )*
                  ( "ensures" Expr )*
                  Block

TestDecl       := "test" StringLit Block
MockDecl       := "mock" Ident "{" FnDecl* "}"
```

### 2.3 语句与表达式

- **语句（`Stmt`）**：
  - `let [mut] ident [: TypeExpr] = Expr`
  - `ident = Expr`（仅限 `let mut` 声明的可变绑定，否则报错 `E2004`）
  - `return [Expr]`
  - `mock Ident { FnDecl* }`（块内局部 Mock，作用域内覆盖模块级 Mock，后声明优先）
  - 表达式语句（分号 `;` 可选）
- **控制流与表达式（`Expr`）**：
  - `if cond { ... } [else if ... | else { ... }]`
  - `match scrutinee { Pattern => Expr, ... }`
  - `while cond { ... }`（条件表达式禁止无括号顶层结构体字面量，`allow_struct_lit = false`）
  - `for ident in iter { ... }`（可迭代对象同样禁用裸结构体字面量；支持 `List<T>` 与 `Range`）
  - `break` / `continue`（仅允许出现在 `while` / `for` 循环体内，循环外使用或跨嵌套 `mock` 函数边界均报 `E2003`）
  - 索引访问：`expr[index]`（支持链式索引与后缀操作）
  - 错误传播：`expr?`（作用于 `Result<T, E>` 或 `Option<T>`）
  - 范围：`start..end`、`start..=end`、`start..`、`..end`
  - 闭包：`|x| expr`、`|a, b| expr`
  - 列表字面量：`[e1, e2, ...]`；结构体字面量：`Type { field: val, ... }`

### 2.4 规范格式化（Canonical Formatting）

`vitro_syntax::format_module`（CLI 入口为 `vitro fmt`）为 AST 提供唯一确定且幂等的规范输出（`format(format(x)) == format(x)`）：

- 统一 2 空格缩进；
- 顶层声明间保留 1 个空行，文件末尾保留换行符；
- 自动根据运算符优先级补充必要括号，确保重新解析后 AST 结构完全一致；
- 长函数签名与含契约函数按规范多行排版。

---

## 3. 类型系统、内建库与标准能力

### 3.1 基础与复合类型

| 类型 | 语义说明 |
| --- | --- |
| `Int` | 64 位有符号整数（`i64`） |
| `Float` | 64 位双精度浮点数（`f64`） |
| `Bool` | 布尔值（`true` / `false`） |
| `String` | UTF-8 字符串 |
| `Unit` | 单元类型 `()`（函数省略 `->` 时的默认返回类型） |
| `Option<T>` | 可选值：`Some(T)`、`None` |
| `Result<T, E>` | 可恢复结果：`Ok(T)`、`Err(E)` |
| `List<T>` | 有序列表（值语义） |
| `Map<K, V>` | 有序键值映射（值语义） |
| `Range` | 整数范围（`a..b` / `a..=b`），可用于 `for` 循环及精化约束 |

索引类型规则：
- `List<T>[Int]` 返回 `T`；
- `Map<K, V>[K]` 返回 `Option<V>`。

### 3.2 内建纯函数与集合/字符串方法（零副作用）

- **全局纯函数**：
  - `assert(cond: Bool, msg: String) -> Unit`
  - `to_string(x) -> String`（接受 `Int`、`Float`、`Bool`、`String`）
  - `min(a: Int, b: Int) -> Int`
  - `max(a: Int, b: Int) -> Int`
- **`String` 操作与方法**：
  - `String + String -> String`（字符串拼接）
  - `.len() -> Int`
  - `.contains(s: String) -> Bool`
  - `.starts_with(s: String) -> Bool`
  - `.trim() -> String`
  - `.to_upper() -> String`
  - `.to_lower() -> String`
- **`List<T>` 方法**：
  - `.len() -> Int`
  - `.is_empty() -> Bool`
  - `.get(i: Int) -> Option<T>`
  - `.push(v: T) -> List<T>`
- **`Map<K, V>` 构造与方法**：
  - `Map::new() -> Map<K, V>`
  - `.get(k: K) -> Option<V>`
  - `.set(k: K, v: V) -> Map<K, V>`
  - `.remove(k: K) -> Map<K, V>`
  - `.contains_key(k: K) -> Bool`
  - `.len() -> Int`

### 3.3 内建标准能力（隐式注册，可被显式 `capability` 扩展或覆写）

| 能力 | 方法签名 | 声明副作用 |
| --- | --- | --- |
| `io` | `println(msg: String) -> Unit` | `effects [io.write]` |
| `sys_clock` | `now_ms() -> Int` | `effects [clock.now]` |
| `fs` | `read_text(path: String) -> Result<String, String>` | `effects [fs.read]` |
| `fs` | `write_text(path: String, content: String) -> Result<Unit, String>` | `effects [fs.write]` |
| `fs` | `exists(path: String) -> Bool` | `effects [fs.read]` |
| `log` | `info(event: String, detail: String) -> Unit` | `effects [log.write]` |
| `log` | `warn(event: String, detail: String) -> Unit` | `effects [log.write]` |
| `json` | `stringify_str(s: String) -> String`、`stringify_int(n: Int) -> String`、`pair(k: String, v: String) -> String`、`object(pairs: List<String>) -> String` | 无（纯函数，0 副作用） |
| `http` | `get(url: String) -> Result<String, String>`、`respond_once(port: Int, status: Int, body: String) -> Result<String, String>` | `effects [net.http]` |

---

## 4. 精化类型、契约、Mock 与测试

### 4.1 静态检查与错误码

| 错误码 | 级别 | 含义 |
| --- | --- | --- |
| `E0001` | `error` | 词法或语法错误 |
| `E1001` | `error` | 未定义符号（变量、函数、能力、类型、字段、变体或 Mock 目标） |
| `E1002` | `error` | 重复定义（顶层符号、字段、变体、参数或重复 Mock 方法） |
| `E2001` | `error` | 副作用未声明（调用带副作用函数/能力但未在 `effects [...]` 中声明，附 `AddEffect` 修复建议） |
| `E2002` | `error` | 非穷尽 `match`（未覆盖枚举、`Result` 或 `Option` 全部分支） |
| `E2003` | `error` | 类型不匹配、参数/索引类型错误、`break`/`continue` 在循环外使用、非法 `?`、Mock 签名不匹配 |
| `E2004` | `error` | 对不可变绑定重新赋值 |
| `W3001` | `warning` | 声明了副作用但函数体内未调用 |

### 4.2 运行时精化与契约检查

- **精化类型别名**：`type Money = Int(1..=1_000_000_00)`、`type AccountId = String(len == 16)`、`type NonNeg = Int(value >= 0)` 均在函数入口参数与返回值边界进行运行时验证（VM 与原生 AOT 二进制均强制检查）。
- **`requires` / `ensures`**：进入函数体前验证所有 `requires`，函数返回（含显式 `return`、`?` 早退与尾表达式）时将返回值绑定到 `ensures |res| ...` 进行验证。
- **`test` 与 `mock`**：
  - `test "name" { ... }` 块免除 `effects [...]` 声明限制，可直接调用带副作用函数、内建能力与内联 `mock`；
  - `mock <cap> { fn ... }` 在静态期校验目标能力存在且方法签名兼容，在 VM 中按“模块级最后定义生效 → 测试内联覆盖”的规则确定性接管能力调用。

---

## 5. 确定性 VM、契约模糊测试与轨迹回放

- **`vitro run <file.vt>`**：先执行静态检查，随后在 VM 实时模式执行 `fn main()`，输出捕获的 `stdout`、结构化 `logs` 与返回值。
- **`vitro test [--json] [--trace-dir <dir>] <path...>`**：
  1. 执行模块内全部 `test "..." { ... }` 单元测试；
  2. 对纯函数或能力已被完整 Mock 的带契约/精化参数函数，使用确定性 `SplitMix64` PRNG 自动运行 **24 轮**属性模糊测试（`contract_fuzz::<fn_name>`），生成满足精化与 `requires` 的输入并验证 `ensures`；
  3. 录制每次能力调用事件（`seq`、`capability`、`method`、`args`、`result`），在指定 `--trace-dir` 或测试失败时生成标准 `TraceDocument` JSON（`schema_version: "0.1"`）。
- **`vitro replay [--json] [--source <file.vt>] <trace.json>`**：读取录制轨迹并在 **Replay 模式**下重放执行，不接触真实文件系统、时钟或网络；若代码行为或参数序列发生偏移，立即报告 `TraceMismatch`。

---

## 6. 原生 AOT 编译（`vitro-codegen`）

`vitro build [--emit-rust] [-o <output>] <file.vt>` 将已通过静态检查的 `.vt` 模块转译为自包含 Rust（Edition 2024）源码，并调用本地 `rustc --edition 2024 -O` 生成独立原生二进制文件：

- 自动生成精化类型校验器、`requires`/`ensures` 断言、值语义 `List`/`Map`/结构体/枚举实现以及标准能力运行时（`io`、`sys_clock`、`fs`、`log`、`json`、`http`）；
- 编译产物自动忽略仅用于 VM 沙箱的 `test` 与 `mock` 声明；
- 当 `fn main() -> Result<Unit, String>` 返回 `Err(msg)` 或契约/精化失败时，原生二进制打印错误并以非零状态码退出。

---

## 7. AST 级语义编辑与影响面查询

- **`vitro query [--json] [--impact] <file.vt> [symbol]`**：
  - 默认输出符号列表、精确签名、`effects`、`contracts`、`members` 及 `impact` 引用列表；
  - `--impact <symbol>` 单独输出调用或引用该符号（函数、结构体、枚举、类型别名、能力或 `cap.effect`）的全部顶层条目，供 Agent 在重构前评估影响范围。
- **`vitro edit [--json] <op> [--dry-run] ...`**：
  - `add-effect <file.vt> <fn_name> <effect>`：幂等添加声明副作用；
  - `replace-fn <file.vt> <fn_name> <new_body>`：解析并替换目标函数体（校验单函数体边界，防止注入多个顶层项）；
  - `add-variant <file.vt> <enum_name> <variant_decl>`：向枚举追加单元/元组/结构体变体并立即重跑 `vitro-check`（如触发未穷尽 `match` 会立即返回 `E2002` 诊断）；
  - 所有编辑均自动通过 `format_module` 规范化输出并重跑完整静态检查。
