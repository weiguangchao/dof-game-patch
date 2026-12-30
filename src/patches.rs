use crate::config::Config;
use crate::log;
use crate::memory::{PatchError, PatchStatus};

pub(crate) struct StaticPatch {
    pub(crate) name: &'static str,
    pub(crate) address: usize,
    pub(crate) expected: &'static [u8],
    pub(crate) replacement: &'static [u8],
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

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PatchOutcome {
    Applied,
    AlreadyApplied,
    Skipped(&'static str),
    Error(PatchError),
}

pub(crate) fn apply_all(cfg: &Config) {
    let outcome = apply_channel1_sync_with(cfg, |patch| {
        #[cfg(target_os = "linux")]
        {
            // SAFETY: `DISABLE_CHANNEL1_SYNC_PATCH.address` is a verified fixed non-PIE code
            // address in `df_game_r`, and `verify_and_patch` validates all 14 signature bytes
            // before modifying only offset `+13` (`0x0829c074`).
            unsafe {
                crate::memory::verify_and_patch(patch.address, patch.expected, patch.replacement)
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = patch;
            Err(PatchError::InvalidSpec(
                "df_game_r live memory patching is only supported on Linux",
            ))
        }
    });

    log_outcome(&DISABLE_CHANNEL1_SYNC_PATCH, &outcome);
}

pub(crate) fn apply_channel1_sync_with<F>(cfg: &Config, apply_fn: F) -> PatchOutcome
where
    F: FnOnce(&StaticPatch) -> Result<PatchStatus, PatchError>,
{
    if !cfg.disable_channel1_sync {
        return PatchOutcome::Skipped("disabled by config");
    }

    match apply_fn(&DISABLE_CHANNEL1_SYNC_PATCH) {
        Ok(PatchStatus::Applied) => PatchOutcome::Applied,
        Ok(PatchStatus::AlreadyApplied) => PatchOutcome::AlreadyApplied,
        Err(err) => PatchOutcome::Error(err),
    }
}

fn log_outcome(patch: &StaticPatch, outcome: &PatchOutcome) {
    match outcome {
        PatchOutcome::Applied => log::info(&format!(
            "patch [{}] status=Applied @ {:#010x} (write +13 => {:#010x}: 0x01 -> 0x00)",
            patch.name,
            patch.address,
            patch.address + 13
        )),
        PatchOutcome::AlreadyApplied => log::info(&format!(
            "patch [{}] status=AlreadyApplied @ {:#010x}",
            patch.name, patch.address
        )),
        PatchOutcome::Skipped(reason) => {
            log::info(&format!("patch [{}] status=Skipped ({reason})", patch.name));
        }
        PatchOutcome::Error(err) => {
            log::info(&format!("patch [{}] status=Error: {err}", patch.name));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::config::ConfigSource;
    use crate::memory::diff_span;

    use super::*;

    fn test_config(disable_channel1_sync: bool) -> Config {
        Config {
            disable_channel1_sync,
            log_path: PathBuf::from("/tmp/dof_game_patch_test.log"),
            source: ConfigSource::DefaultMissing(PathBuf::from("/tmp/dof-game-patch.json")),
            env_override: None,
            warnings: Vec::new(),
        }
    }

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
    fn skipped_when_disabled_in_config() {
        let cfg = test_config(false);
        let outcome = apply_channel1_sync_with(&cfg, |_| {
            panic!("patch writer must not be invoked when disabled");
        });
        assert_eq!(outcome, PatchOutcome::Skipped("disabled by config"));
    }

    #[test]
    fn maps_applied_already_applied_and_error() {
        let cfg = test_config(true);

        assert_eq!(
            apply_channel1_sync_with(&cfg, |_| Ok(PatchStatus::Applied)),
            PatchOutcome::Applied
        );
        assert_eq!(
            apply_channel1_sync_with(&cfg, |_| Ok(PatchStatus::AlreadyApplied)),
            PatchOutcome::AlreadyApplied
        );
        let err = PatchError::UnexpectedBytes {
            address: 0x0829_C067,
            expected: vec![0x3B],
            actual: vec![0x90],
        };
        assert_eq!(
            apply_channel1_sync_with(&cfg, |_| Err(err.clone())),
            PatchOutcome::Error(err)
        );
    }
}
