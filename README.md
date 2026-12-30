# dof-game-patch

面向 DOF Linux 32 位游戏服务端 `df_game_r` 的 `LD_PRELOAD` 内存补丁库（`libdof_game_patch.so`）。

## 解决的问题

`libdof_game_patch.so` 通过 `LD_PRELOAD` 注入 `df_game_r`，在 `main()` 执行前的 ELF `.init_array` 阶段完成特征码校验后按需应用以下修复（全部默认启用）：

1. **`disable_channel1_sync`（跳过 1 频道启动全量导表）**：将 `GlobalData::Init()` 中启用 `CSyncScript` 的标志位由 `1` 改为 `0`，避免 1 频道（如 `siroco01`、`cain01`）启动或重启时清空并全量从 `Script.pvf` 导出 `<前缀>_web`、`quest_category` 等表，大幅缩短启动耗时并防止表膨胀或手工数据被覆盖。
2. **`tod_allow_reenter`（绝望之塔门票续打）**：跳过 `TowerOfDespairMgr::CheckEnterable()` 的当日通关时间锁，同时保留绝望之邀请函（`4473`）持有与扣减校验，通关后当日仍可用门票继续挑战。
3. **`tod_skip_user_apc`（跳过绝望之塔每 10 层玩家 APC）**：在 `TOD_UserState::getTodayEnterLayer()` 处跳过 10 / 20 / … / 90 层玩家 APC（保留第 100 层），避免 `charac_tower_despair_apc` 角色不足 10 条时进图异常。
4. **`tod_fix_gold_deduct`（修复绝望之塔入场错扣金币）**：在 `CParty::checkInoutConditionDungeon` 调用 `CParty::UseAncientDungeonItems` 处对绝望之塔提前返回 `1`，与 `CheckEnterAncientDungeon` 对齐，修复 0 金币无法进图、有金币错扣 1 金币并下发异常槽位 0 更新包的 Bug。

## 快速使用

将 `libdof_game_patch.so` 放置到 `/home/neople/game/`，启动 `df_game_r` 时通过 `LD_PRELOAD` 加载：

```bash
LD_PRELOAD=/home/neople/game/libdof_game_patch.so /home/neople/game/df_game_r siroco01 start
```

库在初始化时仅对 `/proc/self/exe` 为 `df_game_r` 的进程生效，并自动从 `LD_PRELOAD` 中移除自身条目，避免污染子进程。

## 配置

默认无需任何配置文件即可生效（全部补丁默认开启）。如需自定义，可按以下优先级配置：

1. 配置文件路径：优先读取 `DOF_GAME_PATCH_CONFIG` 环境变量；未设置时读取 `df_game_r` 同目录下的 `dof-game-patch.json`（文件不存在则使用默认值，不阻塞启动）。
2. JSON 字段：
   ```json
   {
     "disable_channel1_sync": true,
     "tod_allow_reenter": true,
     "tod_skip_user_apc": true,
     "tod_fix_gold_deduct": true,
     "log_path": "dof_game_patch.log"
   }
   ```
3. 环境变量覆盖（优先级高于配置文件，均接受 `0`/`1`/`true`/`false`/`yes`/`no`/`on`/`off`）：
   - `DOF_DISABLE_CH1_SYNC`
   - `DOF_TOD_ALLOW_REENTER`
   - `DOF_TOD_SKIP_USER_APC`
   - `DOF_TOD_FIX_GOLD_DEDUCT`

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
