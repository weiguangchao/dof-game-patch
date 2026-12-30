use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const CONFIG_ENV_VAR: &str = "DOF_GAME_PATCH_CONFIG";
pub(crate) const DISABLE_CH1_SYNC_ENV_VAR: &str = "DOF_DISABLE_CH1_SYNC";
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Config {
    pub(crate) disable_channel1_sync: bool,
    pub(crate) log_path: PathBuf,
    pub(crate) source: ConfigSource,
    pub(crate) env_override: Option<String>,
    pub(crate) warnings: Vec<String>,
}

impl Config {
    pub(crate) fn load(base_dir: &Path) -> Self {
        let env_config_path = env::var_os(CONFIG_ENV_VAR)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let env_disable_sync = env::var(DISABLE_CH1_SYNC_ENV_VAR).ok();
        Self::load_with_env(
            base_dir,
            env_config_path.as_deref(),
            env_disable_sync.as_deref(),
        )
    }

    pub(crate) fn load_with_env(
        base_dir: &Path,
        env_config_path: Option<&Path>,
        env_disable_sync: Option<&str>,
    ) -> Self {
        let config_path =
            env_config_path.map_or_else(|| base_dir.join(DEFAULT_CONFIG_FILE), Path::to_path_buf);

        let mut disable_channel1_sync = true;
        let mut log_path = base_dir.join(DEFAULT_LOG_FILE);
        let mut warnings = Vec::new();

        let source = match fs::read_to_string(&config_path) {
            Ok(content) => {
                if let Some(flag) = extract_json_bool_field(&content, "disable_channel1_sync") {
                    disable_channel1_sync = flag;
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

        let mut env_override = None;
        if let Some(raw) = env_disable_sync
            && !raw.trim().is_empty()
        {
            match parse_env_bool(raw) {
                Some(val) => {
                    disable_channel1_sync = val;
                    env_override = Some(format!("{DISABLE_CH1_SYNC_ENV_VAR}={raw}"));
                }
                None => {
                    warnings.push(format!(
                        "ignoring invalid {DISABLE_CH1_SYNC_ENV_VAR}={raw:?} (expected 0|1)"
                    ));
                }
            }
        }

        Self {
            disable_channel1_sync,
            log_path,
            source,
            env_override,
            warnings,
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
        let cfg = Config::load_with_env(&dir, None, None);
        assert!(cfg.disable_channel1_sync);
        assert_eq!(cfg.log_path, dir.join(DEFAULT_LOG_FILE));
        assert!(matches!(cfg.source, ConfigSource::DefaultMissing(_)));
        assert_eq!(cfg.warnings, Vec::<String>::new());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_json_and_resolves_relative_log_path() {
        let dir = temp_dir("json");
        let path = dir.join(DEFAULT_CONFIG_FILE);
        let json = r#"{
            "nested": { "disable_channel1_sync": true },
            "disable_channel1_sync": false,
            "log_path": "logs/custom.log"
        }"#;
        fs::write(&path, json).expect("write test config");

        let cfg = Config::load_with_env(&dir, None, None);
        assert!(!cfg.disable_channel1_sync);
        assert_eq!(cfg.log_path, dir.join("logs/custom.log"));
        assert_eq!(cfg.source, ConfigSource::Loaded(path));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_path_and_bool_override_take_precedence() {
        let dir = temp_dir("override");
        let custom_cfg = dir.join("alt.json");
        fs::write(
            &custom_cfg,
            r#"{"disable_channel1_sync": false, "log_path": "/tmp/dof_custom.log"}"#,
        )
        .expect("write alt config");

        let cfg = Config::load_with_env(&dir, Some(&custom_cfg), Some("1"));
        assert!(cfg.disable_channel1_sync);
        assert_eq!(cfg.log_path, PathBuf::from("/tmp/dof_custom.log"));
        assert_eq!(cfg.source, ConfigSource::Loaded(custom_cfg));
        assert_eq!(cfg.env_override.as_deref(), Some("DOF_DISABLE_CH1_SYNC=1"));
        assert_eq!(cfg.warnings, Vec::<String>::new());

        let cfg_off = Config::load_with_env(&dir, None, Some("0"));
        assert!(!cfg_off.disable_channel1_sync);

        let cfg_bad = Config::load_with_env(&dir, None, Some("maybe"));
        assert!(cfg_bad.disable_channel1_sync);
        assert_eq!(cfg_bad.warnings.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
