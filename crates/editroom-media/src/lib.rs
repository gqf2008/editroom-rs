//! Media engine for editroom-rs.
//!
//! Phase 0 ships only the capability contract so the workspace has a real,
//! testable seam. The engine itself (FFmpeg decode, hardware-decode
//! abstraction, audio graph, A/V sync, timeline model) is planned for P1;
//! see `docs/ARCHITECTURE.md`.

/// Capability level reported by the media engine.
pub fn engine_capability() -> &'static str {
    "phase0-placeholder"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_is_phase0() {
        assert_eq!(engine_capability(), "phase0-placeholder");
    }
}
