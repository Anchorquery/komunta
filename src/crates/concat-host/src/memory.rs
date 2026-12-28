// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer and Concat contributors

//! How much memory the machine has, for sizing the caches to it.
//!
//! One question, asked once: the frame cache is a share of it (see
//! `concat_media::ReaderPool::frame_budget`). `None` where the platform
//! will not say, and the caches fall back to the sizes they always had.

/// The machine's physical memory, in bytes.
pub fn total() -> Option<u64> {
    static TOTAL: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *TOTAL.get_or_init(read)
}

/// The memory this process can still take, in bytes, as of now: what is
/// free, and never more than the system will still commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Free {
    /// Physical memory nobody is using, or that can be had at once.
    pub physical: u64,
    /// What the system will still promise, page file included. A graphics
    /// card's allocations are charged here too: with it spent, a card with
    /// room to spare refuses them.
    pub commit: u64,
}

/// What is free now; None where the platform is not asked.
#[cfg(windows)]
pub fn free() -> Option<Free> {
    status().map(|status| Free {
        physical: status.ullAvailPhys.min(status.ullAvailPageFile),
        commit: status.ullAvailPageFile,
    })
}

/// What is free now; None where the platform is not asked.
#[cfg(not(windows))]
pub fn free() -> Option<Free> {
    None
}

/// Linux, Android, macOS and the other Unixes: the count of physical pages
/// times their size, which every one of them answers through `sysconf`.
#[cfg(unix)]
fn read() -> Option<u64> {
    // SAFETY: `sysconf` reads a system constant and has no preconditions;
    // a negative answer means "not known" and is handled below.
    let (pages, size) = unsafe {
        (
            libc::sysconf(libc::_SC_PHYS_PAGES),
            libc::sysconf(libc::_SC_PAGESIZE),
        )
    };
    (pages > 0 && size > 0).then(|| pages as u64 * size as u64)
}

/// Windows: the total physical memory `GlobalMemoryStatusEx` reports.
#[cfg(windows)]
fn read() -> Option<u64> {
    status()
        .map(|status| status.ullTotalPhys)
        .filter(|&total| total > 0)
}

#[cfg(windows)]
fn status() -> Option<windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: the struct is plain data, zeroed and then given its own
    // length as the call requires; the call only writes into it.
    unsafe {
        let mut status: MEMORYSTATUSEX = std::mem::zeroed();
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        (GlobalMemoryStatusEx(&mut status) != 0).then_some(status)
    }
}

#[cfg(not(any(unix, windows)))]
fn read() -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    /// Every machine the tests run on has some memory, and says how much.
    #[test]
    fn the_machine_says_how_much_memory_it_has() {
        let total = super::total().expect("this platform answers");
        assert!(total >= 512 * 1024 * 1024, "{total} bytes");
    }

    /// What is free is part of what there is, and never past the commit.
    #[cfg(windows)]
    #[test]
    fn free_memory_is_within_what_the_machine_has() {
        let free = super::free().expect("Windows answers");
        assert!(free.physical > 0 && free.physical <= free.commit);
        assert!(free.physical <= super::total().unwrap());
    }
}
