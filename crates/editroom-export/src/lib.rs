//! Export pipeline for editroom-rs.
//!
//! Phase 0 ships only the capability contract. The real exporter (FFmpeg as a
//! separate process, loudness targets, reframe presets) is planned for P1;
//! see `docs/ARCHITECTURE.md`.

use editroom_media::engine_capability;

/// Capability level reported by the exporter.
pub fn exporter_capability() -> String {
    format!(
        "export: {} (media: {})",
        "phase0-placeholder",
        engine_capability()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exporter_reports_phase0() {
        assert!(exporter_capability().contains("phase0-placeholder"));
    }
}
