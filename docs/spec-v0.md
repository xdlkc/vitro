# Vitro v0.1 语言规范（Phase 0 / Phase 1）

本文档定义 **Vitro v0.1** 的核心架构决策、最小语言内核语法、静态类型与副作用检查规则，以及面向 AI Coding Agent 的机器原生 JSON 诊断协议。

---

## 1. 四项核心架构决策

1. **编译器宿主语言：Rust（Edition 2024，零第三方运行时依赖）**
   - Rust 具备强代数类型、模式匹配、精细的内存与并发控制能力，适合编写高可靠词法/语法分析器、增量静态检查器，以及后续接入 Cranelift/Wasmtime 后端。
   - v0.1 前端实现（`vitro-syntax`、`vitro-check`、`vitro-cli`）坚持**零外部 crate 依赖**，保证离线环境毫秒级增量构建与极简分发体积。

2. **内存模型：默认不可变值语义 + 显式局部可变性（`let mut`）**
   - 与 Rust 不同，Vitro v0 不要求开发者或 Agent 手写生命周期标注（`'a`），也不要求日常业务代码中遍地使用复杂智能指针。
   - 默认采用可预测的值语义与词法局部可变性（`let mut`），将编译期心智负担聚焦在**副作用边界、代数类型与业务契约**上；底层运行时可采用写时复制（CoW）/引用计数或 Arena 优化，显式底层控制留待 Phase 3 性能关键块按需引入。

3. **执行后端策略：VM 沙箱先行，Cranelift 在后**
   - **Phase 1（当前）**：增量静态前端 + 结构化 JSON 诊断（`vitro check --json`）+ 编译器索引查询（`vitro query`）。
   - **Phase 2**：确定性能力注入解释器 / 字节码 VM（`vitro test`、`vitro replay`），天然支持记录/Mock 外部能力并在失败时回放最小状态快照。
   - **Phase 3**：基于 Cranelift 的原生机器码生成（优先追求极速编译以维持 Agent 迭代闭环）与电池齐全的后端标准库。

4. **v0 最小语言内核（刻意做减法）**
   - **包含**：`module`、`capability`、带精化约束的 `type` 别名、`struct`、`enum`（单元/元组/结构体变体）、`fn`（含 `effects [...]`、`requires`、`ensures`）、`let` / `let mut`、赋值、`if / else`、穷尽 `match`、`return`、错误传播 `?`、内建 `Option<T>` / `Result<T, E>` / `List<T>` / `Map<K, V>`。
   - **暂不包含**：宏系统、继承、隐式类型转换、`null`、全局隐式可变状态、高阶泛型体操与复杂异步运行时。

---

## 2. v0 核心语法概览（`.vt`）

### 2.1 模块与顶层声明

每个 `.vt` 文件以模块声明开头，包含能力声明、类型别名、结构体、枚举与函数：

```text
Module      := "module" Path Item*
Path        := Ident ( "::" Ident )*

Item        := CapabilityDecl
             | TypeAliasDecl
             | StructDecl
             | EnumDecl
             | FnDecl
```

### 2.2 `capability` 声明

所有外部 I/O、数据库、时钟、日志、KV 与存储操作必须通过 `capability` 显式声明，消除隐藏全局状态：

```text
CapabilityDecl := "capability" Ident "{" CapMethod* "}"
CapMethod      := "fn" Ident "(" ParamList? ")" ( "->" TypeExpr )? EffectsClause? ";"?
```

### 2.3 `type`、`struct` 与 `enum`

```text
TypeAliasDecl  := "type" Ident "=" TypeExpr ( "(" Expr ")" )? ";"?
StructDecl     := "struct" Ident "{" FieldList? "}"
EnumDecl       := "enum" Ident "{" VariantList? "}"

Variant        := Ident
                | Ident "(" TypeList ")"
                | Ident "{" FieldList? "}"
```

### 2.4 函数与契约（`effects` / `requires` / `ensures`）

```text
FnDecl         := "fn" Ident "(" ParamList? ")" ( "->" TypeExpr )?
                  EffectsClause?
                  ( "requires" Expr )*
                  ( "ensures" Expr )*
                  Block

EffectsClause  := "effects" "[" ( EffectRef ( "," EffectRef )* ","? )? "]"
EffectRef      := Ident ( "." Ident )?
```

- `effects [...]` 声明函数允许调用的副作用集合（如 `[db.read, db.write, clock.now]`）。
- `requires <expr>` 为前置条件（参数在作用域内，类型必须为 `Bool`）。
- `ensures <expr>` 为后置条件，支持闭包形式 `|res| <expr>`（`res` 绑定为函数返回类型，闭包体类型必须为 `Bool`）。

### 2.5 语句、表达式与模式

- **语句**：`let [mut] ident [: Type] = expr`、`ident = expr`、`return [expr]`、表达式语句（分号可选）。
- **表达式**：整数字面量（支持 `_` 分隔符）、浮点字面量、字符串字面量、布尔字面量、列表字面量 `[a, b]`、结构体字面量 `Type { field: val }`、范围 `a..b` / `a..=b`、二元与一元运算、函数/方法调用、字段访问、错误传播 `expr?`、`if / else`、块表达式、`match` 表达式、单参数/多参数闭包 `|x| expr`。
- **模式（Pattern）**：通配符 `_`、变量绑定 `ident`、字面量、变体模式 `Enum::Variant` / `Ok(x)` / `Err(e)` / `Some(v)` / `None`、结构体变体模式 `Enum::Variant { field, .. }` 或 `Enum::Variant { a: pat }`。

---

## 3. 内建类型系统

| 类型 | 说明 |
| --- | --- |
| `Int` | 64 位有符号整数 |
| `Float` | 64 位双精度浮点数 |
| `Bool` | 布尔值（`true` / `false`） |
| `String` | UTF-8 字符串 |
| `Unit` | 空值类型（`()`，无显式返回类型时的默认返回类型） |
| `Option<T>` | 可选值（变体 `Some(T)`、`None`），替代 `null` |
| `Result<T, E>` | 显式可恢复结果（变体 `Ok(T)`、`Err(E)`），支持 `?` 传播 |
| `List<T>` | 顺序列表 |
| `Map<K, V>` | 键值映射 |

精化类型别名（如 `type Money = Int(1..=1_000_000_00)`）在 Phase 1 静态检查中透明解析为其底层基础类型（`Int`），同时保留名称与约束表达式供索引查询及 Phase 2 契约引擎验证。

---

## 4. 静态诊断错误码与 JSON 协议

### 4.1 错误与警告码

| 代码 | 级别 | 含义 |
| --- | --- | --- |
| `E0001` | `error` | 词法或语法错误（`SyntaxError`） |
| `E1001` | `error` | 未定义的符号（变量、函数、能力、类型、字段或变体） |
| `E1002` | `error` | 同一模块作用域内的重复定义 |
| `E2001` | `error` | 副作用逃逸：调用了带副作用的能力或函数，但当前函数签名 `effects [...]` 中缺失该声明（附带自动修复建议 `AddEffect`） |
| `E2002` | `error` | 非穷尽 `match`：未覆盖枚举、`Result` 或 `Option` 的全部变体，并列出缺失变体名称 |
| `E2003` | `error` | 类型不匹配、参数个数不匹配或 `?` 运算符使用上下文非法 |
| `E2004` | `error` | 尝试对不可变绑定（未使用 `let mut`）重新赋值 |
| `W3001` | `warning` | 函数签名中声明了 `effects`，但函数体中从未实际使用 |

### 4.2 `vitro check --json` 输出结构

```json
{
  "schema_version": "0.1",
  "ok": false,
  "files_checked": 1,
  "error_count": 1,
  "warning_count": 0,
  "diagnostics": [
    {
      "code": "E2001",
      "severity": "error",
      "file": "examples/ledger.vt",
      "span": {
        "start": 420,
        "end": 441,
        "line": 28,
        "col": 17,
        "end_line": 28,
        "end_col": 38
      },
      "message": "function `transfer` invokes effect `db.write`, which is not declared in its `effects [...]` clause",
      "hint": "Add `db.write` to the `effects [...]` list of `transfer`.",
      "fix": {
        "kind": "add_effect",
        "target_fn": "transfer",
        "effect": "db.write"
      }
    }
  ]
}
```
