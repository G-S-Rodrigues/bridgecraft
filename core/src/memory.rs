//! How much of the computer's memory is free.

/// In bytes: what can be taken at once without writing anything to disk first. None where it can't be
/// told, as in a browser. On Windows never more than it still promises to programs, which with a small
/// page file can run out first.
#[cfg(windows)]
pub fn free() -> Option<u64> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // Without its own size set, the call fails.
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(status.ullAvailPhys.min(status.ullAvailPageFile))
}

#[cfg(target_os = "linux")]
pub fn free() -> Option<u64> {
    let text = crate::files::read(std::path::Path::new("/proc/meminfo"), 1 << 20).ok()?;
    available(&String::from_utf8_lossy(&text))
}

/// What Linux calls available in /proc/meminfo.
#[cfg(any(target_os = "linux", test))]
fn available(meminfo: &str) -> Option<u64> {
    let kb = meminfo.lines().find_map(|line| line.strip_prefix("MemAvailable:"))?;
    kb.trim().strip_suffix("kB")?.trim().parse::<u64>().ok()?.checked_mul(1024)
}

/// The free pages and those that have not been used for a while.
#[cfg(target_os = "macos")]
#[allow(deprecated)] // libc points to the mach2 crate for the host's port, which would be one more to depend on.
pub fn free() -> Option<u64> {
    // Each call for the host takes one more reference to a port of the system, and this is asked often.
    static HOST: std::sync::OnceLock<libc::mach_port_t> = std::sync::OnceLock::new();
    let host = *HOST.get_or_init(|| unsafe { libc::mach_host_self() });
    let mut pages: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = libc::HOST_VM_INFO64_COUNT;
    let answer = unsafe { libc::host_statistics64(host, libc::HOST_VM_INFO64, (&mut pages as *mut libc::vm_statistics64).cast(), &mut count) };
    if answer != libc::KERN_SUCCESS { return None }
    let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok()?;
    Some((u64::from(pages.free_count) + u64::from(pages.inactive_count)) * page)
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn free() -> Option<u64> { None }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_memory_is_a_sensible_number() {
        let n = free().expect("this computer says how much memory is free");
        assert!(n > 0 && n < 1 << 50, "{n}");
    }

    #[test]
    fn the_line_of_linux_is_understood() {
        let text = "MemTotal:       16318492 kB\nMemFree:          524288 kB\nMemAvailable:    2097152 kB\n";
        assert_eq!(available(text), Some(2 << 30));
        for odd in ["MemTotal:       16318492 kB\n", "MemAvailable:    plenty kB\n", ""] { assert_eq!(available(odd), None, "{odd:?}") }
    }
}
