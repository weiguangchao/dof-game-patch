# dof-game-patch

`dof-game-patch` 是面向 DOF Linux 32 位服务端进程 `df_game_r` 的 `LD_PRELOAD` 内存补丁库（`libdof_game_patch.so`），与 `dof-0627_ijl15` 采用同款架构、补丁校验原则及 Clippy / Rustfmt 规范。

- [已实现补丁与技术说明](docs/implementation.md)：记录当前已落地的全部补丁点位、字节特征、加载方式、配置项及实机验收结果；新增或调整补丁后同步更新。

## 开发与检查

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo clippy --all-targets --target i686-unknown-linux-gnu -- -D warnings
cargo test
```

## 32 位 CentOS 7 产物构建（glibc ≤ 2.17）

```bash
cargo zigbuild --release --target i686-unknown-linux-gnu.2.17
```

产物位于 `target/i686-unknown-linux-gnu/release/libdof_game_patch.so`。构建后务必确认：

- 架构为 `ELF 32-bit LSB shared object, Intel 80386`；
- 所有 `GLIBC_*` 符号版本均 ≤ `2.17`（兼容 CentOS 7）。

## 编码与安全规范

- 任何内存写入前必须完整只读校验特征字节；不匹配时安全跳过并记录日志，严禁盲写导致 `SIGSEGV`。
- Linux 代码页写入必须使用 `mprotect` 先设为 `PROT_READ | PROT_WRITE`，写完立即恢复 `PROT_READ | PROT_EXEC`，禁止使用 `PROT_WRITE | PROT_EXEC`。
- 仅在 `/proc/self/exe` 为 `df_game_r` 时生效，并在初始化时移除环境变量 `LD_PRELOAD` 中自身条目，防止污染子进程。
- 所有 `unsafe` 块必须附带 `// SAFETY:` 注释。

## 发版流程

1. 在基于 `main` 的分支更新 `Cargo.toml`（及 `Cargo.lock`）版本号为 `X.Y.Z`，确认以下检查全部通过并合并 PR 到 `main`：
   ```bash
   cargo fmt --check
   cargo clippy --all-targets -- -D warnings
   cargo clippy --all-targets --target i686-unknown-linux-gnu -- -D warnings
   cargo test
   node --test tests/release-notes.test.mjs
   cargo zigbuild --release --target i686-unknown-linux-gnu.2.17
   bash scripts/verify-so.sh target/i686-unknown-linux-gnu/release/libdof_game_patch.so
   ```
2. 在 `main` 目标提交上推送 `vX.Y.Z` tag。`Release` 工作流会校验 tag 位于 `origin/main` 且与 `Cargo.toml` 版本一致、运行全部检查与 `verify-so.sh`、生成发布说明并发布 `libdof_game_patch.so` 与 `SHA256SUMS` 到 GitHub Releases（若仓库配置了 `OPENAI_BASE_URL` / `OPENAI_API_KEY` / `OPENAI_MODEL` Secrets 则自动生成亮点摘要，否则自动回退为 GitHub 生成的 changelog）。
3. 若需要同步更新服务端安装包，将发布好的 `libdof_game_patch.so` 放入 `dof-install/Game/home/neople/game/libdof_game_patch.so`（核对 `SHA256SUMS`）后再执行 `dof-install` 发版。
