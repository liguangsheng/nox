# 开发 Nox

Nox 是一个 Rust workspace，当前有两个 crate：

```text
crates/nox_core  可嵌入引擎
crates/nox       默认运行时和 CLI
```

目录归属见 [directory-structure.md](directory-structure.md)。

## 常用验证

交付一批改动前至少运行：

```sh
cargo fmt --all --check
cargo test --all
cargo clippy --all-targets -- -D warnings
git diff --check HEAD
```

GitHub Actions (`.github/workflows/ci.yml`) 跑同一套命令，并额外执行 C embedding
smoke 和本地 Markdown 链接检查。本地命令保持与 CI 一致，避免“本地通过 CI 失败”。

发布前或需要完整本地门禁时，运行：

```sh
scripts/release-gate.sh
```

该脚本串行执行 Cargo gate、CLI version/run/check/test/fmt smoke、scoreboard project smoke、
compatibility golden、embedding regression、robustness smoke、benchmark smoke、Markdown
链接检查和 `git diff --check HEAD`。compatibility golden 位于
`scripts/compatibility-golden.sh`，固定 parser/formatter 表面、CLI diagnostic JSON、LSP
diagnostic JSON、`nox doc` 输出、project lockfile JSON 和 host-metadata API JSON；release
gate 还显式跑 parser AST golden、C ABI enum 数值和 async Rust API task 行为的 focused tests。
它只做本地验证，不 push、不打 tag、不发布外部资产。

验证本地分发包和安装目录时，运行：

```sh
scripts/local-dist-smoke.sh
```

该脚本构建 release CLI 和 `nox_core` 动态库，把 `nox`、`nox_core.h`、`libnox_core`
和最小示例复制到临时目录，然后从该目录运行 `nox --version`、`examples/hello.nox` 和
C header smoke。`NOX_LOCAL_DIST_DIR` 指定暂存目录的父目录。成功时保留并打印新目录，失败时只清理本次暂存。

改 parser、type checker、bytecode、VM、runtime、CLI 或示例时，补跑相关 CLI smoke：

```sh
cargo run -p nox -- run examples/hello.nox
cargo run -p nox -- check examples/hello.nox
cargo run -p nox -- check --json tests/fixtures/type-error.nox
cargo run -p nox -- test tests/fixtures/example_test.nox
cargo run -p nox -- test --json tests/fixtures/example_test.nox
cargo run -p nox -- fmt examples/hello.nox
cargo run -p nox -- inspect-bytecode --compact examples/hello.nox
```

## 编辑器工具链

Nox 的 TextMate grammar 位于 `tools/nox.tmLanguage.json`，VS Code 扩展位于
`tools/vscode-nox/`。扩展贡献 `.nox` 语言、高亮、LSP 启动和 DAP debug 配置；它默认从
`NOX_BINARY` 或 PATH 中的 `nox` 启动 `nox lsp` / `nox dap`，也可以在 VS Code 设置
`nox.binaryPath` 指向本地构建产物。LSP 刻意通过集成式 `nox lsp` 子命令交付，不拆独立
LSP 二进制或单独 package。

扩展 smoke 与打包命令：

```sh
npm install --prefix tools/vscode-nox
npm run --prefix tools/vscode-nox smoke
npm run --prefix tools/vscode-nox package
```

`package` 会生成 `.vsix`，并包含运行时依赖；安装后打开 `.nox` 文件应获得高亮、hover、
signature help、code action、diagnostics/completion/formatting/semantic tokens，以及
`Run Nox script without debugging` 启动配置；当前不支持断点或步进。

改 Rust/C embedding 表面、C ABI 或 header 时，运行 embedding regression：

```sh
scripts/embedding-regression.sh
```

改文档时，至少运行本地 Markdown 链接检查：

```sh
python3 -c 'import pathlib,re,sys
roots=[pathlib.Path(p) for p in ["README.md","README_zh_CN.md","docs/en","docs/zh_CN","examples/README.md"]]
files=[]
for root in roots:
    if root.is_dir(): files.extend(root.rglob("*.md"))
    elif root.exists(): files.append(root)
missing=[]
for path in files:
    text=path.read_text()
    for target in re.findall(r"\[[^\]]+\]\(([^)#][^)]+)\)", text):
        if "://" in target or target.startswith("mailto:"): continue
        target_path=(path.parent/target).resolve()
        if not target_path.exists(): missing.append((str(path),target))
if missing:
    print("missing markdown links:")
    [print(f"{p}: {t}") for p,t in missing]
    sys.exit(1)
print("markdown links ok")'
```

## 测试分布

`crates/nox_core/src/compiler_tests.rs` 覆盖：

- lexer 和 span。
- parser 恢复和多条语法诊断。
- AST 到 bytecode 编译。
- verifier 对非法 jump、stack underflow、scope underflow、branch exit scope underflow、
  nested function malformed bytecode、map/record/field stack effect 的拒绝。
- bytecode inspect。

`crates/nox_core/src/language_tests.rs` 覆盖：

- 变量、赋值、算术、函数和返回。
- `int` / `float` 分离和显式转换。
- 字符串、短路逻辑、控制流、递归、作用域。
- 数组、map、record、字段访问和容器错误。
- 运行时错误和 instruction budget。

`crates/nox_core/src/api_tests.rs` 覆盖：

- Rust host function 注册和返回值验证。
- C ABI callback、版本、字符串返回、last-error 和复合 handle。
- import loader、重复 import、循环 import。
- heap 统计和回收。

`crates/nox/tests/cli.rs` 覆盖：

- CLI 对示例的正向运行。
- `check`、`check --json`、多文件诊断。
- `test` 和 `test --json` 的通过、失败、运行时错误和发现规则。
- `fmt`、`lsp`、`inspect-bytecode`。
- import、export、私有声明和循环 import。

性能 smoke：

```sh
scripts/bench-smoke.sh
```

该脚本输出 release CLI 的 tab-separated 耗时，覆盖递归、循环、容器、模块加载和
`nox test`。`.nox` benchmark 会记录 `check`、`compile`、`e2e` 三类 CLI 阶段代理；
`nox test` 记录端到端耗时。脚本断言预期输出片段，并在系统支持 `timeout` 时默认限制单个
case 10 秒。数字只用于同机前后对比，不作为 CI 硬门禁。

Malformed source smoke：

```sh
scripts/robustness-smoke.sh
```

该脚本使用 `tests/malformed/` 的固定 corpus，覆盖未闭合字符串、深嵌套表达式、
非法 token、半截 import、错误 record、namespace import 错误、深层 record/map 类型错误、
manifest 错误和 LSP 半截源码。语法/词法错误要求 `check` 与 `fmt` 稳定返回 `1`；
静态类型错误要求 `check` 返回 `1` 且 `fmt` 返回 `0`；manifest 配置错误当前是 CLI
用法/项目发现层错误，要求返回 `2`；LSP 半截源码要求 stdio session 正常退出 `0` 并发布
diagnostics。其它退出码视为回归，尤其用于捕捉 panic。

`nox_core` 还包含生成式大输入回归，覆盖大量重复 malformed declaration 和独立 type mismatch。
这些测试不进入 `tests/malformed/`，避免把机械 corpus 变成用户示例；验证入口是
`cargo test -p nox_core parser`。

新增 robustness corpus 时按错误边界分类：

- 语法/词法错误放在 `tests/malformed/*.nox`，并加入脚本中 `check=1` / `fmt=1` 的列表。
- 可格式化的静态或 module resolver 错误放在 `tests/malformed/*.nox`，并加入
  `check=1` / `fmt=0` 的列表。
- manifest 错误放在 `tests/malformed/manifest-*` 目录，脚本从目录内运行无显式路径的
  `check` 和 `fmt --check`。
- LSP-only 输入放在 `tests/malformed/`，脚本生成 Content-Length frame 后喂给
  `nox lsp`。

如果新 case 触发 panic，先保留最小 fixture，再修实现；不要把随机 fuzz 输出直接塞进
corpus。

## Fuzz 验证

阶段 15 开始，仓库包含 `fuzz/` 下的 cargo-fuzz workspace，用于长期压力测试高风险编译路径。
当前目标：

- `parser`：`lex` + `parse_all`，覆盖语法恢复与多诊断收集。
- `typecheck`：`lex` + `parse_all` + type checker，覆盖声明收集、别名展开、pattern 与容器类型检查。
- `verifier`：`lex` + `parse_all` + type checker + bytecode compile + verifier，覆盖 AST 到 bytecode 后的
  verifier 不变量。

首次使用需要安装 cargo-fuzz：

```sh
cargo install cargo-fuzz
```

短 smoke：

```sh
RUSTFLAGS="--cfg fuzzing" cargo check --manifest-path fuzz/Cargo.toml
cargo +nightly fuzz run parser -- -max_total_time=60
cargo +nightly fuzz run typecheck -- -max_total_time=60
cargo +nightly fuzz run verifier -- -max_total_time=60
```

`scripts/release-gate.sh` 默认不跑 fuzz，避免每次本地 release gate 变慢。需要把三项目标接入同一门禁时，使用：

```sh
NOX_RELEASE_GATE_FUZZ=1 NOX_FUZZ_TIME=60 scripts/release-gate.sh
```

property failure export 和 coverage 也作为 opt-in release-gate 分层，默认不跑，供 CI 或 release
operator 在需要更深质量证据时显式打开：

```sh
NOX_RELEASE_GATE_PROPERTY=1 scripts/release-gate.sh
NOX_RELEASE_GATE_COVERAGE=1 scripts/release-gate.sh
```

新增 seed corpus 时放到 `fuzz/corpus/<target>/`，优先放最小、可解释、能覆盖真实语法边界的 `.nox`
输入。崩溃样本先最小化，再判断是否应进入 `tests/malformed/`、`tests/fixtures/` 或继续只保留在
fuzz corpus；不要把随机大样本直接提交。

## Sanitizer / Valgrind 验证

阶段 15 新增 sanitizer smoke，用于在 release 前复查 heap 与 C ABI 边界：

```sh
scripts/sanitizer-smoke.sh
```

该脚本执行三类检查：

- `RUSTFLAGS="-Z sanitizer=address" cargo +nightly test -p nox_core ... --target x86_64-unknown-linux-gnu`，
  覆盖 C ABI owning handle、嵌套 heap 值释放和 option/result handle 生命周期。
- `RUSTFLAGS="-Z sanitizer=thread" cargo +nightly test -Z build-std -p nox_core ...`，覆盖宿主
  callback 返回值释放路径。TSan 需要 nightly `rust-src` 组件；缺失时先运行
  `rustup component add rust-src --toolchain nightly-x86_64-unknown-linux-gnu`。
- `valgrind --leak-check=full` 编译并运行 `examples/embed/c_embedding.c`，把 C embedding smoke 放到
  Valgrind 下检查 definite / indirect / possible leak。

脚本默认使用 `$HOME/.cargo/bin/cargo +nightly` 和 `valgrind`；需要覆盖时可设置
`CARGO_NIGHTLY=/path/to/cargo`、`NOX_SANITIZER_TARGET=<triple>`、`VALGRIND=/path/to/valgrind`。
`scripts/release-gate.sh` 默认不跑 sanitizer；需要接入同一门禁时使用：

```sh
NOX_RELEASE_GATE_SANITIZER=1 scripts/release-gate.sh
```

Sanitizer 报告视为真实 release blocker；先最小化输入或测试，再修实现，不要通过关闭测试绕过。

## 修改规则

- 语言新增语法时，同步 parser、type checker、bytecode、VM、示例、负向 fixture、文档和 CLI 测试。
- 系统能力放在 `crates/nox`，不要塞进 `nox_core`。
- 公开 Rust API、C ABI、CLI JSON 或 LSP 输出时，先写清兼容边界。
- 新增或拆分诊断 code 时，同步 [诊断 code](diagnostics.md)，JSON/LSP 测试优先断言
  code、span/range 和 source。
- 文档中的实现状态要跟代码一致；已实现行为写成事实，未来计划写成计划。
- 不把 `target/`、本地 agent 配置或临时二进制提交到源码树。
