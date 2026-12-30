use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use crate::{config, log, patches};

const TARGET_EXE_NAME: &str = "df_game_r";
const SELF_LIB_PREFIX: &str = "libdof_game_patch";

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn init_process() {
    let Ok(exe_path) = fs::read_link("/proc/self/exe") else {
        return;
    };
    if !is_target_executable(&exe_path) {
        return;
    }

    sanitize_ld_preload();

    let base_dir = exe_path
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);

    let cfg = config::Config::load(&base_dir);
    log::init(&cfg.log_path);

    let cmdline = read_cmdline();
    let channel = parse_cmdline_channel(&cmdline).unwrap_or_else(|| "<unknown>".to_owned());

    log::info(&format!(
        "initialized in {} (exe={}, channel={}, cmdline={})",
        base_dir.display(),
        exe_path.display(),
        channel,
        format_cmdline(&cmdline)
    ));
    let env_overrides = if cfg.env_overrides.is_empty() {
        "none".to_owned()
    } else {
        cfg.env_overrides.join(",")
    };
    log::info(&format!(
        "config: disable_channel1_sync={}, tod_allow_reenter={}, tod_skip_user_apc={}, tod_fix_gold_deduct={}, source={}, env_overrides={}",
        cfg.disable_channel1_sync,
        cfg.tod_allow_reenter,
        cfg.tod_skip_user_apc,
        cfg.tod_fix_gold_deduct,
        cfg.source,
        env_overrides
    ));
    for warning in &cfg.warnings {
        log::info(&format!("config warning: {warning}"));
    }

    patches::apply_all(&cfg);
}

pub(crate) fn is_target_executable(exe_path: &Path) -> bool {
    exe_path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name == TARGET_EXE_NAME)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn sanitize_ld_preload() {
    let Ok(raw) = env::var("LD_PRELOAD") else {
        return;
    };
    match strip_self_from_ld_preload(&raw) {
        Some(remaining) => {
            // SAFETY: Called once inside ELF `.init_array` before `main()` spawns any threads.
            unsafe {
                env::set_var("LD_PRELOAD", remaining);
            }
        }
        None => {
            // SAFETY: Called once inside ELF `.init_array` before `main()` spawns any threads.
            unsafe {
                env::remove_var("LD_PRELOAD");
            }
        }
    }
}

/// Removes entries referencing `libdof_game_patch` from an `LD_PRELOAD` value (which may be
/// separated by spaces or colons per `ld.so(8)`). Returns `None` if nothing remains.
pub(crate) fn strip_self_from_ld_preload(raw: &str) -> Option<String> {
    let kept: Vec<&str> = raw
        .split(|ch: char| ch.is_ascii_whitespace() || ch == ':')
        .filter(|entry| !entry.is_empty() && !is_self_preload_entry(entry))
        .collect();
    if kept.is_empty() {
        None
    } else {
        Some(kept.join(":"))
    }
}

fn is_self_preload_entry(entry: &str) -> bool {
    Path::new(entry)
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(SELF_LIB_PREFIX))
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn read_cmdline() -> Vec<String> {
    let Ok(raw) = fs::read("/proc/self/cmdline") else {
        return Vec::new();
    };
    parse_cmdline_bytes(&raw)
}

pub(crate) fn parse_cmdline_bytes(raw: &[u8]) -> Vec<String> {
    raw.split(|&b| b == 0)
        .filter(|slice| !slice.is_empty())
        .map(|slice| String::from_utf8_lossy(slice).into_owned())
        .collect()
}

pub(crate) fn parse_cmdline_channel(args: &[String]) -> Option<String> {
    args.get(1).cloned()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn format_cmdline(args: &[String]) -> String {
    if args.is_empty() {
        "<empty>".to_owned()
    } else {
        args.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_executable_guard_matches_only_df_game_r() {
        assert!(is_target_executable(Path::new(
            "/home/neople/game/df_game_r"
        )));
        assert!(is_target_executable(Path::new("df_game_r")));
        assert!(!is_target_executable(Path::new("/bin/bash")));
        assert!(!is_target_executable(Path::new("/usr/bin/env")));
        assert!(!is_target_executable(Path::new(
            "/home/neople/game/df_game_r.bak"
        )));
    }

    #[test]
    fn strips_self_from_ld_preload_cleanly() {
        assert_eq!(
            strip_self_from_ld_preload("/home/neople/game/libdof_game_patch.so"),
            None
        );
        assert_eq!(strip_self_from_ld_preload("libdof_game_patch.so"), None);
        assert_eq!(
            strip_self_from_ld_preload(
                "/lib/libfoo.so:/home/neople/game/libdof_game_patch.so /lib/libbar.so"
            ),
            Some("/lib/libfoo.so:/lib/libbar.so".to_owned())
        );
    }

    #[test]
    fn parses_proc_cmdline_and_channel() {
        let args = parse_cmdline_bytes(b"./df_game_r\0siroco01\0start\0");
        assert_eq!(args, vec!["./df_game_r", "siroco01", "start"]);
        assert_eq!(parse_cmdline_channel(&args).as_deref(), Some("siroco01"));
        assert_eq!(parse_cmdline_channel(&[]), None);
    }
}
