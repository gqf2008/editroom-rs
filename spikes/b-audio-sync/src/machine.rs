//! The machine facts the result row carries, so numbers can be compared.

/// One machine fact per line, e.g. `chip: Apple M4`.
pub fn machine_lines() -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!("os: {}", std::env::consts::OS));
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
    lines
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
