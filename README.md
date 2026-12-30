# dof-game-patch

面向 DOF Linux 32 位游戏服务端 `df_game_r` 的 `LD_PRELOAD` 内存补丁库（`libdof_game_patch.so`）。

## 解决的问题

`df_game_r` 在以 **1 频道**（如 `siroco01`、`cain01`）启动或重启时，会在 `GlobalData::Init()` 中启用 `CSyncScript`，清空并全量从 `Script.pvf` 重新导出数十 MB 资料表到 `<前缀>_web`、`quest_category` 等表，导致：

- 1 频道启动耗时长达数分钟（内存紧张时更久）；
- `<前缀>_web` 急剧膨胀、备份体积增大；
- 手动维护的资料表内容在重启后被清空覆盖。

`libdof_game_patch.so` 通过 `LD_PRELOAD` 注入 `df_game_r`，在 `main()` 执行前的 ELF `.init_array` 阶段进行特征码校验，将 `GlobalData::Init()` 中启用 1 频道同步的标志位由 `1` 改为 `0`，从而安全跳过全量导表流程。

## 快速使用

将 `libdof_game_patch.so` 放置到 `/home/neople/game/`，启动 `df_game_r` 时通过 `LD_PRELOAD` 加载：

```bash
LD_PRELOAD=/home/neople/game/libdof_game_patch.so /home/neople/game/df_game_r siroco01 start
```

库在初始化时仅对 `/proc/self/exe` 为 `df_game_r` 的进程生效，并自动从 `LD_PRELOAD` 中移除自身条目，避免污染子进程。

## 配置

默认无需任何配置文件即可生效（`disable_channel1_sync = true`）。如需自定义，可按以下优先级配置：

1. 配置文件路径：优先读取 `DOF_GAME_PATCH_CONFIG` 环境变量；未设置时读取 `df_game_r` 同目录下的 `dof-game-patch.json`（文件不存在则使用默认值，不阻塞启动）。
2. JSON 字段：
   ```json
   {
     "disable_channel1_sync": true,
     "log_path": "dof_game_patch.log"
   }
   ```
3. 环境变量覆盖：`DOF_DISABLE_CH1_SYNC=0|1`（优先级高于配置文件）。

日志默认追加写入 `df_game_r` 同目录的 `dof_game_patch.log`（或在配置文件中通过 `log_path` 指定）。

## 构建与测试

```bash
# 本地格式、Lint 与单元测试
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo clippy --all-targets --target i686-unknown-linux-gnu -- -D warnings
cargo test

# 交叉编译 CentOS 7 兼容的 32 位共享库（glibc <= 2.17）
rustup target add i686-unknown-linux-gnu
cargo zigbuild --release --target i686-unknown-linux-gnu.2.17
```

更多技术细节、补丁点位、符号版本验证与实机验收记录见 [docs/implementation.md](docs/implementation.md)。
