# libdof_game_patch.so 已实现补丁与技术说明

本文档记录 `dof-game-patch` 的补丁点位、字节特征、加载与安全机制、配置项以及 CentOS 7 实机验收结果。

## 1. 目标二进制信息

验证基于本地 `dof-install/df_game_r`：

- 格式：`ELF 32-bit LSB executable, Intel 80386, version 1 (SYSV), dynamically linked, interpreter /lib/ld-linux.so.2, for GNU/Linux 2.6.9, with debug_info, not stripped`
- 类型：`ET_EXEC`（非 PIE，固定基址 `0x08048000`）
- 入口点：`0x0807e910`

## 2. 已实现补丁清单

### `disable_channel1_sync` — 跳过 1 频道启动全量导表

- **源码位置**：`src/patches.rs` (`DISABLE_CHANNEL1_SYNC_PATCH`)
- **目标函数**：`GlobalData::Init()`
- **上下文虚拟地址**：`0x0829c067`（文件偏移 `0x254067`）
- **14 字节完整特征（原始字节）**：

```text
0x0829c067: 3b 45 d0     cmpl   -0x30(%ebp), %eax
0x0829c06a: 0f 94 c0     sete   %al
0x0829c06d: 84 c0        testb  %al, %al
0x0829c06f: 74 04        je     +4
0x0829c071: c6 45 d7 01  movb   $0x1, -0x29(%ebp)
```

- **补丁修改**：只读校验完整 14 字节后，仅将偏移 `+13`（`0x0829c074`）处的 `0x01` 修改为 `0x00`（`movb $0x0, -0x29(%ebp)`），使后续调用 `CSyncScript::SetEnable(false)`，从而在 1 频道启动或重启时跳过清空并从 `Script.pvf` 全量导出 `<前缀>_web`、`quest_category`、`charac_action_point_desc`、`skill_index`、`charac_advance_altar_item_desc` 等表的流程。
- **幂等与安全**：
  - 若目标地址已为补丁后字节，返回 `AlreadyApplied`；
  - 若目标地址与完整 14 字节特征不匹配，返回 `UnexpectedBytes` 并安全跳过（绝不盲写）；
  - 写入时通过 `mprotect` 按页对齐切换为 `PROT_READ | PROT_WRITE`，写入后立即恢复 `PROT_READ | PROT_EXEC`（不使用 `PROT_WRITE | PROT_EXEC`）。

### `tod_allow_reenter` — 绝望之塔当日通关后继续用门票续打

- **源码位置**：`src/patches.rs` (`TOD_ALLOW_REENTER_PATCH`)
- **目标函数**：`TowerOfDespairMgr::CheckEnterable(CUser*, const CDungeon*)`
- **上下文虚拟地址**：`0x0864415f`（18 字节完整特征）

```text
0x0864415f: 8b 45 0c        movl   0xc(%ebp), %eax
0x08644162: 89 04 24        movl   %eax, (%esp)
0x08644165: e8 32 17 b0 ff  calll  0x814589c <CUser::isGMUser()>
0x0864416a: 83 f0 01        xorl   $0x1, %eax
0x0864416d: 84 c0           testb  %al, %al
0x0864416f: 74 47           je     0x86441b8
```

- **补丁修改**：只读校验 18 字节特征后，将偏移 `+16`（`0x0864416f`）处的 `0x74`（`je +0x47`）改写为 `0xEB`（`jmp +0x47`），跳过 `CheckDailyScheduleTime(..., state->getLastClearTime(), ...)` 同日通关锁，直接落到 `0x086441b8` 继续执行绝望之邀请函（`4473`）持有与数量校验，且 `CDungeon_TowerOfDespair::_do_after_dungeon_start` 仍按原逻辑扣减 1 张门票。

### `tod_skip_user_apc` — 跳过绝望之塔每 10 层玩家 APC（保留第 100 层）

- **源码位置**：`src/patches.rs` (`TOD_SKIP_USER_APC_HOOK`、`hooks::hook_tod_layer_add`)
- **目标函数**：`TOD_UserState::getTodayEnterLayer() const`（调用 `TOD_Layer::operator+(int)` 点位）
- **上下文虚拟地址**：`0x08643850`（23 字节完整特征，含 `0x0864385f` 处 `call 0x86439c8` 与 `0x08643864` 处 `subl $0x4, %esp`）
- **补丁修改**：将 `0x0864385f` 的 `call rel32` 重定向到 `libdof_game_patch.so` 内的标准 cdecl 函数 `hook_tod_layer_add(sret, layer_ptr, delta)`，并将紧随其后的 3 字节 `subl $0x4, %esp`（原用于补偿 SysV i386 sret 被调方 `ret $4`）替换为 `90 90 90`（`nop`）。
- **逻辑**：当已通关层 `last_clear_layer` 满足 `layer % 10 == 9 && layer < 99`（对应准备进入第 `10 / 20 / … / 90` 层玩家 APC）时，原地将其 `+1`（跳过玩家 APC 层进入 `11 / 21 / … / 91` 层）；第 100 层（`last_clear_layer == 99`）保持不跳过，超过 100 层回卷到第 1 层。

### `tod_fix_gold_deduct` — 修复绝望之塔入场错扣金币与 0 金币无法进图

- **源码位置**：`src/patches.rs` (`TOD_FIX_GOLD_DEDUCT_HOOK`、`hooks::hook_use_ancient_dungeon_items`)
- **目标函数**：`CParty::checkInoutConditionDungeon` 调用 `CParty::UseAncientDungeonItems` 点位（`0x085abf3b`）
- **根因**：`CParty::CheckEnterAncientDungeon`（`0x0859e546`）对绝望之塔提前 `return 1` 导致 `ancientItems[4]` 与 `itemParams[4]` 保持全 0，但紧随其后的 `CParty::UseAncientDungeonItems`（`0x0859eac2`）遗漏了 `isTowerOfDespairDungeon()` 判别，把 `[required item] 4473 1 1` 带入 `delete_item(INVEN_TYPE_EQUIP(1), slot=0, count=1)`，误触金币槽 `use_money(1)`（0 金币时进图失败，有金币时错扣 1 金币并下发异常槽位 0 更新包）。
- **补丁修改**：先只读校验 `CDungeon::isTowerOfDespairDungeon() const`（`0x0822b4fa`，25 字节）与 `0x085abf2e` 处 23 字节上下文，再将 `0x085abf3b` 的 `call rel32` 重定向至 `hook_use_ancient_dungeon_items`：通过 `black_box` 间接绝对调用 `CDungeon::isTowerOfDespairDungeon`（避免 ASLR 共享库中的 PIC 相对 `e8` 偏移失效），若为绝望之塔（或 `dungeon` 为空）直接返回 `1`，否则透传调用原 `CParty::UseAncientDungeonItems`（`0x0859eac2`）。

## 3. 加载方式与安全守卫

- **入口**：ELF `.init_array` 构造函数（`src/lib.rs`），通过 `AtomicBool` 保证单进程仅初始化一次。
- **进程守卫**：检查 `/proc/self/exe` 文件名，**仅当严格等于 `df_game_r` 时生效**，避免通过 `LD_PRELOAD` 影响 shell 或其他工具。
- **子进程隔离**：初始化阶段从环境变量 `LD_PRELOAD` 中剥离 `libdof_game_patch*` 条目（无其他项时直接移除 `LD_PRELOAD`），防止污染 `df_game_r` 派生的子进程。

加载命令示例：

```bash
LD_PRELOAD=/home/neople/game/libdof_game_patch.so /home/neople/game/df_game_r siroco01 start
```

## 4. 配置与日志

- **配置文件**：优先 `DOF_GAME_PATCH_CONFIG` 指定路径，否则读取 `df_game_r` 同目录的 `dof-game-patch.json`（文件不存在时使用默认值，不阻塞启动）。
- **配置项**：
  - `disable_channel1_sync`（默认 `true`）：是否禁用 1 频道导表。
  - `tod_allow_reenter`（默认 `true`）：是否允许绝望之塔当日通关后继续持门票续打。
  - `tod_skip_user_apc`（默认 `true`）：是否跳过绝望之塔每 10 层（10/20/…/90 层）玩家 APC（保留第 100 层）。
  - `tod_fix_gold_deduct`（默认 `true`）：是否修复绝望之塔入场错扣金币 / 0 金币无法进图。
  - `log_path`（默认同目录 `dof_game_patch.log`）：日志文件路径（相对路径按 `df_game_r` 所在目录解析）。
- **环境变量覆盖**：`DOF_DISABLE_CH1_SYNC`、`DOF_TOD_ALLOW_REENTER`、`DOF_TOD_SKIP_USER_APC`、`DOF_TOD_FIX_GOLD_DEDUCT`（均接受 `0`/`1`/`true`/`false`/`yes`/`no`/`on`/`off`）。
- **日志内容**：按 `[YYYY-MM-DD HH:MM:SS][pid=<PID>][dof_game_patch]` 格式追加写入，记录工作目录、命令行频道名、配置来源与开关、以及各补丁应用状态（`Applied` / `AlreadyApplied` / `Skipped` / `Error`）。

## 5. 32 位 CentOS 7 构建与符号兼容校验

构建命令（macOS 交叉编译，限定 glibc ≤ 2.17）：

```bash
rustup target add i686-unknown-linux-gnu
cargo zigbuild --release --target i686-unknown-linux-gnu.2.17
```

产物路径：`target/i686-unknown-linux-gnu/release/libdof_game_patch.so`（约 2.1 MB，保留 DWARF debug info）。

产物属性核验结果：

- `file`：`ELF 32-bit LSB shared object, Intel 80386, version 1 (SYSV), dynamically linked, with debug_info, not stripped`
- `.init_array` 节存在（Size 8 bytes）
- `readelf -V` / `llvm-objdump -T` 核验所有动态符号版本需求：
  - `libc.so.6`：`GLIBC_2.0`、`GLIBC_2.1`、`GLIBC_2.2`、`GLIBC_2.2.4`、`GLIBC_2.3`、`GLIBC_2.3.4`
  - `ld-linux.so.2`：`GLIBC_2.3`
  - `libpthread.so.0`：`GLIBC_2.1`
  - `libdl.so.2`：`GLIBC_2.0`
  - 最高符号版本为 **`GLIBC_2.3.4`**（远低于 CentOS 7 的 `GLIBC_2.17`）。
- CentOS 7 实机 `ldd /home/neople/game/libdof_game_patch.so` 全部正常解析，无缺库。

## 6. CentOS 7 实机验收记录

验收环境：临时 CentOS 7.9 VM（`2c / 3072 MB + 6 GB swap`），由 `dof-install/dof.sh --local -m standalone --region 3:1` 部署希洛克 1 频道（`siroco01`）与 `dof-gateway`（端口 `8000`）。

### 6.1 补丁实效与重启验证

| 检查项 | 启动前基线 | 首次启动后 | 二次重启后 | 结论 |
| --- | --- | --- | --- | --- |
| 1 频道就绪耗时（至 5 条 GeoIP 日志） | — | **23 s**（`08:58:28` → `08:58:51`） | **22 s**（`08:59:29` → `08:59:51`） | PASS（原版未打补丁约 2.5–6 min） |
| `dof_game_patch.log` 补丁状态 | — | `status=Applied @ 0x0829c067` | `status=Applied @ 0x0829c067` | PASS |
| `taiwan_siroco.quest_category` 哨兵 `(999999, "DOF_PATCH_SENTINEL")` | 存在（总 2756 行） | 存在（总 2756 行） | 存在（总 2756 行） | PASS（未被清空覆盖） |
| `taiwan_siroco_web`（14 张导出表） | 0 行 / 0.04 MB | 0 行 / 0.04 MB | 0 行 / 0.04 MB | PASS（未导表膨胀） |
| 五国 GeoIP / 无 `SIGSEGV` / 端口监听 | — | 5 条 / 无 / `7001,30001` 监听 | 5 条 / 无 / `7001,30001` 监听 | PASS |
| 非 `df_game_r` 进程守卫 | — | `/bin/true` 与 `/lib/ld-linux.so.2` 均跳过且不写日志 | — | PASS |

注：`df_game_r` 启动后会 `fork()` 守护进程化，初始化阶段通过 `unsetenv` 从用户态 `environ` 中移除了 `libdof_game_patch` 的 `LD_PRELOAD` 条目，确保其派生的子进程执行 `execve` 时不再继承（Linux `/proc/<pid>/environ` 显示的是 `execve` 时的内核初始栈快照，不影响子进程隔离）。

### 6.2 客户端端到端登录 1 频道验证

- 账号 `gwtest01`（`UID=18000000`）经真实网关登录，进入希洛克 1 频道 **`ch01.亡者峡谷`**（端口 `30001`）：
  - 第 1 次建角运行（`run_id=dof_1798592636_06fe9d`）：创建鬼剑士角色 `patchone`（`charac_no=1`，`HEX=70617463686F6E65`）并进入开场动画，`dof_vm.py evidence verify` 返回 `errors: []`（退出码 `0`）。
  - 第 2 次进图运行（`run_id=dof_1798592738_40d770`）：`patchone` 进入 `ch01.亡者峡谷` 赛丽亚房间（`state: 0 -> 1, in_game=true`），截图清晰显示右上角 `ch01.亡者峡谷` 与角色在场，`evidence verify --character 1` 返回 `errors: []`（退出码 `0`），频道日志命中 `Inter_MonitorLoginOK() mid(18000000)`，无 `DisConnSig` 与 `SIGSEGV`，无 VEH 崩溃。
- 验收完成后 `taiwan_siroco.quest_category` 哨兵与 `taiwan_siroco_web` 仍保持 0 变化。

### 6.3 绝望之塔三项修复实机 A/B 验收记录

验收环境：临时 CentOS 7.9 VM（`dof-test-tod`，`2c / 3072 MB + 4 GB swap`，IP `192.168.130.52`），希洛克 1 频道 `ch01.亡者峡谷`（`siroco01`，端口 `30001`）+ `dof-gateway`（端口 `8000`），测试角色 `todtest`（`charac_no=1`，`Lv.70`，`UID=18000000`）。全部 4 项补丁启动时命中 `status=Applied`，五国 GeoIP 正常，无 `SIGSEGV` 与客户端 VEH 崩溃。

| 验证项 | 未启用补丁（A/B 对照） | 启用补丁（实机验证） | 结论 |
| --- | --- | --- | --- |
| `tod_fix_gold_deduct`（0 金币进第 1 层） | 停留在选图 `state: 2` 无法进图，`Log*.cri` 记录 `CParty::UseAncientDungeonItems, delete_item failed , User ch=1 , 0 1`（`dof_1798615832_2c240c`） | 0 金币成功进入第 1 层（击遇 `虔诚的费纳音`），`money` 保持 `0`，无报错（`dof_1798615349_a90737`） | PASS |
| `tod_fix_gold_deduct`（1000 金币进塔） | `money` 由 `1000` 错扣为 `999`（`dof_1798616124_9e71fb`、`dof_1798616268_e5a360`） | `money` 保持 `1000` 未扣减（`dof_1798615457_6a1278`、`dof_1798615587_8c6967`） | PASS |
| `tod_skip_user_apc`（`last_clear_layer=9`） | `last_clear_layer` 保持 `9`，进入第 10 层（本 PVF 映射 `11016` 的 `Lv.70 神枪手娜娜`）（`dof_1798616268_e5a360`） | 跳过第 10 层进入第 11 层（`Lv.70 王的女人 - 莱伊`），数据库 `last_clear_layer` 推进为 `10`（`dof_1798615457_6a1278`） | PASS |
| `tod_skip_user_apc`（第 100 层边界） | — | `last_clear_layer=99` 正常进入第 100 层（左上角 `100`，`Lv.92 神剑梁月`），未被跳过（`dof_1798615690_638220`） | PASS |
| `tod_allow_reenter`（非 GM 当日已通关持门票续打） | 在非 GM 对照（`isGMUser` 返回 `0`）下，当日已通关（`today_enter_count=1, last_clear_date=NOW()`）携 4 张 `4473` 仍被阻断在 `state: 2`，`today_enter_count` 保持 `1`（`dof_1798616402_7f26ba`） | 同非 GM 进程与同数据库状态开启 `tod_allow_reenter=true` 后成功进入第 2 层（`Lv.70 村长哈克`，左上角 `2`），`today_enter_count` 变为 `2`，准确消耗 1 张绝望之邀请函，金币保持 `1000`（`dof_1798616522_1f5a40`） | PASS |

注：上述每一轮客户端运行均在 `--keep-alive` 期间通过 `dof_vm.py evidence verify` 核验（`errors: []`，频道日志命中 `Inter_MonitorLoginOK`、无 `DisConnSig` 与 `SIGSEGV`）。社区常见 `df_game_r` 二进制（`a6f79ea0...`）已预先改写 `CUser::isGMUser()` 恒返回 `1`，因此在测试机上以临时将 `0x081458a2` 改为 `return 0` 的非 GM 对照副本完成了 `tod_allow_reenter` 的真实 A/B 验收。

