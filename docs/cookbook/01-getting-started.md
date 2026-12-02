# 第 1 章：环境准备、Hello Vitro 与 Cargo 对齐工具链

本章带你完成一次性 `vitro` 工具链安装，编写并运行第一个 `.vt` 程序，使用 `vitro new` / `vitro init` 初始化多文件工程，并熟悉 **Vitro 0.0.1** 的全部 18 个 Cargo 对齐 CLI 子命令。

---

## 1.1 一次性安装 `vitro`（自举说明）

Vitro 底层编译器与确定性 VM 由 **Rust（Edition 2024，Resolver 3，纯 `std` 零外部依赖）** 编写，但 **Rust 仅仅是编译器本身的自举宿主语言**。安装完成后，`vitro` 是一个完全独立的 Cargo 对齐工具链——其默认的 `vitro build`（`--backend bundle`）在构建和运行阶段都**不需要调用 `rustc`**，仅在显式指定 `--backend native` 生成原生机器码时才会用到 `rustc`。

首次从源码安装 `vitro` 只需执行一次以下步骤：

```bash
export PATH="$HOME/.cargo/bin:$PATH"
cd /path/to/vitro

# 1. 验证自举工作区测试全部通过
cargo test --workspace

# 2. 编译安装独立的 vitro 可执行文件，并放置到 $HOME/.vitro/bin
cargo install --path crates/vitro-cli --force
mkdir -p "$HOME/.vitro/bin" && cp "$HOME/.cargo/bin/vitro" "$HOME/.vitro/bin/vitro"
export PATH="$HOME/.vitro/bin:$PATH"

# 3. 验证版本
vitro --version
# vitro 0.0.1
```

---

## 1.2 Hello Vitro：第一个 `.vt` 程序

每个 `.vt` 文件都以 `module <path>` 声明开头，后面是类型、能力、函数与测试。下面是一个完整的、包含纯函数、显式副作用以及内嵌单元测试的 Hello Vitro 示例：

```vitro
module cookbook::ch01_hello

fn format_banner(name: String, round: Int) -> String {
  "Hello, " + name + "! (round #" + to_string(round) + ")"
}

fn main() -> Unit effects [io.write] {
  let msg = format_banner("Vitro 0.0.1", 1)
  io.println(msg)
}

test "hello banner formats cleanly" {
  assert(format_banner("Agent", 3) == "Hello, Agent! (round #3)", "banner matches")
}
```

将它保存为 `hello.vt` 后，你可以直接用独立的 `vitro` 命令体验完整的开发闭环：

```bash
# 1. 静态检查（类型、副作用边界、控制流、穷尽匹配）
vitro check hello.vt

# 2. 在确定性沙箱 VM 中运行 main()
vitro run hello.vt

# 3. 运行 test 单元测试
vitro test hello.vt

# 4. 默认打包构建（--backend bundle，零 rustc）或原生构建并执行
vitro build hello.vt -o target/debug/hello
./target/debug/hello
```

---

## 1.3 使用 `vitro new` 与 `vitro init` 创建工程

在 Vitro `0.0.1` 中，你可以用 `vitro new <dir>` 一键生成标准的多文件工程目录结构，或用 `vitro init [dir]` 在已有目录就地初始化：

```bash
vitro new my_service
```

执行后会自动生成以下文件（且代码已通过 `vitro fmt` 规范化，开箱即可通过 `check`、`test`、`run`、`build` 与 `fmt --check`）：

```text
my_service/
├── .gitignore
├── vitro.toml
└── src/
    ├── models.vt
    └── main.vt
```

其中：
- `vitro.toml` 定义包元信息：`name`、`version = "0.0.1"` 与 `entry = "src/main.vt"`（后续可通过 `vitro add` 写入 `[dependencies]` 并生成 `vitro.lock`）；
- `src/models.vt` 导出 `pub type NonEmpty`、`pub struct Greeting` 与 `pub fn format_greeting`；
- `src/main.vt` 通过 `import models::{Greeting, format_greeting}` 导入并运行 `fn main() -> Unit effects [io.write]` 与自带 `test`。

你可以进入 `my_service` 目录直接省略路径运行（`vitro` 会自动识别当前目录的 `vitro.toml`），也可以显式传入目录：

```bash
cd my_service
vitro check
vitro test
vitro run -- --hello
vitro fmt --check
vitro build
./target/debug/my_service

# 生成 release 原生 AOT 二进制（输出到 target/release/my_service）
vitro build --release --backend native
./target/release/my_service
```

---

## 1.4 全部 18 个 Cargo 对齐 CLI 子命令速查

`vitro --help` 列出工具链支持的全部 18 个子命令。在包含 `vitro.toml` 的目录下省略路径参数时默认作用于 `.`；`check`、`test`、`fmt` 传入目录时也能同时识别 `vitro.toml` 子工程与独立 `.vt` 文件：

| 子命令 | 完整用法 | 核心作用 |
| --- | --- | --- |
| `new` | `vitro new <dir>` | 创建包含 `vitro.toml`（`0.0.1`）、`src/models.vt`、`src/main.vt` 与 `.gitignore` 的工程 |
| `init` | `vitro init [dir]` | 在已有目录（默认 `.`）初始化 `vitro.toml`（`0.0.1`）与 `src/main.vt`（不覆盖已有 `src/main.vt`） |
| `add` | `vitro add <name> --path <dir>` | 校验目标目录存在 `vitro.toml`，添加到 `[dependencies]` 并重新生成 `vitro.lock` |
| `remove` | `vitro remove <name>` | 从 `./vitro.toml` 移除依赖并更新 `vitro.lock` |
| `check` | `vitro check [--json] [path...]` | 执行类型、泛型、闭包、副作用（`E2001`）、循环控制、`match` 穷尽性（`E2002`）、不可达警告（`W3002`）与跨模块可见性（`E1003`/`E1004`）检查 |
| `build` | `vitro build [--release] [--backend bundle\|native] [--emit-rust] [-o <output>] [path]` | 静态检查后构建至 `target/debug/<pkg>` 或 `target/release/<pkg>`（默认 `bundle` 无需 `rustc`；`native` 调用 `rustc -O`） |
| `run` | `vitro run [--release] [--json] [path] [-- <args...>]` | 静态检查后在确定性 VM 中执行 `fn main()`，并将 `-- <args...>` 透传给 `env.args()` |
| `test` | `vitro test [--json] [--trace-dir <dir>] [path...]` | 运行 `test` 单元测试（含 `mock` 覆写）及 24 轮 `SplitMix64` 契约属性模糊测试，并可选写出 JSON 轨迹 |
| `replay` | `vitro replay [--json] [--source <path>] <trace.json>` | 在离线 Replay 模式下按录制轨迹重放能力调用，零真实 I/O 并检测行为偏移（`TraceMismatch`） |
| `fmt` | `vitro fmt [--check] [path...]` | 保留 `//` 注释并按唯一幂等规范重排代码；`--check` 适用于 CI 校验 |
| `query` | `vitro query [--json] [--impact] [path] [symbol]` | 查询模块或工程内符号的精确签名、副作用、契约数量、成员与 `--impact` 引用影响面 |
| `edit` | `vitro edit [--json] <add-effect\|replace-fn\|add-variant> [--dry-run] <file.vt> <target> <value>` | 基于 AST 执行语义修改（保留注释、自动格式化并立即重跑静态检查） |
| `doc` | `vitro doc [-o <dir>] [path]` | 提取 `pub` 导出项、注释、签名、`effects` 与契约，生成 Markdown API 文档至 `target/doc/` |
| `tree` | `vitro tree [--json] [path]` | 输出包依赖与模块导入树 |
| `metadata` | `vitro metadata [--json] [path]` | 输出包清单、依赖、已解析模块与入口元信息 |
| `clean` | `vitro clean [path]` | 清理工程 `target/` 构建输出目录 |
| `install` | `vitro install [--backend bundle\|native] [--root <dir>] [path]` | 构建并安装可执行产物到 `<root>/bin/<name>`（默认 `$HOME/.vitro`） |
| `uninstall` | `vitro uninstall [--root <dir>] <name>` | 从 `<root>/bin/<name>` 移除已安装二进制（默认 `$HOME/.vitro`） |

---

## 小结与下一步

- **核心要点**：Rust 仅用于首次自举安装 `vitro`；日常使用独立 `vitro` CLI，默认 `vitro build` 走零 `rustc` 的 `--backend bundle` 输出至 `target/debug/` 与 `target/release/`，同时保留 `--backend native` 产出原生机器码。
- **下一章**：前往 [第 2 章：基础语法、值语义、控制流与集合](./02-syntax-and-types.md)，深入理解 Vitro 的不可变绑定、控制流检查（`W3002`）以及集合操作。
