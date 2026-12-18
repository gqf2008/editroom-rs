//! VideoToolbox hardware decode through FFmpeg's hwaccel, following the
//! P0-verified aerodesk pattern (`aerodesk-codec/src/hw_decode.rs`,
//! read-only reference) adapted to macOS:
//!
//! `av_hwdevice_ctx_create(AV_HWDEVICE_TYPE_VIDEOTOOLBOX)` →
//! `hw_device_ctx` + a `get_format` callback that picks
//! `AV_PIX_FMT_VIDEOTOOLBOX` → decode → `av_hwframe_transfer_data` to read
//! the frame back into system memory (NV12), which then goes through the
//! normal sws path.
//!
//! ffmpeg-next has no wrapper for any of this, so the few calls are raw
//! FFI; every `unsafe` site carries its own SAFETY comment. Any failure
//! falls back to software decoding (the caller keeps the reason).

use std::ptr;

use ffmpeg_next as ffmpeg;
use ffmpeg_next::ffi;
use ffmpeg_next::frame::Video;

/// Owns one `AVBufferRef` for the hardware device; released on drop (the
/// decoder context holds its own reference and frees it in
/// `avcodec_free_context`).
pub(crate) struct HwDeviceGuard {
    device: *mut ffi::AVBufferRef,
}

// The buffer reference is refcounted by libavutil and only touched from the
// owning thread; moving it between threads transfers ownership.
unsafe impl Send for HwDeviceGuard {}

impl HwDeviceGuard {
    /// Creates a VideoToolbox device. `Err` when no hardware decoder is
    /// available (no macOS, no AVFoundation) — the caller falls back.
    pub(crate) fn videotoolbox() -> Result<HwDeviceGuard, String> {
        let mut device: *mut ffi::AVBufferRef = ptr::null_mut();
        // SAFETY: `device` is a stack pointer the call fills in on success
        // and leaves NULL on failure; type/opts/flags are all valid inputs.
        let status = unsafe {
            ffi::av_hwdevice_ctx_create(
                &mut device,
                ffi::AVHWDeviceType::AV_HWDEVICE_TYPE_VIDEOTOOLBOX,
                ptr::null(),
                ptr::null_mut(),
                0,
            )
        };
        if status >= 0 && !device.is_null() {
            Ok(HwDeviceGuard { device })
        } else {
            if !device.is_null() {
                // SAFETY: a reference the failed call still allocated.
                unsafe { ffi::av_buffer_unref(&mut device) };
            }
            Err(format!(
                "av_hwdevice_ctx_create(VideoToolbox) failed ({status})"
            ))
        }
    }
}

impl Drop for HwDeviceGuard {
    fn drop(&mut self) {
        if !self.device.is_null() {
            // SAFETY: `device` is a live reference created by
            // `av_hwdevice_ctx_create` and not freed anywhere else.
            unsafe { ffi::av_buffer_unref(&mut self.device) };
        }
    }
}

/// The `get_format` callback: picks VideoToolbox when the decoder offers
/// it, otherwise the first software format so decoding proceeds in
/// software (and the caller reports the fallback).
///
/// SAFETY (whole function): FFmpeg calls this during `avcodec_open2` and on
/// resolution changes, always with a candidate list terminated by
/// `AV_PIX_FMT_NONE`; the entries are `AVPixelFormat` discriminants, safe
/// to read.
unsafe extern "C" fn pick_videotoolbox_format(
    _context: *mut ffi::AVCodecContext,
    formats: *const ffi::AVPixelFormat,
) -> ffi::AVPixelFormat {
    if formats.is_null() {
        return ffi::AVPixelFormat::AV_PIX_FMT_NONE;
    }
    let mut first_software = ffi::AVPixelFormat::AV_PIX_FMT_NONE;
    let mut index = 0usize;
    loop {
        let format = unsafe { *formats.add(index) };
        if format == ffi::AVPixelFormat::AV_PIX_FMT_NONE {
            break;
        }
        if format == ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX {
            return format;
        }
        if first_software == ffi::AVPixelFormat::AV_PIX_FMT_NONE {
            first_software = format;
        }
        index += 1;
    }
    first_software
}

/// Configures an unopened codec context for VideoToolbox: installs the
/// format callback, attaches a device reference, and pins threading to one
/// (frame threading is incompatible with hwaccel — aerodesk's finding).
/// Consumes one reference of `device` on success.
pub(crate) fn attach_hw_context(
    context: &mut ffmpeg::codec::Context,
    device: &HwDeviceGuard,
) -> Result<(), String> {
    // SAFETY: `context` owns a valid `AVCodecContext` not yet opened; the
    // fields written are the documented hwaccel knobs. `av_buffer_ref`
    // returns a new reference for the context, which owns it from then on.
    unsafe {
        let pointer = context.as_mut_ptr();
        (*pointer).get_format = Some(pick_videotoolbox_format);
        (*pointer).thread_count = 1;
        let reference = ffi::av_buffer_ref(device.device);
        if reference.is_null() {
            return Err("av_buffer_ref(hw_device_ctx) failed".to_owned());
        }
        (*pointer).hw_device_ctx = reference;
    }
    Ok(())
}

/// True when the opened decoder actually engaged a hwaccel (the context
/// then names the software pixel format the hardware frames convert to).
pub(crate) fn hwaccel_engaged(context: &ffmpeg::codec::Context) -> bool {
    // SAFETY: a scalar read of a field FFmpeg maintains on the open
    // context; no ownership or mutation involved.
    unsafe { (*context.as_ptr()).sw_pix_fmt != ffi::AVPixelFormat::AV_PIX_FMT_NONE }
}

/// True when a decoded frame is still on the hardware surface.
pub(crate) fn is_hw_frame(frame: &Video) -> bool {
    frame.format() == ffmpeg::format::Pixel::from(ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX)
}

/// Copies a hardware frame back into system memory (NV12) for the sws
/// path. Returns an owned `Video` that frees itself.
pub(crate) fn hw_frame_to_software(hw_frame: &Video) -> Result<Video, crate::error::Error> {
    // SAFETY: `sw` starts as a fresh allocation; a successful
    // `av_hwframe_transfer_data` fills it with buffers `av_frame_free`
    // (inside `Video`'s Drop) releases. On failure `sw` is still empty and
    // freed explicitly.
    unsafe {
        let mut sw = ffi::av_frame_alloc();
        if sw.is_null() {
            return Err(crate::error::Error::Decode(
                "av_frame_alloc (hw readback) failed".to_owned(),
            ));
        }
        let status = ffi::av_hwframe_transfer_data(sw, hw_frame.as_ptr(), 0);
        if status < 0 {
            ffi::av_frame_free(&mut sw);
            return Err(crate::error::Error::Decode(format!(
                "av_hwframe_transfer_data failed ({status})"
            )));
        }
        // The transfer moves pixels but not timestamps: carry pts over so
        // seeking and scheduling keep working on the readback frames.
        // SAFETY: both frames are live AVFrames; scalar field copies only.
        let hw = *hw_frame.as_ptr();
        (*sw).pts = hw.pts;
        (*sw).best_effort_timestamp = hw.best_effort_timestamp;
        (*sw).duration = hw.duration;
        Ok(Video::wrap(sw))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dropped guard frees its reference (no leak); creating a device on
    /// a machine without AVFoundation yields `Err`, on macOS `Ok`. Either
    /// outcome is valid — the caller falls back to software.
    #[test]
    fn device_creation_is_reported_honestly() {
        match HwDeviceGuard::videotoolbox() {
            Ok(device) => {
                assert!(!device.device.is_null());
                drop(device);
            }
            Err(reason) => eprintln!("no VideoToolbox device here: {reason}"),
        }
    }

    /// The format callback picks VideoToolbox from a candidate list and a
    /// software format otherwise (exercised without a decoder).
    #[test]
    fn format_callback_prefers_videotoolbox() {
        let list = [
            ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX,
            ffi::AVPixelFormat::AV_PIX_FMT_YUV420P,
            ffi::AVPixelFormat::AV_PIX_FMT_NONE,
        ];
        // SAFETY: the candidate list is exactly what avcodec passes: a
        // NONE-terminated array of pixel formats.
        let picked = unsafe { pick_videotoolbox_format(ptr::null_mut(), list.as_ptr()) };
        assert_eq!(picked, ffi::AVPixelFormat::AV_PIX_FMT_VIDEOTOOLBOX);

        let software = [
            ffi::AVPixelFormat::AV_PIX_FMT_YUV422P,
            ffi::AVPixelFormat::AV_PIX_FMT_NONE,
        ];
        let picked = unsafe { pick_videotoolbox_format(ptr::null_mut(), software.as_ptr()) };
        assert_eq!(picked, ffi::AVPixelFormat::AV_PIX_FMT_YUV422P);
    }
}
