# Vitro v2 语言规范（Rust-2010 实用里程碑）

本文档定义 **Vitro v2** 在 [Vitro v1.0 规范](./spec-v1.md) 基础上的语言特性、多文件模块工程、泛型与闭包类型系统、控制流分析（CFA）、保留注释格式化以及标准库扩展。

> 早期规范参见 [spec-v0.md](./spec-v0.md) 与 [spec-v1.md](./spec-v1.md)。

---

## 1. 里程碑定位与核心升级

Vitro v2 对标 **Rust 2010 实用工程里程碑**，在保留 v1.0“零隐式魔法、显式副作用、一等契约、确定性沙箱、纯 `std` 零外部依赖”的基础上，补齐构建真实多文件后端服务所需的工程抽象能力：

1. **多文件工程与可见性边界**：引入 `vitro.toml` 清单、`import` 语句、`pub` 导出修饰符，以及循环导入检测（`E1003`）与私有符号访问检查（`E1004`）。
2. **自定义泛型**：`struct`、`enum`、`type` 别名与 `fn` 支持类型参数列表 `<T, U>` 与调用点自动类型推导，并在原生代码生成期按需推导 Rust trait 约束。
3. **一等公民函数类型与闭包**：引入 `Fn(A, B) -> R` 类型语法，支持零参闭包 `|| expr`、带类型参数闭包 `|x: Int| expr`、块体闭包 `|x| { ... }` 以及词法环境捕获；高阶函数与函数值可自由传递与返回。
4. **控制流分析（CFA）**：新增全路径确定返回检查（`E2003`）与不可达代码警告（`W3002`）。
5. **保留注释的幂等格式化**：词法器与格式化器（`vitro fmt` / `vitro edit`）完整保留 `//` 单行注释与行尾注释，同时保持 `format(format(x)) == format(x)` 的幂等性。
6. **v2 标准库与集合高阶方法**：新增 `List.{map, filter, fold, join}`、`String.{split, replace}`、`parse_int`、`env.{args, get}`、`json.{parse_object, get_str, get_int}`、`hash.sha256`、`task.sleep_ms` 与 `http.serve`。
7. **脚手架与多文件 CLI 贯通**：新增 `vitro new <dir>` 命令；`check`、`query`、`run`、`test`、`replay`、`build`、`fmt` 全面支持 `vitro.toml` 工程目录与跨文件 `import` 图。

---

## 2. 词法、语法与格式化更新

### 2.1 新增关键字

在 v1.0 关键字集合基础上新增：

```text
import  pub
```

完整关键字列表：

```text
module  import  pub  capability  type  struct  enum  fn
effects  requires  ensures  let  mut  if  else  match
while  for  in  break  continue  return  test  mock  true  false
```

### 2.2 顶层导入与可见性语法

```text
Item           := ImportDecl
                | "pub"? CapabilityDecl
                | "pub"? TypeAliasDecl
                | "pub"? StructDecl
                | "pub"? EnumDecl
                | "pub"? FnDecl
                | TestDecl
                | MockDecl

ImportDecl     := "import" Path ( "::" "*" | "::" "{" IdentList "}" )? ";"?
TypeParams     := "<" Ident ( "," Ident )* ","? ">"

TypeAliasDecl  := "type" Ident TypeParams? "=" TypeExpr ( "(" Expr ")" )? ";"?
StructDecl     := "struct" Ident TypeParams? "{" FieldList? "}"
EnumDecl       := "enum" Ident TypeParams? "{" VariantList? "}"
FnDecl         := "fn" Ident TypeParams? "(" ParamList? ")" ( "->" TypeExpr )?
                  EffectsClause?
                  ( "requires" Expr )*
                  ( "ensures" Expr )*
                  Block
```

- `test` 仅作为关键字保留在顶层 `TestDecl` 与模块路径段中（例如 `module test::...` 合法）。
- `pub` 可修饰 `capability`、`type`、`struct`、`enum`、`fn`，未加 `pub` 的顶层符号默认仅在当前模块内可见（模块私有）。

### 2.3 一等函数类型与闭包语法

```text
TypeExpr       := "Fn" "(" TypeList? ")" ( "->" TypeExpr )?
                | Path ( "<" TypeList ">" )?

ClosureExpr    := "||" Expr
                | "|" ClosureParamList "|" Expr
ClosureParam   := Ident ( ":" TypeExpr )?
```

- `Fn(A, B)` 省略 `->` 时默认返回类型为 `Unit`。
- 闭包支持隐式推断参数类型（`|x| x + 1`）、显式参数类型注解（`|x: Int| x + 1`）、多参数（`|a, b| a + b`）、零参数（`|| 42`）以及语句块体（`|n| { io.println(to_string(n)); n > 0 }`）。

### 2.4 保留注释的规范格式化

- `vitro_syntax` 新增 `Comment { text: String, span: Span }` 与 `lex_with_comments` / `Parser::new_with_comments`（保留原有 `lex` / `Parser::new` 兼容接口）。
- `format_module` 在保持 2 空格缩进、运算符优先级自动加括号与文件尾换行规范的前提下，将独立行注释和行尾 `//` 注释精确归位到对应声明、字段、变体、语句、契约及匹配分支周围，仍严格满足 `format(format(x)) == format(x)`。
- `vitro edit` 的 `apply_add_effect`、`replace_fn_body`、`add_enum_variant` 均适配注释保留，确保语义编辑后不丢失或串位注释。

---

## 3. 多文件工程、可见性与模块解析

### 3.1 `vitro.toml` 项目清单

多文件 Vitro 工程在根目录放置 `vitro.toml`：

```toml
[package]
name = "task_hub"
version = "0.1.0"
entry = "src/main.vt"
```

- `[package]` 节与 `name` 字段为必填；缺失 `[package]`、缺失 `name` 或语法格式错误均报告 `E0001`。
- `version` 默认 `"0.1.0"`，`entry` 默认 `"src/main.vt"`。

### 3.2 模块解析规则（`load_program`）

当向 `check`、`run`、`test`、`build` 等命令传入工程目录、`vitro.toml` 或入口 `.vt` 文件时：

1. 若存在 `vitro.toml`，以 `<root>/src/` 与入口文件所在目录作为模块搜索根；若以包名作为 `import` 首段（如 `import task_hub::models`），会自动剥离包名前缀查找 `src/models.vt` 或 `src/models/mod.vt`。
2. 若无 `vitro.toml`，支持基于 `src/main.vt`、`main.vt` 或相邻兄弟 `.vt` 文件解析 `import`。
3. 深度优先遍历加载全部依赖模块；若检测到环形 `import` 依赖，在导入点报告 `E1003`（`cyclic import detected`）。

### 3.3 导入形式与可见性错误

Vitro v2 支持三种 `import` 形式：

- **模块导入**：`import models` → 通过限定路径访问公开符号：`models::Task`、`models::make_task(...)`、`models::State::Done`、`models::repo.save(...)`。
- **具名导入**：`import models::{Task, State}` → 直接引入当前作用域；若目标符号未标记 `pub`，报告 `E1004`；若与当前作用域已有顶层符号重名，报告 `E1002`。
- **通配符导入**：`import store::*` → 导入目标模块中全部 `pub` 符号（自动跳过私有符号）。

跨模块访问未标记 `pub` 的函数、结构体、枚举、类型别名或能力时，静态检查器统一报 `E1004`。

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

### 4.4 v2 完整诊断码表

| 代码 | 级别 | 含义 |
| --- | --- | --- |
| `E0001` | `error` | 词法、语法或 `vitro.toml` 格式错误 |
| `E1001` | `error` | 未定义符号、缺失模块文件或单文件模式下无法解析 `import` |
| `E1002` | `error` | 重复定义（顶层符号、字段、变体、参数、泛型参数或导入重名） |
| `E1003` | `error` | 检测到模块循环 `import` |
| `E1004` | `error` | 跨模块访问未导出（非 `pub`）的私有符号 |
| `E2001` | `error` | 调用带副作用函数/能力但未在 `effects [...]` 中声明（附 `AddEffect` 修复建议） |
| `E2002` | `error` | 非穷尽 `match`（未覆盖枚举、`Result` 或 `Option` 全部分支） |
| `E2003` | `error` | 类型不匹配、泛型实参数量错误、非全路径返回、循环外 `break`/`continue`、非法 `?`、Mock 签名不匹配 |
| `E2004` | `error` | 对未使用 `let mut` 声明的不可变绑定重新赋值 |
| `W3001` | `warning` | 声明了 `effects` 但函数体内从未调用 |
| `W3002` | `warning` | `return` / `break` / `continue` 或发散控制流之后的不可达语句或表达式 |

---

## 5. v2 新增内建函数、方法与标准能力

### 5.1 新增纯函数与集合/字符串方法（0 副作用）

| 归属 | 签名 | 说明 |
| --- | --- | --- |
| 全局纯函数 | `parse_int(s: String) -> Result<Int, String>` | 解析十进制整数字符串（自动去除首尾空白，失败返回 `Err`） |
| `String` | `.split(sep: String) -> List<String>` | 按分隔符切分为字符串列表 |
| `String` | `.replace(from: String, to: String) -> String` | 替换全部匹配子串 |
| `List<T>` | `.map(f: Fn(T) -> U) -> List<U>` | 映射每个元素并生成新列表 |
| `List<T>` | `.filter(pred: Fn(T) -> Bool) -> List<T>` | 过滤保留满足谓词的元素 |
| `List<T>` | `.fold(init: A, f: Fn(A, T) -> A) -> A` | 从初始值 `init` 出发左折叠归约列表 |
| `List<String>` | `.join(sep: String) -> String` | 使用分隔符拼接字符串列表（非 `List<String>` 调用报 `E2003`） |

### 5.2 新增与扩展标准能力

| 能力 | 方法签名 | 声明副作用 | 说明 |
| --- | --- | --- | --- |
| `env` | `env.args() -> List<String>` | `effects [env.read]` | 获取进程命令行参数列表 |
| `env` | `env.get(key: String) -> Option<String>` | `effects [env.read]` | 读取环境变量 |
| `json` | `json.parse_object(raw: String) -> Result<Map<String, String>, String>` | 无（纯函数） | 递归下降解析 JSON 对象并展平标量/嵌套片段为字符串映射 |
| `json` | `json.get_str(raw: String, key: String) -> Option<String>` | 无（纯函数） | 从 JSON 对象字符串提取顶层字符串字段 |
| `json` | `json.get_int(raw: String, key: String) -> Option<Int>` | 无（纯函数） | 从 JSON 对象字符串提取顶层整数字段 |
| `hash` | `hash.sha256(input: String) -> String` | 无（纯函数） | 基于纯 `std` FIPS 180-4 算法计算 64 位小写十六进制 SHA-256 摘要 |
| `task` | `task.sleep_ms(ms: Int) -> Unit` | `effects [clock.sleep]` | 休眠指定毫秒数 |
| `http` | `http.serve(port: Int, max_requests: Int, handler: Fn(String, String) -> String) -> Result<Int, String>` | `effects [net.http]` | 绑定 `127.0.0.1:<port>` 并按顺序处理最多 `max_requests` 个 HTTP 请求，回调入参为 `(method, path)`，返回实际服务请求数 |

> 注：原有的 `io`、`sys_clock`、`fs`、`log`、`json.{stringify_str, stringify_int, pair, object}` 与 `http.{get, respond_once}` 均完整保留；其中 `json` 与 `hash` 为纯能力方法，无需在 `effects [...]` 中声明副作用。

---

## 6. VM、原生 AOT 与 CLI 工具链扩展

### 6.1 多文件 VM 运行、测试与轨迹回放（`vitro-vm`）

- 新增 `run_program_main(&LoadedProgram)`、`run_program_tests(&LoadedProgram, trace_dir)` 与 `replay_program_trace(trace_json, &LoadedProgram)`；
- 支持跨模块函数调用、跨模块结构体/枚举构造与模式匹配、跨模块精化类型检验与属性模糊测试（测试名格式为 `contract_fuzz::<mod_path>::<fn_name>`）以及跨模块 `mock` 覆写与离线轨迹回放。

### 6.2 多文件原生 AOT 编译（`vitro-codegen`）

- 新增 `emit_program_rust(&LoadedProgram)` 与 `build_program_binary(&LoadedProgram, output_path)`；
- 每个 `.vt` 模块编译为独立的 `pub mod __vt_mod_<idx>_<slug>`，解析 `ImportItems::{Module, All, Named}`、跨模块类型/函数/能力/精化校验，并由根 `fn main()` 委托调用入口模块的 `main()`；
- 泛型声明根据方法体需求自动推导 `Clone`、`PartialEq`、`PartialOrd`、`Ord` 等约束；含 `Fn` 字段的结构体跳过 `Debug`/`PartialEq` 派生以免无法编译；
- 闭包与高阶函数降级为 `std::rc::Rc<dyn Fn(...) -> ...>`，并在捕获自由变量时按值语义自动克隆。

### 6.3 CLI 命令扩展（`vitro-cli`）

`vitro` 在 v2 提供完整的 **9 个子命令**：

- `check`、`query`、`run`、`test`、`replay`、`build`、`fmt`、`edit` 全部支持多文件工程与单文件模块（`check`/`test`/`fmt` 传目录时自动识别 `vitro.toml` 子工程与独立 `.vt` 文件）；
- 新增 `vitro new <dir>`，用于快速初始化包含 `vitro.toml`、`src/models.vt` 与 `src/main.vt` 的标准多文件工程骨架。
