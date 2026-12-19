//! Machine facts and CPU accounting for the report.

use std::time::Duration;

/// One machine fact per line, e.g. `chip: Apple M4`.
pub fn machine_lines() -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!("os: {}", std::env::consts::OS));
    lines.push(format!("arch: {}", std::env::consts::ARCH));
    lines.push(format!(
        "logical_cpus: {}",
        std::thread::available_parallelism().map_or(0, |n| n.get())
    ));
    if let Some(chip) = sysctl_string("machdep.cpu.brand_string") {
        lines.push(format!("chip: {chip}"));
    }
    if let Some(model) = sysctl_string("hw.model") {
        lines.push(format!("model: {model}"));
    }
    if let Some(bytes) = sysctl_string("hw.memsize").and_then(|v| v.trim().parse::<u64>().ok()) {
        lines.push(format!(
            "memory_gib: {:.0}",
            bytes as f64 / (1024.0 * 1024.0 * 1024.0)
        ));
    }
    lines.push(format!("ffmpeg: {}", ffmpeg_version()));
    lines
}

/// `libavcodec 62.28.100` version of the linked FFmpeg.
pub fn ffmpeg_version() -> String {
    // SAFETY: avcodec_version takes no arguments and returns an integer.
    let version = unsafe { ffmpeg_next::sys::avcodec_version() };
    format!(
        "libavcodec {}.{}.{}",
        version >> 16,
        (version >> 8) & 0xff,
        version & 0xff
    )
}

/// CPU time (user + system) consumed by the whole process so far.
///
/// Unix: `getrusage(RUSAGE_SELF)` (user + system). Windows: kernel32
/// `GetProcessTimes`, kernel + user (the `libc` crate has no `rusage` there).
/// Other platforms: zero.
pub fn process_cpu_time() -> Duration {
    #[cfg(unix)]
    // SAFETY: getrusage writes a plain struct; a zeroed rusage is a valid out-pointer.
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut usage) != 0 {
            return Duration::ZERO;
        }
        timeval(usage.ru_utime) + timeval(usage.ru_stime)
    }
    #[cfg(windows)]
    {
        windows_process_cpu_time()
    }
    #[cfg(not(any(unix, windows)))]
    {
        Duration::ZERO
    }
}

/// Converts Windows `FILETIME` ticks (100 ns each) to a `Duration`.
#[cfg_attr(not(windows), allow(dead_code))]
fn duration_from_100ns_ticks(ticks: u64) -> Duration {
    Duration::from_secs(ticks / 10_000_000) + Duration::from_nanos((ticks % 10_000_000) * 100)
}

/// Process CPU time (kernel + user) through kernel32 `GetProcessTimes`.
///
/// Declared here instead of pulling the `windows-sys` crate into the spike:
/// two calls, no new dependency/lockfile entry (AGENTS.md §8: swap to
/// `windows-sys` once the spike needs more Win32 calls). The arguments are
/// `HANDLE` (the `GetCurrentProcess()` pseudo-handle — never closed),
/// `FILETIME*` × 4 (`creation`, `exit`, `kernel`, `user`); 0 means failure.
#[cfg(windows)]
fn windows_process_cpu_time() -> Duration {
    use std::ffi::c_void;

    /// `FILETIME`: two 32-bit halves of 100-ns intervals since 1601-01-01 UTC.
    #[repr(C)]
    struct FileTime {
        low: u32,
        high: u32,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetProcessTimes(
            process: *mut c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }

    let mut creation = FileTime { low: 0, high: 0 };
    let mut exit = FileTime { low: 0, high: 0 };
    let mut kernel = FileTime { low: 0, high: 0 };
    let mut user = FileTime { low: 0, high: 0 };
    // SAFETY: the pseudo-handle needs no closing; the four out-pointers point
    // to live `FileTime` values with the layout kernel32 writes.
    unsafe {
        if GetProcessTimes(
            GetCurrentProcess(),
            &mut creation,
            &mut exit,
            &mut kernel,
            &mut user,
        ) == 0
        {
            return Duration::ZERO;
        }
        let ticks = |time: &FileTime| (u64::from(time.high) << 32) | u64::from(time.low);
        duration_from_100ns_ticks(ticks(&kernel)) + duration_from_100ns_ticks(ticks(&user))
    }
}

/// Whether `thread_cpu_time` is a real clock on this platform.
pub const THREAD_CPU_TIME_AVAILABLE: bool = cfg!(any(
    target_os = "macos",
    all(target_os = "linux", not(target_os = "android"))
));

/// CPU time (user + system) consumed by the calling thread so far.
///
/// Zero on platforms without a thread clock (see `THREAD_CPU_TIME_AVAILABLE`).
pub fn thread_cpu_time() -> Duration {
    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_os = "android"))
    ))]
    // SAFETY: clock_gettime with the per-thread CPU clock writes one timespec.
    unsafe {
        let mut ts: libc::timespec = std::mem::zeroed();
        if libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) != 0 {
            return Duration::ZERO;
        }
        Duration::from_secs(ts.tv_sec.max(0) as u64)
            + Duration::from_nanos(ts.tv_nsec.max(0) as u64)
    }
    #[cfg(not(any(
        target_os = "macos",
        all(target_os = "linux", not(target_os = "android"))
    )))]
    Duration::ZERO
}

#[cfg(unix)]
fn timeval(tv: libc::timeval) -> Duration {
    Duration::from_secs(tv.tv_sec.max(0) as u64) + Duration::from_micros(tv.tv_usec.max(0) as u64)
}

/// Reads a sysctl value as a string (macOS only, `None` elsewhere).
fn sysctl_string(name: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let cname = std::ffi::CString::new(name).ok()?;
        let mut buf = [0u8; 256];
        let mut len = buf.len();
        // SAFETY: `buf` is valid for `len` bytes; sysctlbyname writes at most
        // `len` bytes and stores the real size back.
        let status = unsafe {
            libc::sysctlbyname(
                cname.as_ptr(),
                buf.as_mut_ptr().cast(),
                &mut len,
                std::ptr::null_mut(),
                0,
            )
        };
        if status != 0 {
            return None;
        }
        let bytes = &buf[..len.min(buf.len())];
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = name;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filetime_ticks_convert_to_a_duration() {
        assert_eq!(duration_from_100ns_ticks(0), Duration::ZERO);
        assert_eq!(
            duration_from_100ns_ticks(10_000_000),
            Duration::from_secs(1)
        );
        assert_eq!(
            duration_from_100ns_ticks(12_345_678),
            Duration::from_secs(1) + Duration::from_nanos(234_567_800)
        );
        assert_eq!(
            duration_from_100ns_ticks(1),
            Duration::from_nanos(100),
            "one tick is 100 ns"
        );
    }

    #[cfg(unix)]
    #[test]
    fn process_cpu_time_is_non_negative_and_monotonic() {
        let first = process_cpu_time();
        let mut sum = 0u64;
        for i in 0..200_000u64 {
            sum = sum.wrapping_add(i.wrapping_mul(i));
        }
        std::hint::black_box(sum);
        let second = process_cpu_time();
        assert!(second >= first, "{second:?} < {first:?}");
    }
}
