use std::fs::{self, OpenOptions};
use std::io::Write;
use std::mem::MaybeUninit;
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::OnceLock;

static LOG_PATH: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn init(path: &Path) {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = fs::create_dir_all(parent);
    }
    let _ = LOG_PATH.set(path.to_path_buf());
}

pub(crate) fn info(message: &str) {
    if let Some(path) = LOG_PATH.get() {
        write_line(path, message);
    }
}

pub(crate) fn write_line(path: &Path, message: &str) {
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let ts = format_timestamp();
        let pid = std::process::id();
        let _ = writeln!(file, "[{ts}][pid={pid}][dof_game_patch] {message}");
    }
}

fn format_timestamp() -> String {
    // SAFETY: Passing null to `libc::time` is valid and returns the current epoch seconds.
    let now = unsafe { libc::time(ptr::null_mut()) };
    let mut tm = MaybeUninit::<libc::tm>::zeroed();
    // SAFETY: `now` and `tm` are valid pointers for `libc::localtime_r`.
    let res = unsafe { libc::localtime_r(&raw const now, tm.as_mut_ptr()) };
    if res.is_null() {
        return format!("epoch:{now}");
    }
    // SAFETY: `localtime_r` returned a non-null pointer indicating `tm` is initialized.
    let tm = unsafe { tm.assume_init() };
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    #[test]
    fn writes_timestamped_pid_log_line() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = env::temp_dir().join(format!(
            "dof_game_patch_log_{}_{nanos}.log",
            std::process::id()
        ));
        write_line(&path, "hello patch");
        let content = fs::read_to_string(&path).expect("read written log");
        assert!(content.contains(&format!(
            "[pid={}][dof_game_patch] hello patch",
            std::process::id()
        )));
        let _ = fs::remove_file(&path);
    }
}
