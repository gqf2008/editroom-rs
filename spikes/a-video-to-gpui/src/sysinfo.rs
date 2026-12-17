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
pub fn process_cpu_time() -> Duration {
    // SAFETY: getrusage writes a plain struct; a zeroed rusage is a valid out-pointer.
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        if libc::getrusage(libc::RUSAGE_SELF, &mut usage) != 0 {
            return Duration::ZERO;
        }
        timeval(usage.ru_utime) + timeval(usage.ru_stime)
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

#[cfg(not(unix))]
fn timeval(_tv: libc::timeval) -> Duration {
    Duration::ZERO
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
