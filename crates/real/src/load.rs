//! How busy the processors are, by the system's own account.

use std::process::Child;

/// Processor time since the system started or a process did, in units of 100 ns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Load {
    /// What all processors could have given together, and what of it was used.
    all: u64,
    busy: u64,
    /// What the server and this program used.
    ours: u64,
}

impl Load {
    /// The times up to now; `None` where this program cannot ask for them.
    #[cfg(windows)]
    pub(crate) fn now(server: &Child) -> Option<Load> {
        use std::os::windows::io::AsRawHandle;
        use std::ptr::from_mut;

        type Handle = *mut std::ffi::c_void;
        /// `FILETIME`, the low half first.
        type Time = [u32; 2];
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentProcess() -> Handle;
            fn GetSystemTimes(idle: *mut Time, kernel: *mut Time, user: *mut Time) -> i32;
            fn GetProcessTimes(
                process: Handle,
                created: *mut Time,
                exited: *mut Time,
                kernel: *mut Time,
                user: *mut Time,
            ) -> i32;
        }
        let long = |t: Time| u64::from(t[1]) << 32 | u64::from(t[0]);
        let used = |process: Handle| {
            let mut t = [[0; 2]; 4];
            let [created, exited, kernel, user] = &mut t;
            // SAFETY: the handle is open for as long as its owner lives, and each time is written to
            // a place of its own.
            let ok = unsafe {
                GetProcessTimes(process, from_mut(created), from_mut(exited), from_mut(kernel), from_mut(user))
            };
            (ok != 0).then(|| long(t[2]) + long(t[3]))
        };
        let mut t = [[0; 2]; 3];
        let [idle, kernel, user] = &mut t;
        // SAFETY: each time is written to a place of its own.
        if unsafe { GetSystemTimes(from_mut(idle), from_mut(kernel), from_mut(user)) } == 0 {
            return None;
        }
        // The kernel's time includes the idle time.
        let all = long(t[1]) + long(t[2]);
        // SAFETY: this only names the process that asks.
        let own = unsafe { GetCurrentProcess() };
        Some(Load { all, busy: all.saturating_sub(long(t[0])), ours: used(server.as_raw_handle())? + used(own)? })
    }

    #[cfg(not(windows))]
    pub(crate) fn now(_: &Child) -> Option<Load> {
        None
    }

    /// The part of all processors that other programs had since `before`.
    pub(crate) fn others_since(self, before: Load) -> Option<f64> {
        let all = self.all.checked_sub(before.all).filter(|&n| n > 0)?;
        let busy = self.busy.saturating_sub(before.busy);
        Some(busy.saturating_sub(self.ours.saturating_sub(before.ours)) as f64 / all as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_server_uses_is_not_put_down_to_others() {
        let before = Load { all: 1000, busy: 500, ours: 100 };
        let after = Load { all: 2000, busy: 900, ours: 250 };
        assert_eq!(after.others_since(before), Some(0.25));
        assert_eq!(before.others_since(before), None);
    }

    /// A program that keeps a processor busy is seen.
    #[test]
    #[cfg(windows)]
    fn the_system_tells_what_programs_use() {
        let exe = std::env::current_exe().unwrap();
        let mut idle =
            std::process::Command::new(exe).arg("--list").stdout(std::process::Stdio::null()).spawn().unwrap();
        let before = Load::now(&idle).unwrap();
        let from = std::time::Instant::now();
        // On a busy computer this thread gets little of a processor at first.
        let mut after = before;
        while after.ours - before.ours <= 1_500_000 && from.elapsed().as_secs() < 60 {
            after = Load::now(&idle).unwrap();
        }
        idle.wait().unwrap();
        assert!(after.ours - before.ours > 1_500_000, "{before:?} {after:?}");
        assert!((0.0..=1.0).contains(&after.others_since(before).unwrap()), "{before:?} {after:?}");
    }
}
