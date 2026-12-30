#[cfg(any(target_os = "linux", test))]
mod config;
#[cfg(any(target_os = "linux", test))]
mod log;
#[cfg(any(target_os = "linux", test))]
mod memory;
#[cfg(any(target_os = "linux", test))]
mod patches;
#[cfg(any(target_os = "linux", test))]
mod runtime;

#[cfg(target_os = "linux")]
mod entry {
    use std::sync::atomic::{AtomicBool, Ordering};

    use crate::runtime;

    static INITIALIZED: AtomicBool = AtomicBool::new(false);

    extern "C" fn ctor() {
        if INITIALIZED.swap(true, Ordering::AcqRel) {
            return;
        }
        runtime::init_process();
    }

    #[used]
    #[unsafe(link_section = ".init_array")]
    static INIT_ARRAY: extern "C" fn() = ctor;
}
