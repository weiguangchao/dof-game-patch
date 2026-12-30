use crate::config::Config;
use crate::log;
use crate::memory::{PatchError, PatchStatus, build_call_rel32_replacement, diff_span};

pub(crate) struct StaticPatch {
    pub(crate) name: &'static str,
    pub(crate) address: usize,
    pub(crate) expected: &'static [u8],
    pub(crate) replacement: &'static [u8],
}

pub(crate) struct CallHookPatch {
    pub(crate) name: &'static str,
    pub(crate) address: usize,
    pub(crate) expected: &'static [u8],
    pub(crate) call_offset: usize,
    pub(crate) trailing_nops: usize,
    pub(crate) prerequisite: Option<(usize, &'static [u8])>,
}

/// `GlobalData::Init()` channel-1 sync enable assignment in `df_game_r` (non-PIE `0x08048000` base):
///
/// ```text
/// 0x0829c067: 3b 45 d0     cmpl   -0x30(%ebp), %eax
/// 0x0829c06a: 0f 94 c0     sete   %al
/// 0x0829c06d: 84 c0        testb  %al, %al
/// 0x0829c06f: 74 04        je     +4
/// 0x0829c071: c6 45 d7 01  movb   $0x1, -0x29(%ebp)
/// ```
///
/// Patching byte `+13` (`0x0829c074`) from `0x01` to `0x00` forces `CSyncScript::SetEnable(false)`,
/// skipping channel-1 full `Script.pvf` database export on startup and restart.
pub(crate) const DISABLE_CHANNEL1_SYNC_PATCH: StaticPatch = StaticPatch {
    name: "disable_channel1_sync",
    address: 0x0829_C067,
    expected: &[
        0x3B, 0x45, 0xD0, 0x0F, 0x94, 0xC0, 0x84, 0xC0, 0x74, 0x04, 0xC6, 0x45, 0xD7, 0x01,
    ],
    replacement: &[
        0x3B, 0x45, 0xD0, 0x0F, 0x94, 0xC0, 0x84, 0xC0, 0x74, 0x04, 0xC6, 0x45, 0xD7, 0x00,
    ],
};

/// `TowerOfDespairMgr::CheckEnterable(CUser*, const CDungeon*)` daily-clear lockout branch:
///
/// ```text
/// 0x0864415f: 8b 45 0c              movl   0xc(%ebp), %eax
/// 0x08644162: 89 04 24              movl   %eax, (%esp)
/// 0x08644165: e8 32 17 b0 ff        calll  0x814589c <CUser::isGMUser()>
/// 0x0864416a: 83 f0 01              xorl   $0x1, %eax
/// 0x0864416d: 84 c0                 testb  %al, %al
/// 0x0864416f: 74 47                 je     0x86441b8
/// ```
///
/// Changing `je +0x47` (`0x74`) at `0x0864416f` to `jmp +0x47` (`0xEB`) bypasses the same-day
/// `CheckDailyScheduleTime(..., state->getLastClearTime(), ...)` lockout while landing directly at
/// `0x086441b8`, where the ticket (`4473`) existence and stack-count checks still execute.
pub(crate) const TOD_ALLOW_REENTER_PATCH: StaticPatch = StaticPatch {
    name: "tod_allow_reenter",
    address: 0x0864_415F,
    expected: &[
        0x8B, 0x45, 0x0C, 0x89, 0x04, 0x24, 0xE8, 0x32, 0x17, 0xB0, 0xFF, 0x83, 0xF0, 0x01, 0x84,
        0xC0, 0x74, 0x47,
    ],
    replacement: &[
        0x8B, 0x45, 0x0C, 0x89, 0x04, 0x24, 0xE8, 0x32, 0x17, 0xB0, 0xFF, 0x83, 0xF0, 0x01, 0x84,
        0xC0, 0xEB, 0x47,
    ],
};

/// `TOD_UserState::getTodayEnterLayer() const` call to `TOD_Layer::operator+(int)`:
///
/// ```text
/// 0x08643850: c7 44 24 08 01 00 00 00  movl   $0x1, 0x8(%esp)
/// 0x08643858: 89 54 24 04              movl   %edx, 0x4(%esp)   ; &this->m_data.m_todayLayer
/// 0x0864385c: 89 04 24                 movl   %eax, (%esp)      ; sret TOD_Layer*
/// 0x0864385f: e8 64 01 00 00           calll  0x86439c8 <TOD_Layer::operator+(int) const>
/// 0x08643864: 83 ec 04                 subl   $0x4, %esp        ; compensates callee `ret $4`
/// ```
///
/// Redirects the `call` at `+15` (`0x0864385f`) to our plain cdecl `extern "C"` wrapper (which
/// skips floors 10/20/.../90 when `last_clear_layer % 10 == 9 && last_clear_layer < 99`, keeping
/// floor 100) and NOPs the 3-byte `subl $0x4, %esp` at `0x08643864` because a cdecl function
/// returns with plain `ret` instead of `ret $4`.
pub(crate) const TOD_SKIP_USER_APC_HOOK: CallHookPatch = CallHookPatch {
    name: "tod_skip_user_apc",
    address: 0x0864_3850,
    expected: &[
        0xC7, 0x44, 0x24, 0x08, 0x01, 0x00, 0x00, 0x00, 0x89, 0x54, 0x24, 0x04, 0x89, 0x04, 0x24,
        0xE8, 0x64, 0x01, 0x00, 0x00, 0x83, 0xEC, 0x04,
    ],
    call_offset: 15,
    trailing_nops: 3,
    prerequisite: None,
};

/// `CDungeon::isTowerOfDespairDungeon() const` (`0x0822b4fa`) signature verified read-only before
/// installing `TOD_FIX_GOLD_DEDUCT_HOOK`.
pub(crate) const FN_IS_TOD_DUNGEON_ADDR: usize = 0x0822_B4FA;
pub(crate) const FN_IS_TOD_DUNGEON_BYTES: &[u8] = &[
    0x55, 0x89, 0xE5, 0x83, 0xEC, 0x18, 0x8B, 0x45, 0x08, 0x89, 0x04, 0x24, 0xE8, 0xE3, 0xFF, 0xFF,
    0xFF, 0x83, 0xF8, 0x01, 0x0F, 0x94, 0xC0, 0xC9, 0xC3,
];

/// Original `CParty::UseAncientDungeonItems(CDungeon const*, Inven_Item*, int*)` address.
#[cfg(target_os = "linux")]
const FN_USE_ANCIENT_DUNGEON_ITEMS_ADDR: usize = 0x0859_EAC2;

/// `CParty::checkInoutConditionDungeon` call to `CParty::UseAncientDungeonItems`:
///
/// ```text
/// 0x085abf2e: 8b 45 0c              movl   0xc(%ebp), %eax
/// 0x085abf31: 89 44 24 04           movl   %eax, 0x4(%esp)
/// 0x085abf35: 8b 45 08              movl   0x8(%ebp), %eax
/// 0x085abf38: 89 04 24              movl   %eax, (%esp)
/// 0x085abf3b: e8 82 2b ff ff        calll  0x859eac2 <CParty::UseAncientDungeonItems(...)>
/// 0x085abf40: 83 f0 01              xorl   $0x1, %eax
/// 0x085abf43: 84 c0                 testb  %al, %al
/// ```
///
/// Redirects the `call` at `+13` (`0x085abf3b`) to a wrapper that returns `1` immediately when
/// `dungeon->isTowerOfDespairDungeon()` is true (matching `CheckEnterAncientDungeon`), preventing
/// `delete_item(INVEN_TYPE_EQUIP, slot=0, count=1)` from deducting 1 gold or blocking 0-gold entry.
pub(crate) const TOD_FIX_GOLD_DEDUCT_HOOK: CallHookPatch = CallHookPatch {
    name: "tod_fix_gold_deduct",
    address: 0x085A_BF2E,
    expected: &[
        0x8B, 0x45, 0x0C, 0x89, 0x44, 0x24, 0x04, 0x8B, 0x45, 0x08, 0x89, 0x04, 0x24, 0xE8, 0x82,
        0x2B, 0xFF, 0xFF, 0x83, 0xF0, 0x01, 0x84, 0xC0,
    ],
    call_offset: 13,
    trailing_nops: 0,
    prerequisite: Some((FN_IS_TOD_DUNGEON_ADDR, FN_IS_TOD_DUNGEON_BYTES)),
};

/// Returns `true` when the next Tower of Despair floor (`last_clear_layer + 1`) is a player-APC
/// floor (10, 20, ..., 90), preserving floor 100 (`last_clear_layer == 99`).
pub(crate) const fn should_skip_tod_user_apc_layer(last_clear_layer: u16) -> bool {
    last_clear_layer % 10 == 9 && last_clear_layer < 99
}

/// Applies the player-APC floor skip to `last_clear_layer` in place and computes the resulting
/// `TOD_Layer` value for `TOD_Layer::operator+(delta)` (wrapping values `> 100` to `1`).
pub(crate) fn advance_tod_layer_for_entry(last_clear_layer: &mut u16, delta: i32) -> u16 {
    if should_skip_tod_user_apc_layer(*last_clear_layer) {
        *last_clear_layer += 1;
    }
    let sum = i32::from(*last_clear_layer).wrapping_add(delta) as u16;
    if sum > 100 { 1 } else { sum }
}

#[cfg(target_os = "linux")]
mod hooks {
    use std::ffi::c_void;

    use super::{
        FN_IS_TOD_DUNGEON_ADDR, FN_USE_ANCIENT_DUNGEON_ITEMS_ADDR, advance_tod_layer_for_entry,
    };

    type IsTodDungeonFn = unsafe extern "C" fn(*const c_void) -> u8;
    type UseAncientDungeonItemsFn =
        unsafe extern "C" fn(*mut c_void, *const c_void, *mut c_void, *mut libc::c_int) -> u8;

    /// Plain cdecl replacement for `TOD_Layer::operator+(int)` called from
    /// `TOD_UserState::getTodayEnterLayer` (`0x0864385f`, with `subl $0x4, %esp` NOPed).
    pub(super) unsafe extern "C" fn hook_tod_layer_add(
        sret: *mut u16,
        layer_ptr: *mut u16,
        delta: libc::c_int,
    ) -> *mut u16 {
        let next_layer = if layer_ptr.is_null() {
            1
        } else {
            // SAFETY: `layer_ptr` is `&this->m_data.m_todayLayer` (`u16`) inside `TOD_UserState`.
            let layer = unsafe { &mut *layer_ptr };
            advance_tod_layer_for_entry(layer, delta)
        };
        if !sret.is_null() {
            // SAFETY: `sret` is the caller-provided `TOD_Layer` (2-byte `u16`) output slot.
            unsafe {
                *sret = next_layer;
            }
        }
        sret
    }

    /// Replacement for `CParty::UseAncientDungeonItems` called from
    /// `CParty::checkInoutConditionDungeon` (`0x085abf3b`).
    pub(super) unsafe extern "C" fn hook_use_ancient_dungeon_items(
        party: *mut c_void,
        dungeon: *const c_void,
        items: *mut c_void,
        param: *mut libc::c_int,
    ) -> u8 {
        if dungeon.is_null() {
            return 1;
        }
        // SAFETY: `FN_IS_TOD_DUNGEON_ADDR` is verified before installing this hook to match
        // `CDungeon::isTowerOfDespairDungeon() const` in `df_game_r`, and `dungeon` is non-null.
        // `black_box` forces an indirect `call *reg` to the absolute non-PIE address instead of
        // an invalid PIC-relative `e8 rel32` displacement from the ASLR-loaded shared library.
        let is_tod: IsTodDungeonFn =
            unsafe { std::mem::transmute(std::hint::black_box(FN_IS_TOD_DUNGEON_ADDR)) };
        // SAFETY: `dungeon` is the valid `CDungeon const*` forwarded from the game server caller.
        if unsafe { is_tod(dungeon) } != 0 {
            return 1;
        }
        // SAFETY: `FN_USE_ANCIENT_DUNGEON_ITEMS_ADDR` is the unmodified original function
        // `CParty::UseAncientDungeonItems`, called via indirect `call *reg` to its absolute
        // non-PIE address with identical cdecl arguments.
        let orig: UseAncientDungeonItemsFn =
            unsafe { std::mem::transmute(std::hint::black_box(FN_USE_ANCIENT_DUNGEON_ITEMS_ADDR)) };
        // SAFETY: Arguments are forwarded verbatim from `CParty::checkInoutConditionDungeon`.
        unsafe { orig(party, dungeon, items, param) }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PatchOutcome {
    Applied,
    AlreadyApplied,
    Skipped(&'static str),
    Error(PatchError),
}

pub(crate) fn apply_all(cfg: &Config) {
    apply_and_log_static(
        &DISABLE_CHANNEL1_SYNC_PATCH,
        cfg.disable_channel1_sync,
        apply_live_patch,
    );
    apply_and_log_static(
        &TOD_ALLOW_REENTER_PATCH,
        cfg.tod_allow_reenter,
        apply_live_patch,
    );

    #[cfg(target_os = "linux")]
    let (tod_skip_target, tod_gold_target) = (
        hooks::hook_tod_layer_add as *const () as usize,
        hooks::hook_use_ancient_dungeon_items as *const () as usize,
    );
    #[cfg(not(target_os = "linux"))]
    let (tod_skip_target, tod_gold_target) = (0usize, 0usize);

    apply_and_log_call_hook(
        &TOD_SKIP_USER_APC_HOOK,
        cfg.tod_skip_user_apc,
        tod_skip_target,
        verify_live_bytes,
        apply_live_patch,
    );
    apply_and_log_call_hook(
        &TOD_FIX_GOLD_DEDUCT_HOOK,
        cfg.tod_fix_gold_deduct,
        tod_gold_target,
        verify_live_bytes,
        apply_live_patch,
    );
}

fn verify_live_bytes(address: usize, expected: &[u8]) -> Result<(), PatchError> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: Only invoked with verified fixed non-PIE `df_game_r` code addresses.
        unsafe { crate::memory::verify_expected_bytes(address, expected) }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (address, expected);
        Err(PatchError::InvalidSpec(
            "df_game_r live memory patching is only supported on Linux",
        ))
    }
}

fn apply_live_patch(
    address: usize,
    expected: &[u8],
    replacement: &[u8],
) -> Result<PatchStatus, PatchError> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: Only invoked with verified fixed non-PIE `df_game_r` code addresses, and
        // `verify_and_patch` validates the entire signature before writing changed bytes.
        unsafe { crate::memory::verify_and_patch(address, expected, replacement) }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (address, expected, replacement);
        Err(PatchError::InvalidSpec(
            "df_game_r live memory patching is only supported on Linux",
        ))
    }
}

pub(crate) fn apply_static_patch_with<F>(
    patch: &StaticPatch,
    enabled: bool,
    apply_fn: F,
) -> PatchOutcome
where
    F: FnOnce(usize, &[u8], &[u8]) -> Result<PatchStatus, PatchError>,
{
    if !enabled {
        return PatchOutcome::Skipped("disabled by config");
    }

    match apply_fn(patch.address, patch.expected, patch.replacement) {
        Ok(PatchStatus::Applied) => PatchOutcome::Applied,
        Ok(PatchStatus::AlreadyApplied) => PatchOutcome::AlreadyApplied,
        Err(err) => PatchOutcome::Error(err),
    }
}

pub(crate) fn apply_call_hook_with<V, F>(
    hook: &CallHookPatch,
    enabled: bool,
    target_address: usize,
    verify_fn: V,
    apply_fn: F,
) -> PatchOutcome
where
    V: FnOnce(usize, &[u8]) -> Result<(), PatchError>,
    F: FnOnce(usize, &[u8], &[u8]) -> Result<PatchStatus, PatchError>,
{
    if !enabled {
        return PatchOutcome::Skipped("disabled by config");
    }
    if let Some((req_addr, req_bytes)) = hook.prerequisite
        && let Err(err) = verify_fn(req_addr, req_bytes)
    {
        return PatchOutcome::Error(err);
    }

    let replacement = match build_call_rel32_replacement(
        hook.address,
        hook.expected,
        hook.call_offset,
        target_address,
        hook.trailing_nops,
    ) {
        Ok(bytes) => bytes,
        Err(err) => return PatchOutcome::Error(err),
    };

    match apply_fn(hook.address, hook.expected, &replacement) {
        Ok(PatchStatus::Applied) => PatchOutcome::Applied,
        Ok(PatchStatus::AlreadyApplied) => PatchOutcome::AlreadyApplied,
        Err(err) => PatchOutcome::Error(err),
    }
}

fn apply_and_log_static<F>(patch: &StaticPatch, enabled: bool, apply_fn: F)
where
    F: FnOnce(usize, &[u8], &[u8]) -> Result<PatchStatus, PatchError>,
{
    let outcome = apply_static_patch_with(patch, enabled, apply_fn);
    let detail = diff_span(patch.expected, patch.replacement).map_or_else(
        || format!("@ {:#010x}", patch.address),
        |(start, end)| {
            format!(
                "@ {:#010x} (write +{start} => {:#010x}, {}B)",
                patch.address,
                patch.address + start,
                end - start
            )
        },
    );
    log_outcome(patch.name, patch.address, &detail, &outcome);
}

fn apply_and_log_call_hook<V, F>(
    hook: &CallHookPatch,
    enabled: bool,
    target_address: usize,
    verify_fn: V,
    apply_fn: F,
) where
    V: FnOnce(usize, &[u8]) -> Result<(), PatchError>,
    F: FnOnce(usize, &[u8], &[u8]) -> Result<PatchStatus, PatchError>,
{
    let outcome = apply_call_hook_with(hook, enabled, target_address, verify_fn, apply_fn);
    let detail = format!(
        "@ {:#010x} (call {:#010x} -> {target_address:#010x}, trailing_nops={})",
        hook.address,
        hook.address + hook.call_offset,
        hook.trailing_nops
    );
    log_outcome(hook.name, hook.address, &detail, &outcome);
}

fn log_outcome(name: &str, address: usize, applied_detail: &str, outcome: &PatchOutcome) {
    match outcome {
        PatchOutcome::Applied => {
            log::info(&format!("patch [{name}] status=Applied {applied_detail}"));
        }
        PatchOutcome::AlreadyApplied => {
            log::info(&format!(
                "patch [{name}] status=AlreadyApplied @ {address:#010x}"
            ));
        }
        PatchOutcome::Skipped(reason) => {
            log::info(&format!("patch [{name}] status=Skipped ({reason})"));
        }
        PatchOutcome::Error(err) => {
            log::info(&format!("patch [{name}] status=Error: {err}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel1_sync_patch_spec_is_exact() {
        let p = &DISABLE_CHANNEL1_SYNC_PATCH;
        assert_eq!(p.address, 0x0829_C067);
        assert_eq!(p.expected.len(), 14);
        assert_eq!(p.replacement.len(), 14);
        assert_eq!(diff_span(p.expected, p.replacement), Some((13, 14)));
        assert_eq!(p.address + 13, 0x0829_C074);
        assert_eq!(p.expected[13], 0x01);
        assert_eq!(p.replacement[13], 0x00);
    }

    #[test]
    fn tod_allow_reenter_patch_spec_is_exact() {
        let p = &TOD_ALLOW_REENTER_PATCH;
        assert_eq!(p.address, 0x0864_415F);
        assert_eq!(p.expected.len(), 18);
        assert_eq!(p.replacement.len(), 18);
        assert_eq!(diff_span(p.expected, p.replacement), Some((16, 17)));
        assert_eq!(p.address + 16, 0x0864_416F);
        assert_eq!(p.expected[16], 0x74);
        assert_eq!(p.replacement[16], 0xEB);
    }

    #[test]
    fn tod_call_hook_specs_match_call_targets() {
        let skip = &TOD_SKIP_USER_APC_HOOK;
        assert_eq!(skip.address + skip.call_offset, 0x0864_385F);
        assert_eq!(skip.expected[skip.call_offset], 0xE8);
        let skip_rel = i32::from_le_bytes(
            skip.expected[skip.call_offset + 1..skip.call_offset + 5]
                .try_into()
                .expect("4-byte rel32"),
        );
        assert_eq!(
            (skip.address + skip.call_offset + 5) as i64 + i64::from(skip_rel),
            0x0864_39C8
        );
        assert_eq!(
            &skip.expected[skip.call_offset + 5..skip.call_offset + 8],
            &[0x83, 0xEC, 0x04]
        );

        let gold = &TOD_FIX_GOLD_DEDUCT_HOOK;
        assert_eq!(gold.address + gold.call_offset, 0x085A_BF3B);
        assert_eq!(gold.expected[gold.call_offset], 0xE8);
        let gold_rel = i32::from_le_bytes(
            gold.expected[gold.call_offset + 1..gold.call_offset + 5]
                .try_into()
                .expect("4-byte rel32"),
        );
        assert_eq!(
            (gold.address + gold.call_offset + 5) as i64 + i64::from(gold_rel),
            0x0859_EAC2
        );
        assert_eq!(
            gold.prerequisite,
            Some((FN_IS_TOD_DUNGEON_ADDR, FN_IS_TOD_DUNGEON_BYTES))
        );
    }

    #[test]
    fn tod_skip_user_apc_skips_10_to_90_and_preserves_floor_100() {
        for floor_10_base in [9u16, 19, 29, 39, 49, 59, 69, 79, 89] {
            let mut layer = floor_10_base;
            assert!(should_skip_tod_user_apc_layer(layer));
            let next = advance_tod_layer_for_entry(&mut layer, 1);
            assert_eq!(layer, floor_10_base + 1);
            assert_eq!(next, floor_10_base + 2);
            // Calling a second time for the same entry is idempotent.
            assert_eq!(
                advance_tod_layer_for_entry(&mut layer, 1),
                floor_10_base + 2
            );
            assert_eq!(layer, floor_10_base + 1);
        }

        // Floor 1 (last_clear_layer == 0), Floor 9 (8), Floor 100 (99), and wrap from 100 -> 1.
        for (start, expected_stored, expected_next) in [
            (0u16, 0u16, 1u16),
            (8, 8, 9),
            (98, 98, 99),
            (99, 99, 100),
            (100, 100, 1),
        ] {
            let mut layer = start;
            assert!(!should_skip_tod_user_apc_layer(layer));
            assert_eq!(advance_tod_layer_for_entry(&mut layer, 1), expected_next);
            assert_eq!(layer, expected_stored);
        }
    }

    #[test]
    fn static_and_call_hook_dispatch_respects_enabled_and_prerequisites() {
        assert_eq!(
            apply_static_patch_with(&DISABLE_CHANNEL1_SYNC_PATCH, false, |_, _, _| {
                panic!("patch writer must not be invoked when disabled");
            }),
            PatchOutcome::Skipped("disabled by config")
        );
        assert_eq!(
            apply_static_patch_with(&TOD_ALLOW_REENTER_PATCH, true, |_, _, _| {
                Ok(PatchStatus::Applied)
            }),
            PatchOutcome::Applied
        );
        assert_eq!(
            apply_static_patch_with(&TOD_ALLOW_REENTER_PATCH, true, |_, _, _| {
                Ok(PatchStatus::AlreadyApplied)
            }),
            PatchOutcome::AlreadyApplied
        );

        let prereq_err = PatchError::UnexpectedBytes {
            address: FN_IS_TOD_DUNGEON_ADDR,
            expected: vec![0x55],
            actual: vec![0x90],
        };
        assert_eq!(
            apply_call_hook_with(
                &TOD_FIX_GOLD_DEDUCT_HOOK,
                true,
                0x085A_C000,
                |_, _| Err(prereq_err.clone()),
                |_, _, _| panic!("writer must not run if prerequisite fails"),
            ),
            PatchOutcome::Error(prereq_err)
        );
        assert_eq!(
            apply_call_hook_with(
                &TOD_SKIP_USER_APC_HOOK,
                false,
                0x0864_4000,
                |_, _| Ok(()),
                |_, _, _| panic!("writer must not run when disabled"),
            ),
            PatchOutcome::Skipped("disabled by config")
        );
    }
}
