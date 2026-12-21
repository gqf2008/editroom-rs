//! Machine lines and CPU/RSS accounting for the timeline-canvas spike.
//! (Kept separate from spike A's sysinfo: a spike carries what it needs.)

use std::time::Duration;

/// Process CPU time (user + system) so far, via `getrusage(RUSAGE_SELF)`.
pub fn process_cpu_time() -> Duration {
    #[cfg(unix)]
    {
        // SAFETY: getrusage fills a plain rusage struct at the pointer.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        let status = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
        if status != 0 {
            return Duration::ZERO;
        }
        let user = Duration::new(
            usage.ru_utime.tv_sec.max(0) as u64,
            usage.ru_utime.tv_usec.max(0) as u32 * 1000,
        );
        let system = Duration::new(
            usage.ru_stime.tv_sec.max(0) as u64,
            usage.ru_stime.tv_usec.max(0) as u32 * 1000,
        );
        user + system
    }
    #[cfg(not(unix))]
    {
        Duration::ZERO
    }
}

/// Whole-life peak resident set size in MiB (`getrusage` `ru_maxrss`:
/// bytes on macOS, kilobytes on Linux). 0 where the platform has no rusage.
pub fn peak_rss_mib() -> f64 {
    #[cfg(unix)]
    {
        // SAFETY: same struct read as in process_cpu_time.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        let status = unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
        if status != 0 {
            return 0.0;
        }
        let bytes = if cfg!(target_os = "macos") {
            usage.ru_maxrss as f64
        } else {
            usage.ru_maxrss as f64 * 1024.0
        };
        bytes / (1024.0 * 1024.0)
    }
    #[cfg(not(unix))]
    {
        0.0
    }
}

/// `sysctl -n <name>` (macOS), `None` elsewhere or on error.
fn sysctl(name: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let c_name = std::ffi::CString::new(name).ok()?;
        let mut buffer = [0u8; 256];
        let mut length = buffer.len();
        // SAFETY: buffer is valid for `length` bytes and sysctlbyname writes
        // at most that many and stores the size actually written back.
        let status = unsafe {
            libc::sysctlbyname(
                c_name.as_ptr(),
                buffer.as_mut_ptr().cast(),
                &mut length,
                std::ptr::null_mut(),
                0,
            )
        };
        if status != 0 {
            return None;
        }
        let bytes = &buffer[..length.min(buffer.len())];
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
        Some(String::from_utf8_lossy(&bytes[..end]).into_owned())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = name;
        None
    }
}

/// One line per machine fact for the report header.
pub fn machine_lines() -> Vec<String> {
    let mut lines = vec![
        format!("os: {} {}", std::env::consts::OS, std::env::consts::ARCH),
        format!(
            "logical_cpus: {}",
            std::thread::available_parallelism().map_or(0, |n| n.get())
        ),
    ];
    if let Some(chip) = sysctl("machdep.cpu.brand_string") {
        lines.push(format!("chip: {chip}"));
    }
    if let Some(model) = sysctl("hw.model") {
        lines.push(format!("model: {model}"));
    }
    if let Some(bytes) = sysctl("hw.memsize").and_then(|v| v.trim().parse::<u64>().ok()) {
        lines.push(format!(
            "memory_gib: {:.0}",
            bytes as f64 / (1024.0 * 1024.0 * 1024.0)
        ));
    }
    lines
}
