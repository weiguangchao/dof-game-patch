use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const CONFIG_ENV_VAR: &str = "DOF_GAME_PATCH_CONFIG";
pub(crate) const DISABLE_CH1_SYNC_ENV_VAR: &str = "DOF_DISABLE_CH1_SYNC";
pub(crate) const TOD_ALLOW_REENTER_ENV_VAR: &str = "DOF_TOD_ALLOW_REENTER";
pub(crate) const TOD_SKIP_USER_APC_ENV_VAR: &str = "DOF_TOD_SKIP_USER_APC";
pub(crate) const TOD_FIX_GOLD_DEDUCT_ENV_VAR: &str = "DOF_TOD_FIX_GOLD_DEDUCT";
pub(crate) const DEFAULT_CONFIG_FILE: &str = "dof-game-patch.json";
pub(crate) const DEFAULT_LOG_FILE: &str = "dof_game_patch.log";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ConfigSource {
    DefaultMissing(PathBuf),
    Loaded(PathBuf),
    ReadError { path: PathBuf, reason: String },
}

impl fmt::Display for ConfigSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DefaultMissing(path) => {
                write!(f, "defaults (config not present at {})", path.display())
            }
            Self::Loaded(path) => write!(f, "file {}", path.display()),
            Self::ReadError { path, reason } => {
                write!(f, "defaults (failed to read {}: {reason})", path.display())
            }
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct EnvOverrides<'a> {
    pub(crate) config_path: Option<&'a Path>,
    pub(crate) disable_channel1_sync: Option<&'a str>,
    pub(crate) tod_allow_reenter: Option<&'a str>,
    pub(crate) tod_skip_user_apc: Option<&'a str>,
    pub(crate) tod_fix_gold_deduct: Option<&'a str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct Config {
    pub(crate) disable_channel1_sync: bool,
    pub(crate) tod_allow_reenter: bool,
    pub(crate) tod_skip_user_apc: bool,
    pub(crate) tod_fix_gold_deduct: bool,
    pub(crate) log_path: PathBuf,
    pub(crate) source: ConfigSource,
    pub(crate) env_overrides: Vec<String>,
    pub(crate) warnings: Vec<String>,
}

impl Config {
    pub(crate) fn load(base_dir: &Path) -> Self {
        let env_config_path = env::var_os(CONFIG_ENV_VAR)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let env_disable_sync = env::var(DISABLE_CH1_SYNC_ENV_VAR).ok();
        let env_tod_reenter = env::var(TOD_ALLOW_REENTER_ENV_VAR).ok();
        let env_tod_skip_apc = env::var(TOD_SKIP_USER_APC_ENV_VAR).ok();
        let env_tod_gold = env::var(TOD_FIX_GOLD_DEDUCT_ENV_VAR).ok();

        Self::load_with_env(
            base_dir,
            &EnvOverrides {
                config_path: env_config_path.as_deref(),
                disable_channel1_sync: env_disable_sync.as_deref(),
                tod_allow_reenter: env_tod_reenter.as_deref(),
                tod_skip_user_apc: env_tod_skip_apc.as_deref(),
                tod_fix_gold_deduct: env_tod_gold.as_deref(),
            },
        )
    }

    pub(crate) fn load_with_env(base_dir: &Path, env: &EnvOverrides<'_>) -> Self {
        let config_path = env
            .config_path
            .map_or_else(|| base_dir.join(DEFAULT_CONFIG_FILE), Path::to_path_buf);

        let mut disable_channel1_sync = true;
        let mut tod_allow_reenter = true;
        let mut tod_skip_user_apc = true;
        let mut tod_fix_gold_deduct = true;
        let mut log_path = base_dir.join(DEFAULT_LOG_FILE);
        let mut warnings = Vec::new();

        let source = match fs::read_to_string(&config_path) {
            Ok(content) => {
                if let Some(flag) = extract_json_bool_field(&content, "disable_channel1_sync") {
                    disable_channel1_sync = flag;
                }
                if let Some(flag) = extract_json_bool_field(&content, "tod_allow_reenter") {
                    tod_allow_reenter = flag;
                }
                if let Some(flag) = extract_json_bool_field(&content, "tod_skip_user_apc") {
                    tod_skip_user_apc = flag;
                }
                if let Some(flag) = extract_json_bool_field(&content, "tod_fix_gold_deduct") {
                    tod_fix_gold_deduct = flag;
                }
                if let Some(raw_log) = extract_json_string_field(&content, "log_path") {
                    let trimmed = raw_log.trim();
                    if !trimmed.is_empty() {
                        let candidate = PathBuf::from(trimmed);
                        log_path = if candidate.is_absolute() {
                            candidate
                        } else {
                            base_dir.join(candidate)
                        };
                    }
                }
                ConfigSource::Loaded(config_path)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                ConfigSource::DefaultMissing(config_path)
            }
            Err(err) => ConfigSource::ReadError {
                path: config_path,
                reason: err.to_string(),
            },
        };

        let mut env_overrides = Vec::new();
        apply_bool_env_override(
            DISABLE_CH1_SYNC_ENV_VAR,
            env.disable_channel1_sync,
            &mut disable_channel1_sync,
            &mut env_overrides,
            &mut warnings,
        );
        apply_bool_env_override(
            TOD_ALLOW_REENTER_ENV_VAR,
            env.tod_allow_reenter,
            &mut tod_allow_reenter,
            &mut env_overrides,
            &mut warnings,
        );
        apply_bool_env_override(
            TOD_SKIP_USER_APC_ENV_VAR,
            env.tod_skip_user_apc,
            &mut tod_skip_user_apc,
            &mut env_overrides,
            &mut warnings,
        );
        apply_bool_env_override(
            TOD_FIX_GOLD_DEDUCT_ENV_VAR,
            env.tod_fix_gold_deduct,
            &mut tod_fix_gold_deduct,
            &mut env_overrides,
            &mut warnings,
        );

        Self {
            disable_channel1_sync,
            tod_allow_reenter,
            tod_skip_user_apc,
            tod_fix_gold_deduct,
            log_path,
            source,
            env_overrides,
            warnings,
        }
    }
}

fn apply_bool_env_override(
    var_name: &str,
    raw_value: Option<&str>,
    target: &mut bool,
    overrides: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    if let Some(raw) = raw_value
        && !raw.trim().is_empty()
    {
        match parse_env_bool(raw) {
            Some(val) => {
                *target = val;
                overrides.push(format!("{var_name}={raw}"));
            }
            None => {
                warnings.push(format!(
                    "ignoring invalid {var_name}={raw:?} (expected 0|1)"
                ));
            }
        }
    }
}

pub(crate) fn parse_env_bool(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

fn find_json_field_value_start(content: &str, key: &str) -> Option<usize> {
    let bytes = content.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;

    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'"' => {
                let (parsed, next) = parse_json_string(content, i)?;
                i = next;
                if depth == 1 && parsed == key {
                    let after_ws = skip_ws(bytes, i);
                    if bytes.get(after_ws) == Some(&b':') {
                        return Some(skip_ws(bytes, after_ws + 1));
                    }
                }
            }
            _ => {
                i += 1;
            }
        }
    }

    None
}

fn extract_json_bool_field(content: &str, key: &str) -> Option<bool> {
    let start = find_json_field_value_start(content, key)?;
    let rest = &content[start..];
    if let Some(after) = rest.strip_prefix("true")
        && is_json_delimiter(after.as_bytes().first().copied())
    {
        return Some(true);
    }
    if let Some(after) = rest.strip_prefix("false")
        && is_json_delimiter(after.as_bytes().first().copied())
    {
        return Some(false);
    }
    None
}

fn extract_json_string_field(content: &str, key: &str) -> Option<String> {
    let start = find_json_field_value_start(content, key)?;
    if content.as_bytes().get(start) != Some(&b'"') {
        return None;
    }
    let (value, _) = parse_json_string(content, start)?;
    Some(value)
}

fn is_json_delimiter(byte: Option<u8>) -> bool {
    matches!(
        byte,
        None | Some(b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n')
    )
}

fn skip_ws(bytes: &[u8], mut idx: usize) -> usize {
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    idx
}

fn parse_json_string(content: &str, start_quote: usize) -> Option<(String, usize)> {
    let bytes = content.as_bytes();
    if bytes.get(start_quote) != Some(&b'"') {
        return None;
    }

    let mut out = String::new();
    let mut i = start_quote + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return Some((out, i + 1)),
            b'\\' => {
                i += 1;
                let esc = *bytes.get(i)?;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hex = content.get(i + 1..i + 5)?;
                        let code = u32::from_str_radix(hex, 16).ok()?;
                        out.push(char::from_u32(code)?);
                        i += 4;
                    }
                    _ => return None,
                }
                i += 1;
            }
            _ => {
                let ch = content[i..].chars().next()?;
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = env::temp_dir().join(format!(
            "dof_game_patch_cfg_{name}_{}_{nanos}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn defaults_when_file_missing() {
        let dir = temp_dir("missing");
        let cfg = Config::load_with_env(&dir, &EnvOverrides::default());
        assert!(cfg.disable_channel1_sync);
        assert!(cfg.tod_allow_reenter);
        assert!(cfg.tod_skip_user_apc);
        assert!(cfg.tod_fix_gold_deduct);
        assert_eq!(cfg.log_path, dir.join(DEFAULT_LOG_FILE));
        assert!(matches!(cfg.source, ConfigSource::DefaultMissing(_)));
        assert_eq!(cfg.env_overrides, Vec::<String>::new());
        assert_eq!(cfg.warnings, Vec::<String>::new());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_json_and_resolves_relative_log_path() {
        let dir = temp_dir("json");
        let path = dir.join(DEFAULT_CONFIG_FILE);
        let json = r#"{
            "nested": { "disable_channel1_sync": true, "tod_allow_reenter": true },
            "disable_channel1_sync": false,
            "tod_allow_reenter": false,
            "tod_skip_user_apc": false,
            "tod_fix_gold_deduct": false,
            "log_path": "logs/custom.log"
        }"#;
        fs::write(&path, json).expect("write test config");

        let cfg = Config::load_with_env(&dir, &EnvOverrides::default());
        assert!(!cfg.disable_channel1_sync);
        assert!(!cfg.tod_allow_reenter);
        assert!(!cfg.tod_skip_user_apc);
        assert!(!cfg.tod_fix_gold_deduct);
        assert_eq!(cfg.log_path, dir.join("logs/custom.log"));
        assert_eq!(cfg.source, ConfigSource::Loaded(path));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_path_and_bool_overrides_take_precedence() {
        let dir = temp_dir("override");
        let custom_cfg = dir.join("alt.json");
        fs::write(
            &custom_cfg,
            r#"{
                "disable_channel1_sync": false,
                "tod_allow_reenter": false,
                "tod_skip_user_apc": true,
                "tod_fix_gold_deduct": false,
                "log_path": "/tmp/dof_custom.log"
            }"#,
        )
        .expect("write alt config");

        let cfg = Config::load_with_env(
            &dir,
            &EnvOverrides {
                config_path: Some(&custom_cfg),
                disable_channel1_sync: Some("1"),
                tod_allow_reenter: Some("true"),
                tod_skip_user_apc: Some("0"),
                tod_fix_gold_deduct: Some("on"),
            },
        );
        assert!(cfg.disable_channel1_sync);
        assert!(cfg.tod_allow_reenter);
        assert!(!cfg.tod_skip_user_apc);
        assert!(cfg.tod_fix_gold_deduct);
        assert_eq!(cfg.log_path, PathBuf::from("/tmp/dof_custom.log"));
        assert_eq!(cfg.source, ConfigSource::Loaded(custom_cfg));
        assert_eq!(
            cfg.env_overrides,
            vec![
                "DOF_DISABLE_CH1_SYNC=1",
                "DOF_TOD_ALLOW_REENTER=true",
                "DOF_TOD_SKIP_USER_APC=0",
                "DOF_TOD_FIX_GOLD_DEDUCT=on",
            ]
        );
        assert_eq!(cfg.warnings, Vec::<String>::new());

        let cfg_bad = Config::load_with_env(
            &dir,
            &EnvOverrides {
                disable_channel1_sync: Some("maybe"),
                tod_allow_reenter: Some("nope"),
                ..EnvOverrides::default()
            },
        );
        assert!(cfg_bad.disable_channel1_sync);
        assert!(cfg_bad.tod_allow_reenter);
        assert_eq!(cfg_bad.warnings.len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }
}
