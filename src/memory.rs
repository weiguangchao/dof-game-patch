use std::ffi::c_void;
use std::fmt;
use std::io;
use std::ptr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PatchStatus {
    Applied,
    AlreadyApplied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PatchError {
    InvalidSpec(&'static str),
    UnexpectedBytes {
        address: usize,
        expected: Vec<u8>,
        actual: Vec<u8>,
    },
    PageAlignFailed {
        address: usize,
        len: usize,
    },
    MprotectFailed {
        address: usize,
        stage: &'static str,
        errno: Option<i32>,
    },
}

impl fmt::Display for PatchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSpec(reason) => write!(f, "invalid patch specification: {reason}"),
            Self::UnexpectedBytes {
                address,
                expected,
                actual,
            } => write!(
                f,
                "byte mismatch at {address:#010x}: expected {expected:02x?}, actual {actual:02x?}"
            ),
            Self::PageAlignFailed { address, len } => {
                write!(f, "failed to page-align range {address:#010x} (len={len})")
            }
            Self::MprotectFailed {
                address,
                stage,
                errno,
            } => write!(
                f,
                "mprotect ({stage}) failed at {address:#010x} (errno={errno:?})"
            ),
        }
    }
}

pub(crate) fn page_size() -> usize {
    // SAFETY: `sysconf(_SC_PAGESIZE)` has no preconditions and returns the system page size.
    let raw = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    usize::try_from(raw)
        .ok()
        .filter(|&size| size > 0 && size.is_power_of_two())
        .unwrap_or(4096)
}

pub(crate) fn page_align_range(
    address: usize,
    len: usize,
    page_size: usize,
) -> Option<(usize, usize)> {
    if len == 0 || page_size == 0 || !page_size.is_power_of_two() {
        return None;
    }
    let end = address.checked_add(len)?;
    let mask = page_size - 1;
    let page_start = address & !mask;
    let page_end = end.checked_add(mask)? & !mask;
    Some((page_start, page_end - page_start))
}

/// Evaluates whether `current` already matches `replacement` (`Ok(true)`) or matches `expected`
/// (`Ok(false)`), returning `UnexpectedBytes` otherwise.
pub(crate) fn check_bytes_state(
    address: usize,
    current: &[u8],
    expected: &[u8],
    replacement: &[u8],
) -> Result<bool, PatchError> {
    if expected.is_empty() || expected.len() != replacement.len() {
        return Err(PatchError::InvalidSpec(
            "expected and replacement must be non-empty and equal length",
        ));
    }
    if current.len() < expected.len() {
        return Err(PatchError::InvalidSpec(
            "current buffer shorter than expected",
        ));
    }

    let window = &current[..expected.len()];
    if window == replacement {
        return Ok(true);
    }
    if window == expected {
        return Ok(false);
    }
    Err(PatchError::UnexpectedBytes {
        address,
        expected: expected.to_vec(),
        actual: window.to_vec(),
    })
}

/// Returns the tightest `(offset, end)` byte range where `expected` and `replacement` differ.
pub(crate) fn diff_span(expected: &[u8], replacement: &[u8]) -> Option<(usize, usize)> {
    if expected.len() != replacement.len() {
        return None;
    }
    let first = expected
        .iter()
        .zip(replacement.iter())
        .position(|(a, b)| a != b)?;
    let last = expected
        .iter()
        .zip(replacement.iter())
        .rposition(|(a, b)| a != b)?;
    Some((first, last + 1))
}

/// Checks without writing whether `address` already holds `replacement` (`Ok(true)`) or still
/// matches the full `expected` byte signature (`Ok(false)`).
///
/// # Safety
/// `address` must point to a valid readable mapped code range of at least `expected.len()` bytes
/// inside the current process image.
pub(crate) unsafe fn is_patched(
    address: usize,
    expected: &[u8],
    replacement: &[u8],
) -> Result<bool, PatchError> {
    if expected.is_empty() || expected.len() != replacement.len() {
        return Err(PatchError::InvalidSpec(
            "expected and replacement must be non-empty and equal length",
        ));
    }
    // SAFETY: Caller guarantees `address..address + expected.len()` is readable in the process.
    let current = unsafe { std::slice::from_raw_parts(address as *const u8, expected.len()) };
    check_bytes_state(address, current, expected, replacement)
}

/// Verifies the full `expected` byte signature at `address` and writes only the changed bytes
/// using `mprotect` (`PROT_READ | PROT_WRITE`, immediately restored to `PROT_READ | PROT_EXEC`).
///
/// # Safety
/// `address` must point to a valid mapped code range of at least `expected.len()` bytes inside
/// the current process image.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) unsafe fn verify_and_patch(
    address: usize,
    expected: &[u8],
    replacement: &[u8],
) -> Result<PatchStatus, PatchError> {
    // SAFETY: Caller guarantees `address` is a valid code range in the current process.
    unsafe {
        verify_and_patch_with_restore_prot(
            address,
            expected,
            replacement,
            libc::PROT_READ | libc::PROT_EXEC,
        )
    }
}

/// Internal implementation allowing tests on non-Linux hosts (e.g. macOS W^X) to exercise
/// real `mprotect` transitions with `PROT_READ` restoration.
///
/// # Safety
/// `address` must point to a valid mapped memory range of at least `expected.len()` bytes.
unsafe fn verify_and_patch_with_restore_prot(
    address: usize,
    expected: &[u8],
    replacement: &[u8],
    restore_prot: libc::c_int,
) -> Result<PatchStatus, PatchError> {
    // SAFETY: Caller guarantees `address..address + expected.len()` is readable.
    if unsafe { is_patched(address, expected, replacement) }? {
        return Ok(PatchStatus::AlreadyApplied);
    }

    let Some((diff_start, diff_end)) = diff_span(expected, replacement) else {
        return Ok(PatchStatus::AlreadyApplied);
    };

    let write_addr = address
        .checked_add(diff_start)
        .ok_or(PatchError::PageAlignFailed {
            address,
            len: expected.len(),
        })?;
    let write_bytes = &replacement[diff_start..diff_end];

    // SAFETY: `write_addr..write_addr + write_bytes.len()` lies within the validated range.
    unsafe { write_protected_bytes(write_addr, write_bytes, restore_prot) }?;
    Ok(PatchStatus::Applied)
}

/// Temporarily switches the page(s) covering `address..address + bytes.len()` to `PROT_READ |
/// PROT_WRITE`, copies `bytes`, and immediately restores `restore_prot` (never `PROT_WRITE |
/// PROT_EXEC`).
///
/// # Safety
/// `address` must point to a valid mapped region of at least `bytes.len()` bytes.
unsafe fn write_protected_bytes(
    address: usize,
    bytes: &[u8],
    restore_prot: libc::c_int,
) -> Result<(), PatchError> {
    let ps = page_size();
    let (page_start, aligned_len) =
        page_align_range(address, bytes.len(), ps).ok_or(PatchError::PageAlignFailed {
            address,
            len: bytes.len(),
        })?;
    let page_ptr = page_start as *mut c_void;

    // SAFETY: `page_ptr` is page-aligned and covers a valid mapped region in this process.
    let rc_rw =
        unsafe { libc::mprotect(page_ptr, aligned_len, libc::PROT_READ | libc::PROT_WRITE) };
    if rc_rw != 0 {
        return Err(PatchError::MprotectFailed {
            address,
            stage: "make_rw",
            errno: io::Error::last_os_error().raw_os_error(),
        });
    }

    // SAFETY: The target range is now writable and non-overlapping with `bytes`.
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), address as *mut u8, bytes.len());
    }

    // SAFETY: Restoring page protection on the exact same page-aligned range.
    let rc_restore = unsafe { libc::mprotect(page_ptr, aligned_len, restore_prot) };
    if rc_restore != 0 {
        return Err(PatchError::MprotectFailed {
            address,
            stage: "restore",
            errno: io::Error::last_os_error().raw_os_error(),
        });
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_alignment_handles_single_and_cross_page_ranges() {
        assert_eq!(
            page_align_range(0x0829_C074, 1, 4096),
            Some((0x0829_C000, 4096))
        );
        assert_eq!(page_align_range(0x1000, 4096, 4096), Some((0x1000, 4096)));
        assert_eq!(page_align_range(0x1FFF, 2, 4096), Some((0x1000, 8192)));
        assert_eq!(page_align_range(0x1000, 0, 4096), None);
        assert_eq!(page_align_range(0x1000, 4, 3000), None);
        assert_eq!(page_align_range(usize::MAX, 2, 4096), None);
    }

    #[test]
    fn check_bytes_and_diff_span_cover_all_states() {
        let expected = [0x3B, 0x45, 0xD0, 0xC6, 0x45, 0xD7, 0x01];
        let replacement = [0x3B, 0x45, 0xD0, 0xC6, 0x45, 0xD7, 0x00];
        let foreign = [0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90];

        assert_eq!(
            check_bytes_state(0x1000, &expected, &expected, &replacement),
            Ok(false)
        );
        assert_eq!(
            check_bytes_state(0x1000, &replacement, &expected, &replacement),
            Ok(true)
        );
        assert!(matches!(
            check_bytes_state(0x1000, &foreign, &expected, &replacement),
            Err(PatchError::UnexpectedBytes {
                address: 0x1000,
                ..
            })
        ));
        assert_eq!(diff_span(&expected, &replacement), Some((6, 7)));
    }

    #[test]
    fn mprotect_verify_and_patch_roundtrip_on_readonly_mmap_page() {
        let ps = page_size();
        // SAFETY: Allocating an anonymous private page of length `ps` for testing `mprotect`.
        let mapping = unsafe {
            libc::mmap(
                ptr::null_mut(),
                ps,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANON,
                -1,
                0,
            )
        };
        assert_ne!(mapping, libc::MAP_FAILED);

        let expected: [u8; 14] = [
            0x3B, 0x45, 0xD0, 0x0F, 0x94, 0xC0, 0x84, 0xC0, 0x74, 0x04, 0xC6, 0x45, 0xD7, 0x01,
        ];
        let replacement: [u8; 14] = [
            0x3B, 0x45, 0xD0, 0x0F, 0x94, 0xC0, 0x84, 0xC0, 0x74, 0x04, 0xC6, 0x45, 0xD7, 0x00,
        ];

        let target_offset = 0x67usize;
        let target_addr = (mapping as usize) + target_offset;

        // SAFETY: `mapping` is a writable page of size `ps >= target_offset + 14`.
        unsafe {
            ptr::copy_nonoverlapping(expected.as_ptr(), target_addr as *mut u8, expected.len());
            assert_eq!(libc::mprotect(mapping, ps, libc::PROT_READ), 0);
        }

        // First call applies patch.
        // SAFETY: `target_addr` points inside the mapped page of size `ps`.
        let first = unsafe {
            verify_and_patch_with_restore_prot(
                target_addr,
                &expected,
                &replacement,
                libc::PROT_READ,
            )
        };
        assert_eq!(first, Ok(PatchStatus::Applied));

        // Second call sees AlreadyApplied without failing.
        // SAFETY: `target_addr` points inside the mapped page of size `ps`.
        let second = unsafe {
            verify_and_patch_with_restore_prot(
                target_addr,
                &expected,
                &replacement,
                libc::PROT_READ,
            )
        };
        assert_eq!(second, Ok(PatchStatus::AlreadyApplied));

        // Verify exact resulting bytes.
        // SAFETY: `target_addr` is readable in the mapped page.
        let actual =
            unsafe { std::slice::from_raw_parts(target_addr as *const u8, expected.len()) };
        assert_eq!(actual, &replacement);

        // Wrong expected bytes must fail safely without writing.
        let wrong_expected = [0x90u8; 14];
        // SAFETY: `target_addr` points inside the mapped page of size `ps`.
        let mismatch = unsafe {
            verify_and_patch_with_restore_prot(
                target_addr,
                &wrong_expected,
                &expected,
                libc::PROT_READ,
            )
        };
        assert!(matches!(mismatch, Err(PatchError::UnexpectedBytes { .. })));

        // SAFETY: `mapping` was allocated via `mmap` with length `ps`.
        unsafe {
            assert_eq!(libc::munmap(mapping, ps), 0);
        }
    }
}
