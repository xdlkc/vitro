# CLI 命令与工程结构参考

本文档提供 **Vitro `0.0.1`** 独立命令行工具 `vitro` 全部 **22 个子命令**（含内置 `vitro lsp` 与 `vitro debug --dap`）的精确参数、行为说明与退出码约定，以及工程清单 `vitro.toml`、锁文件 `vitro.lock`、全局包缓存和 `target/` 构建输出目录规范。所有内容均核对自 `crates/vitro-cli/src/`、`crates/vitro-check/src/`、`crates/vitro-vm/src/` 与 `crates/vitro-codegen/src/`。

> 返回 [用户文档首页](./README.md) · 查看 [AI Coding Agent 集成指南](./agent-integration.md)

---

## 1. 全局用法与退出码

```text
vitro --help | -h | help
vitro --version | -V | version
vitro <subcommand> [options] [args...]
```

在包含 `vitro.toml` 的工程目录中执行 `check`、`audit`、`profile`、`build`、`run`、`test`、`fmt`、`query`、`doc`、`tree`、`metadata`、`clean`、`install` 时，若省略 `[path]` 参数，默认作用于当前目录 `.`。

### 退出码约定

| 退出码 | 含义 |
| --- | --- |
| `0` | 执行成功（静态检查通过、审计/剖析完成、全部测试通过、回放匹配、构建/安装/格式化成功） |
| `1` | 业务或编译阶段失败（存在静态诊断错误、`vitro fmt --check` 发现未格式化文件、测试/模糊测试失败、轨迹回放不匹配、运行时返回 `Err(...)` 或 panic、语义编辑失败、构建/依赖校验/文件读写失败） |
| `2` | 命令行参数错误（未知子命令、未知参数旗标、互斥旗标冲突、缺少必选参数、目标路径不存在） |

> 注：除了面向用户的 22 个子命令之外，`vitro` 还包含一个内部隐藏命令 `vitro __exec <bundle_file> [args...]`，专供 `--backend bundle` 生成的可执行脚本头部调用执行字节码/Bundle 负载，日常无需手工调用。

---

## 2. 22 个子命令全览

| 分类 | 子命令 | 核心职责 |
| --- | --- | --- |
| 工程与依赖 | `new`, `init`, `add`, `remove`, `tree`, `metadata`, `clean` | 初始化脚手架、管理本地路径/URL/注册表依赖与 `vitro.lock`、检视依赖/模块树、清理产物 |
| 检查、审计与剖析 | `check`, `audit`, `profile`, `test`, `replay`, `run` | 静态检查（含 `--cache`）、特权副作用审计、VM 剖析/火焰图、单测与 24 轮属性模糊测试、轨迹回放、VM 执行 |
| 构建与安装 | `build`, `install`, `uninstall` | 零 `rustc` Bundle 构建或增量 `--backend native` AOT 编译（含 `libvitro_prelude.rlib` 缓存）、安装至 `$HOME/.vitro/bin` |
| 格式化与文档 | `fmt`, `doc` | 保留 `//` 注释幂等格式化、`pub` 导出项 Markdown API 文档生成 |
| Agent 与 IDE | `query`, `edit`, `lsp`, `debug` | 符号签名与影响面查询、AST 级语义改写、纯 `std` JSON-RPC 2.0 LSP 与 DAP 调试服务 |

---

## 3. 工程与依赖管理子命令

### 3.1 `vitro new <dir>`

在 `<dir>` 创建一个可直接运行的多文件 Vitro 工程：

```bash
vitro new <dir>
```

- 自动生成 `<dir>/vitro.toml`（`version = "0.0.1"`、`entry = "src/main.vt"`，包名根据目录名自动规范化为小写下划线标识符）、`src/models.vt`、`src/main.vt`（含 `fn main()` 与示例 `test`）及 `.gitignore`（写入 `target/`）。
- 若 `<dir>/vitro.toml` 或 `<dir>/src/main.vt` 已存在，则返回退出码 `1`。

### 3.2 `vitro init [dir]`

在已有目录（省略 `dir` 时默认 `.`）就地初始化 Vitro 工程：

```bash
vitro init [dir]
```

- 目录必须已存在（不存在时报错退出，提示改用 `vitro new`），且不能已存在 `vitro.toml`。
- 生成 `vitro.toml`、`src/`；仅当 `src/main.vt` 不存在时创建默认模板（**不会覆盖**已有的 `src/main.vt`）；若 `.gitignore` 不存在则写入 `target/`。

### 3.3 `vitro add <name> (--path <dir> | --url <url> | --registry <url> [--version <ver>]) [--sha256 <hash>]`

向当前目录的 `vitro.toml` 添加本地路径、远程 URL 或注册表依赖，并同步更新 `vitro.lock`：

```bash
vitro add <name> --path <dir>
vitro add <name> --url <url> [--sha256 <hash>]
vitro add <name> --registry <url> [--version <ver>] [--sha256 <hash>]
# 全部参数均支持 --flag=<value> 写法
```

- `--path`、`--url` 与 `--registry` 三者互斥；`--version` 仅配合 `--registry` 使用；`--version` 与 `--sha256` 不可与 `--path` 混用。
- `--path <dir>`：校验当前目录存在 `vitro.toml`、目标 `<dir>` 存在且包含有效的 `vitro.toml`。
- `--url <url>` / `--registry <url>`：支持 `file://` 目录与 `.tar` / `.tar.gz` / `.tgz` 归档、`file://` 及 `http(s)://` 注册表 JSON 索引（`<name>.json`、`index/<name>.json`、`index.json`；其中 `http://` 由纯 `std` 客户端请求、`https://` 调用系统 `curl`）。包内容与 `.vitro-pkg-meta` 元数据会以 SHA-256 内容寻址方式缓存在 `$VITRO_CACHE_DIR/registry/<hex>/pkg/`（默认 `$HOME/.vitro/cache/registry/<hex>/pkg/`），并在后续命中缓存时自动校验完整性。
- 写入 `[dependencies]` 并递归解析传递依赖，在当前目录生成或更新 `vitro.lock`（记录 `checksum = "sha256:..."`，远程/注册表依赖另记录 `source` 与 `sha256`）。

### 3.4 `vitro remove <name>`

从当前目录的 `vitro.toml` 移除指定依赖 `<name>`，并重新生成 `vitro.lock`：

```bash
vitro remove <name>
```

- 若 `<name>` 不在 `./vitro.toml` 的 `[dependencies]` 中，报错并以退出码 `1` 退出。

### 3.5 `vitro tree [--json] [path]`

输出工程的本地依赖树与模块 `import` 关系树（类似 `cargo tree`）：

```bash
vitro tree [--json] [path]
```

- 文本模式使用树形字符展示每个依赖的名称、版本、路径（重复访问的节点标注 `(*)`）以及入口模块开始的 `import` 树。
- `--json` 输出包含 `schema_version`、`package`、`dependencies` 与 `module_tree` 字段。

### 3.6 `vitro metadata [--json] [path]`

输出包清单、入口配置、依赖列表及全部已解析模块索引（类似 `cargo metadata`）：

```bash
vitro metadata [--json] [path]
```

- `--json` 输出 `schema_version`、`package`（`name`、`version`、`entry`、`manifest_path`、`root_dir`）、`entry_module`、`dependencies[]` 与 `modules[]`（含 `index`、`module`、`file`、`imports`）。

### 3.7 `vitro clean [path]`

清理指定工程（或当前目录 `.`）下的 `target/` 构建产物目录（类似 `cargo clean`）：

```bash
vitro clean [path]
```

- 支持传入工程目录、`vitro.toml` 或模块内的 `.vt` 文件，工具会自动定位工程根目录下的 `target/` 并执行递归删除；若 `target/` 不存在则友好提示并返回 `0`。

---

## 4. 检查、审计、剖析、运行、测试与回放子命令

### 4.1 `vitro check [--json] [--cache] [--cache-dir <dir>] [path...]`

执行全套静态分析：词法/语法、多文件模块导入与可见性（`E1003`/`E1004`）、类型与泛型/Trait 约束推导、不可变检查（`E2004`）、显式副作用传播（`E2001`/`W3001`）、穷尽 `match`（`E2002`）以及控制流确定返回与不可达代码分析（`E2003`/`W3002`）：

```bash
vitro check [--json] [--cache] [--cache-dir <dir>] [path...]
# 也支持 --cache-dir=<dir>（传入 --cache-dir 时自动启用 --cache）
```

- `[path...]` 支持同时传入多个独立 `.vt` 文件、`vitro.toml`、工程目录或普通目录（递归扫描 `.vt` 文件与子工程，自动跳过 `.git/` 与 `target/`，且避免工程内文件被当作独立文件重复检查）。
- `--cache`：基于模块源码、依赖元信息与 `vitro.toml` 的 SHA-256 摘要复用缓存诊断（默认保存在 `<program.root_dir>/.vitro-cache/`，可通过 `--cache-dir <dir>` 覆盖）。启用后文本输出会附带 `(cache: hit)` / `(cache: miss)` / `(cache: X hit, Y miss)`（存在诊断时另起一行 `Cache: ...`），`--json` 会在结果对象中追加 `"cached"`、`"cache_hits"` 与 `"cache_misses"`。
- `--json` 输出结构化 JSON 诊断报告，详情参见 [AI Coding Agent 集成指南](./agent-integration.md)。

### 4.2 `vitro audit [--json] [path]`

静态审计工程或模块中的全部函数及 `impl` 方法，列出直接或间接触及特权副作用（`ffi.unsafe`、`net.tcp`、`net.http`、`fs.write`、`db.write`、`sys.signal`）的函数及其直接/传递调用边：

```bash
vitro audit [--json] [path]
```

- 文本模式输出 `Audit: <n> function(s) touching privileged effects across <m> module(s)...`（若无特权调用输出 `OK: audited ... 0 functions touching privileged effects`）。
- `--json` 输出 `schema_version`、`modules_audited`、`functions_audited`、`privileged_count`、`privileged_effects[]` 以及 `entries[]`（每项包含 `module`、`file`、`function`、`line`、`declared_effects`、`direct_effects`、`transitive_effects`、`privileged_effects`、`direct_calls`、`transitive_calls`）。

### 4.3 `vitro profile [--json] [--flamegraph] [path] [-- <args...>]`

静态检查通过后，在 VM 剖析器下执行入口模块的 `fn main()`（支持 `async fn main()` 与 `-- <args...>` 透传 `env.args()`）：

```bash
vitro profile [--json] [--flamegraph] [path] [-- <args...>]
```

- 默认文本模式打印按 `self_ns` 降序排列的剖析表（列：`Function`、`Calls`、`Self (ms)`、`Total (ms)`）及末尾 `=> <return_value>`。
- `--json` 输出 `schema_version`、`ok`、`file`、`module`、`total_ns`、`return_value`、`return_display`、`entries[]`（`module`、`name`、`calls`、`total_ns`、`self_ns`）与 `folded_stacks`（若运行时报错则输出 `ok: false` 与 `error` 并返回退出码 `1`）。
- `--flamegraph` 输出标准折叠调用栈格式（`caller;callee ns`，最小为 `1`），可直接配合 `flamegraph.pl` 或 speedscope 生成火焰图。
- `--json` 与 `--flamegraph` 互斥，同时传入返回退出码 `2`。

### 4.4 `vitro run [--release] [--json] [path] [-- <args...>]`

静态检查通过后，在确定性 VM 中执行入口模块的 `fn main()`（支持 `async fn main()` 自动驱动等待）：

```bash
vitro run [--release] [--json] [path] [-- <args...>]
```

- `--` 之后的所有参数会透传给 Vitro 程序内的 `env.args()`。
- `--release` 旗标与 Cargo 对齐保留。
- `--json` 输出 `schema_version`、`ok`、`file`、`module`、`return_value`、`return_display`、`stdout`、`logs` 与 `trace_events` 数量；若运行报错则输出 `ok: false` 与 `error` 并返回退出码 `1`。

### 4.5 `vitro test [--json] [--trace-dir <dir>] [path...]`

静态检查通过后，执行模块内的显式 `test "..."` 单元测试（含内联或模块级 `mock` 覆写），并自动对带有 `requires` / `ensures` / 精化类型的非泛型同步纯（或已完整 Mock）函数执行 **24 轮 `SplitMix64` 确定性种子属性模糊测试**：

```bash
vitro test [--json] [--trace-dir <dir>] [path...]
# 也支持 --trace-dir=<dir>
```

- 传入 `--trace-dir <dir>` 时，为每条测试用例写出结构化 Trace JSON 文件，供 `vitro replay` 离线复现。
- 支持多目标聚合汇总；当多个目标同时测试时，文本输出附带 `Total: ...`，`--json` 输出聚合对象（`files_tested`、`passed`、`failed`、`total`、`reports[]`）。

### 4.6 `vitro replay [--json] [--source <path>] <trace.json>`

基于录制的能力轨迹 JSON 文件在离线 VM 中确定性重放（不会触发真实 I/O），并比对执行结果与原始录制结果是否发生偏移：

```bash
vitro replay [--json] [--source <path>] <trace.json>
# 也支持 --source=<path>
```

- 默认从 `<trace.json>` 的 `file` 字段读取源路径；当代码移动或需要对照新版实现回归验证时，可通过 `--source <path>` 覆盖源工程或 `.vt` 路径。
- 若重放结果与录制结果一致，输出 `MATCH`（`matched: true`）并返回 `0`；若能力调用序列、返回值或状态出现偏移，输出 `MISMATCH`（`matched: false` 及 `mismatch_reason`）并返回 `1`。

---

## 5. 构建、安装、格式化、文档与查询编辑

### 5.1 `vitro build [--release] [--backend bundle|native] [--emit-rust] [-o <output>] [path]`

静态检查通过后构建可执行产物：

```bash
vitro build [--release] [--backend bundle|native] [--emit-rust] [-o <output>] [path]
# 也支持 --backend=... 与 --output=<output>
```

- **`--backend bundle`（默认）**：零 `rustc` 依赖。将已解析程序序列化为自包含可执行 Bundle 文件，Unix 平台自动赋予 `0o755` 权限；`--release` 下生成紧凑 JSON 负载，否则为可读格式化 JSON。
- **`--backend native`**：将共享运行时编译并缓存为预编译 crate `target/vitro-native/prelude-<hash>/libvitro_prelude.rlib`（首次生成后跨不同源码项目复用，通过 `.prelude_stamp` 校验），并将用户模块拆分为 `m_<idx>_<slug>.rs` 与 `main.rs` 写入内容寻址缓存目录 `target/vitro-native/<hash>/`（通过 `--extern vitro_prelude=...` 链接并启用 `rustc -C incremental=... -O`）。若目标二进制与 `.build_stamp` 均命中缓存，则跳过 `rustc` 并追加 `, cached`（`Built <path> (<bytes> bytes Rust, native, cached)`）；若仅复用预编译 `libvitro_prelude.rlib`，则追加 `, prelude cached`（`Built <path> (<bytes> bytes Rust, native, prelude cached)`）。
- **`--emit-rust`**：仅向标准输出打印原生后端生成的 Rust 源码，不生成二进制产物。
- **默认输出路径**：
  - `vitro.toml` 工程：默认输出到 `<root>/target/debug/<pkg_name>`（指定 `--release` 时为 `<root>/target/release/<pkg_name>`）。
  - 无 `vitro.toml` 的独立 `.vt` 文件或目录：默认输出到当前目录下的 `./<stem>`。
  - 可随时通过 `-o <output>`（或 `--output=<output>`）覆盖输出路径。

### 5.2 `vitro install [--backend bundle|native] [--root <dir>] [path]`

构建（以 release 模式）并安装可执行文件到 `<root>/bin/<name>`：

```bash
vitro install [--backend bundle|native] [--root <dir>] [path]
# 也支持 --backend=... 与 --root=...
```

- `--root <dir>` 默认取 `$HOME/.vitro`（Windows 回退 `%USERPROFILE%\.vitro`）。
- 产物文件名取 `vitro.toml` 中的 `name`（单文件则取文件 stem）。

### 5.3 `vitro uninstall [--root <dir>] <name>`

从 `<root>/bin/<name>` 移除已安装的二进制文件（默认 `--root` 为 `$HOME/.vitro`）：

```bash
vitro uninstall [--root <dir>] <name>
```

### 5.4 `vitro fmt [--check] [path...]`

将 `.vt` 文件格式化为保留 `//` 单行及行尾注释的唯一幂等规范形式（2 空格缩进、运算符优先级括号规范化、文件尾换行）：

```bash
vitro fmt [--check] [path...]
```

- 默认直接原地写回变更的文件。
- `--check` 不修改文件，仅检查是否符合规范格式；适合 CI 门禁校验，若有需格式化文件则返回退出码 `1`。

### 5.5 `vitro query [--json] [--impact] [path] [symbol]`

静态查询模块符号表或符号引用影响面：

```bash
vitro query [--json] [--impact] [path] [symbol]
```

- 不带 `--impact`：列出模块中的 `capability`、`type`、`struct`、`enum`、`trait`、`impl`、`fn`、`test`、`mock` 及其签名、行号、契约数量、`effects`、成员列表与模块内影响面；传入 `[symbol]` 时按符号精确过滤（在包含 `vitro.toml` 的目录中可省略 `path` 直接写 `vitro query SymbolName`）。
- 带 `--impact`（必须提供 `symbol`）：专门输出引用或调用该符号的上游调用方与类型依赖清单。

### 5.6 `vitro edit [--json] [--include-source] [--dry-run] [--strict-exit] <op> ...`

基于 AST 的语义级编辑命令，操作完成后自动保留注释、执行规范格式化并立即重跑静态检查：

```bash
vitro edit [--json] [--include-source] [--dry-run] [--strict-exit] add-effect <file.vt> <fn_name> <effect>
vitro edit [--json] [--include-source] [--dry-run] [--strict-exit] replace-fn <file.vt> <fn_name> <new_body>
vitro edit [--json] [--include-source] [--dry-run] [--strict-exit] add-variant <file.vt> <enum_name> <variant_decl>
vitro edit [--json] [--include-source] [--dry-run] [--strict-exit] batch <file.vt> [--ops <json> | --ops-file <path|->]
```

- `add-effect`：向 `<fn_name>` 的 `effects [...]` 幂等追加副作用（例如 `io.write`）。
- `replace-fn`：安全替换 `<fn_name>` 的函数体（`<new_body>` 可传入 `{ ... }` 块或直接传入块内语句），防止文本替换破坏语法边界或相邻函数注释。
- `add-variant`：向 `<enum_name>` 追加新的单元、元组或结构体变体，并在同一命令返回中检测由此产生的所有 `E2002` 非穷尽 `match` 位置。
- `batch`：通过 `--ops '<json>'`、`--ops-file <path>`（传 `-` 或省略二者时从标准输入读取）传入操作数组 `[{"op":"add-variant","target":"OrderState","value":"Refunded"}, ...]`，在内存中原子依次执行全部 AST 改写并在末尾统一运行一次静态检查（任一步失败则整体回滚、`applied: false`、不写盘）。
- `--include-source`：`vitro edit --json` 默认省略 `formatted_source` 以避免全文件文本撑大 Agent 上下文，传入 `--include-source` 时才在 JSON 中附带完整源码。
- `--dry-run`：仅输出预览与重检诊断结果，不修改磁盘文件。
- **退出码策略**：只要 AST 编辑合法并成功应用（`applied: true`），默认返回退出码 `0`（即使存在待补齐的 `E2002`/`E2001` 等后续诊断，可在 stdout JSON 的 `ok`/`diagnostics` 中读取），从而支持用 `&&` 安全串联多条命令；传入 `--strict-exit` 时，若重检存在错误（`ok: false`）则返回退出码 `1`。操作未成功应用（`applied: false`）始终返回 `1`，CLI 参数或 `--ops` JSON 格式错误返回 `2`。

### 5.7 `vitro doc [-o <dir>] [path]`

提取工程或模块中所有 `pub` 导出项及其前置 `//` 或 `///` 注释、签名、`effects` 与契约，生成 Markdown API 参考文档：

```bash
vitro doc [-o <dir>] [path]
# 也支持 --output=<dir>
```

- 生成 `index.md` 与按模块路径命名的 `<module>.md`。
- 默认输出到工程根目录下的 `target/doc/`（无 `vitro.toml` 时输出到当前目录 `target/doc/`），可通过 `-o <dir>` 指定其他目录。

### 5.8 `vitro lsp [--stdio]`

启动内置纯 `std` JSON-RPC 2.0 stdio 语言服务器协议（LSP）服务端，提供实时诊断、`hover`、跨模块 `definition`、符号大纲、`.` 能力方法补全、文档格式化及 `E2001` 一键修复 `codeAction`：

```bash
vitro lsp --stdio
```

### 5.9 `vitro debug --dap [path]`

启动内置纯 `std` Debug Adapter Protocol（DAP）调试服务器（通过 stdin/stdout 使用 `Content-Length` 帧封装 JSON 消息，底层由 `vitro_vm::DebugSession` 驱动）：

```bash
vitro debug --dap [path]
```

- 必须显式传入 `--dap`（未传 `--dap` 或传入未知旗标/`>1` 个路径参数时返回退出码 `2`；支持 `-h`/`--help`）。
- 可选 `[path]` 用作默认目标工程或 `.vt` 文件路径；若 DAP `launch` 请求的 `arguments.program` 省略或为空，则自动回退到该路径。
- 详细支持的请求（`initialize`、`launch`、`setBreakpoints`、`configurationDone`、`threads`、`stackTrace`、`scopes`、`variables`、`evaluate`、`continue`、`next`、`terminate`、`disconnect`）、能力声明与事件说明参见 [AI Coding Agent 集成指南](./agent-integration.md)。

---

## 6. `vitro.toml`、`vitro.lock`、缓存与 `target/` 目录布局

### 6.1 `vitro.toml` 清单规范

位于多文件工程根目录，最小仅需 `[package]` 与 `name` 字段：

```toml
[package]
name = "task_hub"
version = "0.0.1"
entry = "src/main.vt"

[dependencies]
shared_models = { path = "../shared_models" }
legacy_helper = "../legacy_helper"
remote_pkg = { url = "https://example.com/remote_pkg.tar.gz", sha256 = "sha256:..." }
reg_pkg = { registry = "https://registry.example.com", version = "0.1.0", sha256 = "sha256:..." }
```

- **`[package]`**：
  - `name`（必填）：包名。
  - `version`（可选，默认 `"0.0.1"`）：语义化版本字符串。
  - `entry`（可选，默认 `"src/main.vt"`）：入口 `.vt` 文件相对路径。
- **`[dependencies]`**：支持本地路径（`dep = { path = "../dep" }` 或 `dep = "../dep"`）、远程 URL（`url` + 可选 `sha256`）与注册表（`registry` + 可选 `version`/`sha256`）；三者均缺失或空路径会触发 `E0001`。
- **模块解析规则**：当前包优先在 `<root>/src/` 与入口文件目录查找模块（如 `import task_hub::models` 会自动剥离包名前缀查找 `src/models.vt` 或 `src/models/mod.vt`）；外部依赖包按 `src/<submod>.vt`、`src/lib.vt`、`src/main.vt` 传递解析。

### 6.2 `vitro.lock` 锁文件与包缓存规范

由 `vitro add` / `vitro remove` 自动生成与维护，确保本地路径与远程/注册表依赖在团队与 CI 中的内容一致性：

```toml
# This file is automatically generated by Vitro.
version = 1

[[package]]
name = "shared_models"
version = "0.0.1"
path = "../shared_models"
checksum = "sha256:..."
# 远程/注册表依赖另包含：
# source = "url:..." | "registry:..."
# sha256 = "sha256:..."
```

- 每个 `[[package]]` 块记录依赖包的 `name`、`version`、`path` 以及确定性 `checksum`（由 `compute_package_checksum` 对依赖目录内按字典序排列的全部 `.vt` 文件计算 SHA-256，忽略 `.git/` 与 `target/`）；远程/注册表包另记录 `source` 与 `sha256`。
- 远程与注册表依赖缓存在 `$VITRO_CACHE_DIR/registry/<hex>/pkg/`（默认 `$HOME/.vitro/cache/registry/<hex>/pkg/`），并通过同目录 `.vitro-pkg-meta` 在加载和缓存命中时校验 SHA-256 完整性。

### 6.3 缓存与 `target/` 目录布局

工程构建、缓存、文档与脚手架约定与 Cargo 保持一致：

```text
my_app/
├── .gitignore          # 默认包含 target/
├── .vitro-cache/       # vitro check --cache 增量检查缓存目录
├── vitro.toml          # 工程清单
├── vitro.lock          # 依赖锁文件（含依赖时自动生成）
├── src/
│   ├── models.vt
│   └── main.vt
└── target/
    ├── debug/
    │   └── my_app      # 默认 vitro build 产物（Bundle 或 Native）
    ├── release/
    │   └── my_app      # vitro build --release 产物
    ├── vitro-native/
    │   ├── prelude-<hash>/ # 预编译共享运行时 libvitro_prelude.rlib 与 .prelude_stamp
    │   └── <hash>/         # --backend native 模块源码、incremental/ 与 .build_stamp
    └── doc/
        ├── index.md    # vitro doc 生成的索引页
        └── main.md     # 各模块 API 文档
```
