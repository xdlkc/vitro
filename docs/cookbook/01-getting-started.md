# 第 1 章：环境准备、Hello Vitro 与 CLI 工具链

本章带你搭建 Vitro 编译与运行环境，编写并运行第一个 `.vt` 程序，使用 `vitro new` 一键初始化多文件工程，并逐一熟悉 `vitro` CLI 的全部 9 个子命令。

---

## 1.1 环境准备

Vitro 整个编译器工具链（`vitro-syntax`、`vitro-check`、`vitro-vm`、`vitro-codegen`、`vitro-edit`、`vitro-cli`）完全基于 **Rust（Edition 2024，Resolver 3，纯 `std` 零外部依赖）** 构建。你只需要本地安装有 Rust 工具链（`rustc` 与 `cargo`）即可。

如果 `cargo` / `rustc` 安装在 `$HOME/.cargo/bin`，在执行命令前请确保已加入 `PATH`：

```bash
export PATH="$HOME/.cargo/bin:$PATH"
rustc --version
cargo --version
```

在 Vitro 仓库根目录下运行一次工作区测试，验证环境与编译链路完好：

```bash
cd /path/to/vitro
cargo test --workspace
```

你可以通过 `cargo run -p vitro-cli -- <subcommand>` 直接调用工具链，也可以用 `cargo install --path crates/vitro-cli` 将 `vitro` 安装到 `$HOME/.cargo/bin` 后直接输入 `vitro <subcommand>`。

---

## 1.2 Hello Vitro：第一个 `.vt` 程序

每个 `.vt` 文件都以 `module <path>` 声明开头，后面是类型、能力、函数与测试。下面是一个完整的、包含纯函数、显式副作用以及内嵌单元测试的 Hello Vitro 示例：

```vitro
module cookbook::ch01_hello

fn format_banner(name: String, round: Int) -> String {
  "Hello, " + name + "! (round #" + to_string(round) + ")"
}

fn main() -> Unit effects [io.write] {
  let msg = format_banner("Vitro v2", 1)
  io.println(msg)
}

test "hello banner formats cleanly" {
  assert(format_banner("Agent", 3) == "Hello, Agent! (round #3)", "banner matches")
}
```

将它保存为 `hello.vt` 后，你可以立刻体验完整的 Vitro 开发闭环：

```bash
# 1. 静态检查（类型、副作用边界、控制流、穷尽匹配）
cargo run -p vitro-cli -- check hello.vt

# 2. 在确定性沙箱 VM 中运行 main()
cargo run -p vitro-cli -- run hello.vt

# 3. 运行 test 单元测试
cargo run -p vitro-cli -- test hello.vt

# 4. 编译为独立原生二进制并执行
cargo run -p vitro-cli -- build hello.vt -o target/hello
./target/hello
```

---

## 1.3 使用 `vitro new` 创建多文件工程

在 Vitro v2 中，你可以用 `vitro new <dir>` 一键生成标准的多文件工程目录结构：

```bash
cargo run -p vitro-cli -- new my_service
```

执行后会自动生成以下文件（且代码已通过 `vitro fmt` 规范化，开箱即可通过 `check`、`test`、`run`、`build` 与 `fmt --check`）：

```text
my_service/
├── vitro.toml
└── src/
    ├── models.vt
    └── main.vt
```

其中：
- `vitro.toml` 定义包元信息：`name`、`version = "0.1.0"` 与 `entry = "src/main.vt"`；
- `src/models.vt` 导出 `pub type NonEmpty`、`pub struct Greeting` 与 `pub fn format_greeting`；
- `src/main.vt` 通过 `import models::{Greeting, format_greeting}` 导入并运行 `fn main() -> Unit effects [io.write]` 与自带 `test`。

你可以直接对目录执行全套命令（CLI 会自动识别 `vitro.toml`）：

```bash
cargo run -p vitro-cli -- check my_service
cargo run -p vitro-cli -- test my_service
cargo run -p vitro-cli -- run my_service
cargo run -p vitro-cli -- fmt --check my_service
cargo run -p vitro-cli -- build my_service -o target/my_service
```

---

## 1.4 全部 9 个 CLI 子命令速查

`vitro --help` 列出工具链支持的全部 9 个子命令，其中 `check`、`query`、`run`、`test`、`replay`、`build`、`fmt` 均支持单文件 `.vt`、多文件 `vitro.toml` 目录或混合目录（例如同时检查 `examples/` 下的单文件示例与 `examples/task_hub` 子工程）：

| 子命令 | 完整用法 | 核心作用 |
| --- | --- | --- |
| `check` | `vitro check [--json] <path...>` | 执行静态类型、泛型、副作用（`E2001`）、循环控制、`match` 穷尽性（`E2002`）、不可达警告（`W3002`）与跨模块可见性（`E1003`/`E1004`）检查 |
| `query` | `vitro query [--json] [--impact] <path> [symbol]` | 查询模块或工程内符号的精确签名、副作用、契约数量、成员与 `--impact` 引用影响面 |
| `run` | `vitro run [--json] <path>` | 先静态检查，再在确定性 VM 中执行入口 `fn main()`（支持单文件与 `vitro.toml` 工程） |
| `test` | `vitro test [--json] [--trace-dir <dir>] <path...>` | 运行 `test` 单元测试（含 `mock` 覆写）及 24 轮 `SplitMix64` 契约属性模糊测试，并可选写出 JSON 轨迹 |
| `replay` | `vitro replay [--json] [--source <path>] <trace.json>` | 在离线 Replay 模式下按录制轨迹重放能力调用，零真实 I/O 并检测行为偏移（`TraceMismatch`） |
| `build` | `vitro build [--emit-rust] [-o <output>] <path>` | 静态检查后生成纯 `std` Edition 2024 Rust 源码，并调用 `rustc -O` 编译为独立原生可执行文件（工程默认输出 `./<package.name>`） |
| `fmt` | `vitro fmt [--check] <path...>` | 保留 `//` 注释并按唯一幂等规范重排代码；`--check` 适用于 CI 校验 |
| `edit` | `vitro edit [--json] <add-effect\|replace-fn\|add-variant> [--dry-run] <file.vt> <target> <value>` | 基于 AST 执行语义修改（保留注释、自动格式化并立即重跑静态检查） |
| `new` | `vitro new <dir>` | 创建包含 `vitro.toml`、`src/models.vt`、`src/main.vt` 的可运行多文件 Vitro 工程 |

---

## 小结与下一步

- **核心要点**：Vitro 工具链零外部依赖、全栈覆盖从脚手架（`new`）、检查（`check`）、查询（`query`）、沙箱测试与回放（`test`/`replay`）到原生构建（`build`）的每一步。
- **下一章**：前往 [第 2 章：基础语法、值语义、控制流与集合](./02-syntax-and-types.md)，深入理解 Vitro 的不可变绑定、控制流检查（`W3002`）以及集合操作。
