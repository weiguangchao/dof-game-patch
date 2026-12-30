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
  - `log_path`（默认同目录 `dof_game_patch.log`）：日志文件路径（相对路径按 `df_game_r` 所在目录解析）。
- **环境变量覆盖**：`DOF_DISABLE_CH1_SYNC=0|1`（亦接受 `true`/`false`/`on`/`off`）。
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

