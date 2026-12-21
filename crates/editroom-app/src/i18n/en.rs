//! English translations: one exhaustive `match` over every [`Key`].

use super::key::Key;

pub(super) fn tr(key: Key) -> &'static str {
    match key {
        Key::CommonCancel => "Cancel",
        Key::CommonClose => "Close",
        Key::CommonSave => "Save",
        Key::CommonApply => "Apply",
        Key::CommonClear => "Clear",
        Key::CommonReset => "Reset",
        Key::CommonRemove => "Remove",
        Key::CommonReplace => "Replace",
        Key::CommonDiscard => "Discard",
        Key::CommonStart => "Start",
        Key::CommonOk => "OK",
        Key::CommonOn => "ON",
        Key::CommonOff => "OFF",
        Key::CommonCheck => "Check",
        Key::CommonPlan => "Plan",
        Key::TitleSearch => "Search",
        Key::TitleMcp => "MCP",
        Key::TitleMcpServer => "MCP Server",
        Key::TitleSettings => "Settings",
        Key::TitleMagic => "Magic",
        Key::TitleExport => "Export",
        Key::TitleQuit => "Quit editroom-rs",
        Key::LibraryMedia => "MEDIA",
        Key::LibrarySearch => "Search",
        Key::LibraryRelink => "Relink…",
        Key::LibraryOffline => "Offline",
        Key::LibraryOfflineNamed => "Offline: {}",
        Key::LibraryEmpty => "Imported media\nappears here",
        Key::PreviewDrop => "Drop video, audio or images anywhere",
        Key::PreviewImportHint => {
            "or press ⌘I to import  ·  MP4, MOV, MKV, WebM, WAV, MP3, JPG, PNG"
        }
        Key::PreviewFit => "Fit",
        Key::TimelineSplit => "Split",
        Key::TimelineDelete => "Delete",
        Key::TimelineStrip => "Strip",
        Key::TimelineSnap => "Snap",
        Key::TimelineSticky => "Sticky",
        Key::TimelineSkim => "Skim",
        Key::TimelineAudio => "Audio",
        Key::TimelineAddVideo => "Video",
        Key::TimelineAddAudio => "Audio",
        Key::TimelineEmptyHint => "Drag media here, or double-click it in the library",
        Key::TimelineBadgeFreeze => " · FREEZE",
        Key::TimelineBadgeRev => " · REV",
        Key::TimelineBadgeRamp => " · RAMP",
        Key::InspectorSectionVideoFade => "VIDEO FADE",
        Key::InspectorSectionAudioFade => "AUDIO FADE",
        Key::InspectorSectionGrade => "GRADE",
        Key::InspectorSectionTransition => "TRANSITION",
        Key::InspectorSectionSpeed => "SPEED",
        Key::InspectorSectionText => "TEXT",
        Key::InspectorSectionGeometry => "GEOMETRY",
        Key::InspectorSectionAudio => "AUDIO",
        Key::InspectorFadeIn => "Fade In",
        Key::InspectorFadeOut => "Fade Out",
        Key::InspectorLook => "Look",
        Key::InspectorNone => "None",
        Key::InspectorExposure => "Exposure",
        Key::InspectorContrast => "Contrast",
        Key::InspectorSaturate => "Saturate",
        Key::InspectorTemp => "Temp",
        Key::InspectorTint => "Tint",
        Key::InspectorShadows => "Shadows",
        Key::InspectorMidtones => "Midtones",
        Key::InspectorHighlights => "Highlights",
        Key::InspectorLookAmount => "Look amt",
        Key::InspectorLutPlaceholder => "LUT path (.cube)",
        Key::InspectorLutError => "LUT error: {}",
        Key::InspectorLutLoaded => "LUT loaded: {}",
        Key::InspectorGradeOn => "Grade On",
        Key::InspectorGradeOff => "Grade Off",
        Key::InspectorCopyGrade => "Copy Grade",
        Key::InspectorPasteGrade => "Paste Grade",
        Key::InspectorSelectClip => "Select a video or image clip to grade",
        Key::InspectorNothingSelected => "Nothing selected",
        Key::InspectorSequence => "Sequence",
        Key::InspectorDuration => "Duration",
        Key::InspectorDirection => "Direction",
        Key::InspectorSoftness => "Softness",
        Key::InspectorSpeed => "Speed",
        Key::InspectorStart => "Start",
        Key::InspectorEnd => "End",
        Key::InspectorSize => "Size",
        Key::InspectorTrack => "Track",
        Key::InspectorPosX => "Pos X",
        Key::InspectorPosY => "Pos Y",
        Key::InspectorScale => "Scale",
        Key::InspectorRotate => "Rotate",
        Key::InspectorOpacity => "Opacity",
        Key::InspectorGain => "Gain",
        Key::InspectorBlend => "Blend",
        Key::InspectorKind => "Kind",
        Key::InspectorAddDissolve => "Add Dissolve",
        Key::InspectorAddSpeedRamp => "Add Speed Ramp",
        Key::InspectorRegular => "Regular",
        Key::InspectorBold => "Bold",
        Key::InspectorOutline => "Outline",
        Key::InspectorShadow => "Shadow",
        Key::InspectorUnmute => "Unmute",
        Key::InspectorMute => "Mute",
        Key::InspectorUnsolo => "Unsolo",
        Key::InspectorSolo => "Solo",
        Key::InspectorUnlock => "Unlock",
        Key::InspectorLock => "Lock",
        Key::InspectorPreset => "Preset",
        Key::InspectorOff => "Off",
        Key::InspectorCustomEq => "Custom ({:+.0}/{:.0}/{:.0})",
        Key::InspectorSpeedRamp => "Speed ramp {:.2}× → {:.2}× (footage {:.2}s–{:.2}s)",
        Key::InspectorPeakRms => "Peak {:.1} dB · RMS {:.1} dB",
        Key::InspectorMeterSource => {
            "Meter source: cached waveform peaks (RMS envelope + peak, dBFS); levels refresh after the waveform decodes"
        }
        Key::InspectorNoWaveform => "No waveform yet (level meter needs the cached waveform)",
        Key::InspectorDipToBlack => "Dip to Black",
        Key::InspectorWipe => "Wipe",
        Key::InspectorDissolve => "Dissolve",
        Key::InspectorDirLtr => "Left → Right",
        Key::InspectorDirRtl => "Right → Left",
        Key::InspectorDirTtb => "Top → Bottom",
        Key::InspectorDirBtt => "Bottom → Top",
        Key::InspectorCurveLinear => "Linear",
        Key::InspectorCurveEaseIn => "Exponential",
        Key::InspectorCurveEaseOut => "Logarithmic",
        Key::InspectorCurveSmooth => "S-Curve",
        Key::InspectorLookWarmFilm => "Warm film",
        Key::InspectorLookGoldenHour => "Golden hour",
        Key::InspectorLookFilmPrint => "Film print",
        Key::InspectorLookTealOrange => "Teal and orange",
        Key::InspectorLookPastel => "Pastel",
        Key::InspectorLookBleachBypass => "Bleach bypass",
        Key::InspectorLookMono => "Mono",
        Key::InspectorLookCoolNight => "Cool night",
        Key::ExportFormat => "Format",
        Key::ExportResolution => "Resolution",
        Key::ExportHeight => "Height",
        Key::ExportCropCentreX => "Crop centre X",
        Key::ExportCropCentreY => "Crop centre Y",
        Key::ExportQuality => "Quality",
        Key::ExportLoudness => "Loudness",
        Key::ExportTruePeak => "True peak",
        Key::ExportShapeVertical => "Vertical 9:16",
        Key::ExportShapeSquare => "Square 1:1",
        Key::ExportShapeCustom => "Custom {}×{}",
        Key::ExportShapeOriginal => "Original",
        Key::ExportHeightSource => "Source",
        Key::ExportQualityHigh => "High",
        Key::ExportQualityWeb => "Web (smaller)",
        Key::ExportLoudnessAsMixed => "As mixed",
        Key::ExportPeakDefault => "Format default",
        Key::ExportRangeInOut => "Range: In→Out",
        Key::ExportRangeWhole => "Range: Whole",
        Key::ExportAudioOn => "Audio: On",
        Key::ExportAudioOff => "Audio: Off",
        Key::ExportComposedNote => {
            "Composed export: grade/LUT, transitions, text, overlays, freeze/speed, loudness normalisation + true-peak limiter, reframe. Web quality re-encodes at the lower bitrate; WebM uses VP9/Opus."
        }
        Key::ExportOutputCrop => {
            "Output {}×{} · crop centre X {:.2} · Y {:.2} — drag the bright frame to choose what to keep"
        }
        Key::ExportOutputNocrop => {
            "Output {}×{} keeps the sequence's shape: pick a different Resolution to crop"
        }
        Key::ExportExporting => "Exporting to {} … {:.0}%",
        Key::ExportFailed => "Failed: {}",
        Key::ExportEnterPath => "Enter an output path (default: beside the project, or ~/Movies)",
        Key::ExportNoFrame => "No frame at this playhead",
        Key::ExportFormatWav => "WAV Audio",
        Key::ExportFormatFcpxml => "FCPXML Timeline",
        Key::ExportWavSummary => "48 kHz · 24-bit",
        Key::ExportXmlNote => {
            "For Final Cut Pro and DaVinci Resolve. References original media files on disk without rendering."
        }
        Key::ExportXmlSummaryTitle => "FCPXML 1.10 TIMELINE",
        Key::ExportXmlSummaryVideo => "{} video tracks · {} clips",
        Key::ExportXmlSummaryAudio => "{} audio tracks · {} clips",
        Key::ExportXmlSummaryEdits => "Cuts, transforms, speed, dissolves, audio levels",
        Key::ExportXmlSummaryEditsMarkers => {
            "Cuts, transforms, speed, dissolves, audio levels, {} markers"
        }
        Key::ExportXmlSummaryNote => {
            "Editroom-only effects (color grades, voice isolation, equalizers, speed ramps) don't transfer via XML."
        }
        Key::ExportXmlVersion => "FCPXML 1.10",
        Key::ExportXmlClips => "{} clips",
        Key::ExportNoAudio => "There's no audio on the timeline.",
        Key::ExportNothingOnTimeline => "There's nothing on the timeline.",
        Key::DialogOpenTitle => "Open Project",
        Key::DialogOpenHint => {
            "Path to a .room or .cutplay file — relative paths resolve beside the open project file, or in your home folder for a new project (Enter to open, Esc to cancel)"
        }
        Key::DialogSaveAsTitle => "Save Project As",
        Key::DialogSaveAsHint => {
            "Path to save the .room project to — relative paths resolve beside the project file, or in your home folder for a new project (Enter to save, Esc to cancel)"
        }
        Key::DialogImportTitle => "Import Media",
        Key::DialogImportHint => {
            "Media or folder path(s), separated by ';' (Enter to import, Esc to cancel)"
        }
        Key::DialogRelinkTitle => "Relink Missing Media",
        Key::DialogRelinkHint => {
            "Path to the media file to relink (Enter to relink, Esc to cancel)"
        }
        Key::DialogLocateFolderTitle => "Locate Folder",
        Key::DialogLocateFolderHint => "Where the folder is now (Enter to locate, Esc to cancel)",
        Key::DialogOverwriteTitle => "Replace Existing File?",
        Key::DialogOverwriteBody => "{} already exists. Replace it?",
        Key::DialogUnsavedTitle => "Unsaved Changes",
        Key::DialogUnsavedBody => "{} has unsaved changes. Save them before {}?",
        Key::DialogUnsavedActionNew => "starting a new project",
        Key::DialogUnsavedActionOpen => "opening {}",
        Key::DialogUnsavedActionCloseTab => "closing this project",
        Key::DialogUnsavedActionCloseWindow => "closing the window",
        Key::DialogUnsavedActionQuit => "quitting editroom-rs",
        Key::DialogUnsavedThisProject => "This project",
        Key::SearchTitle => "Search & Transcripts",
        Key::SearchQueryLabel => "QUERY (type in the Media search box)",
        Key::SearchPlaceholder => "Search media…",
        Key::SearchStatus => "Search: {} · tags searched: {} · transcript searched: {} · {}",
        Key::SearchModeDegraded => "degraded",
        Key::SearchModeFull => "full",
        Key::SearchTranscription => "Transcription: {}",
        Key::SearchTagging => "Tagging: {}",
        Key::SearchRunningOne => {
            "Analysis running: {} of {} asset done (transcribe + tag run in the background)"
        }
        Key::SearchRunningOther => {
            "Analysis running: {} of {} assets done (transcribe + tag run in the background)"
        }
        Key::SearchCompleteOne => "Analysis complete: {} of {} asset analysed",
        Key::SearchCompleteOther => "Analysis complete: {} of {} assets analysed",
        Key::SearchNote => "Analysis note: {}",
        Key::SearchNoMatches => "No matches.",
        Key::SearchExplainer => {
            "Type in the Media panel's search box: names, metadata, content tags and transcripts are searched. Tags need a local tagger (analysis.taggerCmd or analysis.taggerUrl in the settings file); transcripts need a whisper-compatible CLI (analysis.whisperBin/model). Without them the search degrades and says why above."
        }
        Key::SearchSources => "sources: {} · score {:.2}{}",
        Key::MagicPromptLabel => "PROMPT",
        Key::MagicPromptPlaceholder => {
            "Describe what to change (e.g. trim to 4 seconds, add a title, tighten)"
        }
        Key::MagicConfirmApply => "Confirm Apply",
        Key::MagicProvider => "Provider: {}",
        Key::MagicLocalDefault => "Local rules (default)",
        Key::MagicProvidersLabel => "PROVIDERS",
        Key::MagicSettingsLine => "Settings (hot reload): remoteEnabled={} · allowInsecureHttp={}",
        Key::MagicBaseModelLine => "baseUrl={} · model={} — edit them in the Settings panel",
        Key::MagicOfficialDefaults => "(official defaults)",
        Key::MagicProviderDefault => "(provider default)",
        Key::MagicRemote => "remote",
        Key::MagicLocalRules => "local rules",
        Key::MagicReady => "ready",
        Key::MagicOff => "off",
        Key::MagicKeyEnvOnly => " · key: env only",
        Key::MagicProviderHeader => "{} {} [{}] {}",
        Key::MagicChecking => "Checking {}…",
        Key::MagicCheckResult => "Check {}: {} — {}",
        Key::MagicOk => "ok",
        Key::MagicError => "error",
        Key::MagicPrivacy => {
            "Privacy: the local rule planner is deterministic and offline; remote OpenAI-compatible / Anthropic providers stay OFF unless magic.remoteEnabled is on in the settings file and a key is set in the environment (OPENAI_API_KEY / ANTHROPIC_API_KEY; never stored here or printed). Check validates configuration and, for a local endpoint only, probes its TCP port — it never calls a paid service."
        }
        Key::MagicPreviewLabel => "PREVIEW (CONFIRM TO APPLY)",
        Key::MagicRecentPrompts => "RECENT PROMPTS",
        Key::MagicHistoryLine => "· {}",
        Key::MagicNeedsProject => "Magic needs an open project",
        Key::MagicNothingToDo => "The local planner found nothing to do for that request",
        Key::MagicPlannedStepsOne => "{} planned step",
        Key::MagicPlannedStepsOther => "{} planned steps",
        Key::MagicCheckLocalReady => "local rules ready (offline, deterministic)",
        Key::MagicCheckLocalReachable => "{}: local endpoint {} reachable in {:.0} ms",
        Key::MagicCheckConnectError => "connectivity error for {}: {}",
        Key::MagicCheckRemoteValid => {
            "{}: configuration valid for {} (remote request not sent automatically)"
        }
        Key::MagicCheckOfficialValid => {
            "{}: configuration valid (official remote endpoint; not contacted automatically)"
        }
        Key::SettingsFileLabel => "SETTINGS FILE (hot reload)",
        Key::SettingsFileLine => "File: {}",
        Key::SettingsStatusLine => {
            "Status: {} · stamp {} · origin: file = settings.json, default = built-in default · {} {}"
        }
        Key::SettingsKeyWordOne => "key",
        Key::SettingsKeyWordOther => "keys",
        Key::SettingsError => "Settings error: {}",
        Key::SettingsEmptyField => "(empty — click to edit)",
        Key::SettingsValueNotSet => "(not set)",
        Key::SettingsOriginFile => "file",
        Key::SettingsOriginDefault => "default",
        Key::SettingsStatusMissing => "missing (defaults in use)",
        Key::SettingsStatusLoaded => "loaded",
        Key::SettingsStatusCorrupt => "corrupt (defaults in use; file left untouched)",
        Key::SettingsStatusUnreadable => "unreadable",
        Key::SettingsAreaMagic => "MAGIC",
        Key::SettingsAreaMcp => "MCP",
        Key::SettingsAreaAnalysis => "ANALYSIS",
        Key::SettingsAreaApp => "APP",
        Key::SettingsAreaOther => "OTHER",
        Key::SettingsAreaExport => "EXPORT",
        Key::SettingsCredentialsLabel => {
            "CREDENTIALS (environment variables — only checked for presence; never shown or stored)"
        }
        Key::SettingsCredProvided => "provided via environment variable (value hidden)",
        Key::SettingsCredNotSet => "not set in the environment",
        Key::SettingsPrivacyLabel => "PRIVACY",
        Key::SettingsPrivacyText => {
            "Every switch above is read from the settings file on each use (hot reload): editing the file outside the app takes effect without a restart. Credentials (API keys) stay in environment variables and are never written here or printed. No telemetry."
        }
        Key::SettingsDocMagicRemoteEnabled => {
            "Let the compatible providers reach remote endpoints (off: local endpoints only)."
        }
        Key::SettingsDocMagicAllowInsecureHttp => {
            "Allow a key over plain http:// to a host that is not loopback."
        }
        Key::SettingsDocMagicBaseUrl => {
            "Root URL of the compatible providers; empty is each provider's official endpoint."
        }
        Key::SettingsDocMagicModel => {
            "Model asked of both compatible providers; empty is each provider's default."
        }
        Key::SettingsDocMagicTimeoutSeconds => {
            "Total deadline of one provider request, in seconds (1..=600)."
        }
        Key::SettingsDocMagicHistoryEnabled => {
            "Record the prompts sent with Magic in the prompt history file."
        }
        Key::SettingsDocMcpAllowDownload => {
            "Let the MCP server download media from the Internet (download_media)."
        }
        Key::SettingsDocMcpPort => "TCP port the MCP server listens on.",
        Key::SettingsDocAnalysisWhisperEnabled => {
            "Use the local whisper-compatible command line for transcripts."
        }
        Key::SettingsDocAnalysisWhisperBin => {
            "The whisper-compatible program; empty is the first one found on PATH."
        }
        Key::SettingsDocAnalysisWhisperModel => {
            "The whisper model to load; empty is the program's own default."
        }
        Key::SettingsDocAnalysisWhisperArgs => {
            "Extra arguments for the whisper command line, split on whitespace; a placeholder token makes the list a full template."
        }
        Key::SettingsDocAnalysisTaggerCmd => "The local tagger program; empty configures none.",
        Key::SettingsDocAnalysisTaggerArgs => {
            "Extra arguments for the tagger program, split on whitespace; a placeholder token makes the list a full template."
        }
        Key::SettingsDocAnalysisTaggerUrl => {
            "A local HTTP tagger endpoint, used when no tagger program is set."
        }
        Key::SettingsDocAnalysisTaggerEnabled => {
            "Use the local tagger for content tags; off leaves search without tags."
        }
        Key::SettingsDocAnalysisWhisperFlavor => {
            "CLI family override for the whisper program: whisper-cpp, ctranslate2 or openai; empty detects from --help."
        }
        Key::SettingsDocAnalysisWhisperLanguage => {
            "Default language code for transcripts; empty auto-detects."
        }
        Key::SettingsDocAnalysisWhisperTimeoutSecs => {
            "Per-call timeout of the whisper command line, in seconds."
        }
        Key::SettingsDocAnalysisCacheDir => {
            "Where transcripts and tags are cached; empty is the platform cache directory."
        }
        Key::SettingsDocAppTheme => {
            "The theme: dark (default, as in the original), system (follows the OS), light, grey or amber."
        }
        Key::SettingsDocAppAudioScrubbing => "Hear sound while dragging the playhead.",
        Key::SettingsDocAppFilmstrips => "Draw filmstrips on video clips.",
        Key::SettingsDocAppSnapping => {
            "Snap dragged edges to the playhead, markers and clip edges."
        }
        Key::SettingsDocAppSkimming => "Preview frames while hovering the timeline.",
        Key::SettingsDocAppPlayFromSkimmer => {
            "Space while skimming plays from the skimmer; off plays from the playhead."
        }
        Key::SettingsDocAppLanguage => {
            "The interface language: system (follows the OS), en, zh-Hans, zh-Hant or ja."
        }
        Key::SettingsDocExportFcpxmlEnabled => {
            "Offer FCPXML Timeline in the export sheet's Format menu."
        }
        Key::McpStartLabel => "START THE LOCAL MCP SERVER",
        Key::McpEndpoint => {
            "Endpoint: http://127.0.0.1:47920/mcp · Host/Origin validated (loopback only) · 56 tools (read/edit/trim/grade/transition/export/undo/save). The app itself does not open a socket; start the server from a terminal and point your MCP client at it."
        }
        Key::StatusSettingOn => "{} on",
        Key::StatusSettingOff => "{} off",
        Key::StatusSettingError => "Setting {}: {}",
        Key::StatusSettingSaved => "Setting {} saved",
        Key::StatusSettingReset => "Setting {} reset to default",
        Key::StatusSettingEqual => "Setting {} = {}",
        Key::StatusMagicPlanReady => "Magic plan ready — review the steps",
        Key::StatusMagicPlanReadyShort => "Magic plan ready",
        Key::StatusMagicCancelled => "Magic plan cancelled",
        Key::StatusMagicError => "Magic: {}",
        Key::StatusMagicProviderError => "Magic {}: {}",
        Key::StatusExportCancelling => "Cancelling export…",
        Key::StatusExportStartFailed => "Export failed to start: {}",
        Key::StatusGiveOutputPath => "Give an output path first",
        Key::StatusOpenCancelled => "Open cancelled: no path given",
        Key::StatusSaveCancelled => "Save cancelled: no path given",
        Key::StatusSaving => "Saving {}…",
        Key::StatusSaveFailed => "Save failed: {}",
        Key::StatusImportCancelled => "Import cancelled: no path given",
        Key::StatusImporting => "Importing…",
        Key::StatusImportFailed => "Import failed: {}",
        Key::StatusRelinkCancelledItem => "Relink cancelled: no library item",
        Key::StatusRelinkCancelledPath => "Relink cancelled: no path given",
        Key::StatusRelinked => "Relinked to {}",
        Key::StatusRelinkFailed => "Relink failed: {}",
        Key::StatusLocateFolderCancelled => "Locate folder cancelled: no path given",
        Key::StatusFolderLocated => "Folder located at {}",
        Key::StatusLocateFolderFailed => "Locate folder failed: {}",
        Key::StatusFolderReloaded => "Folder reloaded from disk",
        Key::StatusReloadFolderFailed => "Reload folder failed: {}",
        Key::StatusRelocatingFolder => "Relocating folder…",
        Key::StatusReloadingFolder => "Reloading folder from disk…",
        Key::StatusFolderReloadedWarnings => "Folder reloaded from disk, with warnings: {}",
        Key::StatusFolderLocatedWarnings => "Folder located at {} — warnings: {}",
        Key::StatusFolderSyncedWarnings => "Folder sync warnings: {}",
        Key::StatusOpening => "Opening {}…",
        Key::StatusOpenFailed => "Open failed: {}",
        Key::StatusMarkerDeleted => "Marker deleted",
        Key::StatusDeleteMarkerFailed => "Delete marker failed: {}",
        Key::StatusSplitFailed => "Split failed: {}",
        Key::StatusMoved => "Moved clips {:+.2}s",
        Key::StatusMoveFailed => "Move failed: {}",
        Key::StatusMoveCancelled => "Move cancelled (no change)",
        Key::StatusStickyTrim => "Sticky trim {:+.2}s",
        Key::StatusStickyTrimFailed => "Sticky trim failed: {}",
        Key::StatusTrimFailed => "Trim failed: {}",
        Key::StatusTrackFailed => "Track update failed: {}",
        Key::StatusTrackGainFailed => "Track gain failed: {}",
        Key::StatusFadeFailed => "Fade failed: {}",
        Key::StatusGainFailed => "Gain failed: {}",
        Key::StatusTrimmedTo => "Trimmed to {:.2}s",
        Key::StatusNoProjectTimeline => {
            "Open or create a project to edit its timeline (⌘N new, ⌘O open)"
        }
        Key::StatusMarkerSelected => "Marker \"{}\" selected: ⌫ deletes it",
        Key::MarkerPanelTitle => "MARKER",
        Key::MarkerNamePlaceholder => "Name",
        Key::MarkerDelete => "Delete Marker",
        Key::StatusFullscreenNeedsWindow => "Full Screen Viewer needs the window",
        Key::StatusStickyOn => {
            "Sticky Edges on: dragging a clip edge with R (see the toolbar) moves neighbours"
        }
        Key::StatusStickyOff => "Sticky Edges off",
        Key::StatusRevealed => "Revealed in Media",
        Key::StatusLibraryItemMissing => "The clip's library item is missing",
        Key::StatusLastTab => {
            "This is the last tab — close the window or quit to leave (⌘N opens a new tab)"
        }
        Key::StatusClosedTabOne => "Closed tab {}; {} tab open",
        Key::StatusClosedTabOther => "Closed tab {}; {} tabs open",
        Key::StatusCommandUnavailable => "{} is not available right now",
        Key::StatusOnlyOneTab => "{}: only one tab is open",
        Key::StatusTabOf => "Tab {} of {}",
        Key::StatusNewProjectOne => "New project in tab {} ({} tab open)",
        Key::StatusNewProjectOther => "New project in tab {} ({} tabs open)",
        Key::StatusNoMediaInDrop => "No supported media files in the drop",
        Key::MenuApp => "editroom-rs",
        Key::MenuFile => "File",
        Key::MenuEdit => "Edit",
        Key::MenuClip => "Clip",
        Key::MenuMarker => "Marker",
        Key::MenuView => "View",
        Key::CommandNew => "New",
        Key::CommandOpen => "Open…",
        Key::CommandSave => "Save",
        Key::CommandSaveAs => "Save As…",
        Key::CommandImportMedia => "Import Media…",
        Key::CommandExport => "Export…",
        Key::CommandCloseTab => "Close",
        Key::TabClose => "Close Tab",
        Key::TabCloseOthers => "Close Other Tabs",
        Key::TabMoreTabsOne => "{} more tab",
        Key::TabMoreTabsOther => "{} more tabs",
        Key::TooltipHide => "Hide",
        Key::TooltipShow => "Show",
        Key::TooltipUnlock => "Unlock",
        Key::TooltipViewerZoom => "Viewer zoom",
        Key::CommandPreviousTab => "Show Previous Tab",
        Key::CommandNextTab => "Show Next Tab",
        Key::CommandUndo => "Undo",
        Key::CommandRedo => "Redo",
        Key::CommandPlayPause => "Play / Pause",
        Key::CommandStepBack => "Back One Frame",
        Key::CommandStepForward => "Forward One Frame",
        Key::CommandPreviousEdit => "Previous Edit",
        Key::CommandNextEdit => "Next Edit",
        Key::CommandGoToStart => "Go to Start",
        Key::CommandGoToEnd => "Go to End",
        Key::CommandLoop => "Loop Playback",
        Key::CommandFullScreenViewer => "Full Screen Viewer",
        Key::CommandSelectTool => "Select Tool",
        Key::CommandCutTool => "Cut Tool",
        Key::CommandThumbnails => "Filmstrips",
        Key::CommandSnapping => "Snapping",
        Key::CommandSticky => "Sticky Edges",
        Key::CommandSkimming => "Skimming",
        Key::CommandAudioScrubbing => "Audio Scrubbing",
        Key::CommandSplit => "Split at Playhead",
        Key::CommandAddDissolve => "Add Dissolve",
        Key::CommandEvenOutLevels => "Even Out Audio Levels",
        Key::CommandCutToBeat => "Cut to Beat",
        Key::CommandDetachAudio => "Detach Audio",
        Key::CommandDuplicate => "Duplicate",
        Key::CommandFreezeFrame => "Freeze Frame",
        Key::CommandReverse => "Reverse",
        Key::CommandCopyProperties => "Copy Properties",
        Key::CommandPasteProperties => "Paste Properties",
        Key::CommandCopyGrade => "Copy Grade",
        Key::CommandPasteGrade => "Paste Grade",
        Key::CommandMatchSequence => "Match Sequence to Clip",
        Key::CommandRevealInMedia => "Reveal in Media",
        Key::CommandDelete => "Delete",
        Key::CommandRippleDelete => "Ripple Delete",
        Key::CommandRippleTrimStart => "Ripple Trim Start to Playhead",
        Key::CommandRippleTrimEnd => "Ripple Trim End to Playhead",
        Key::CommandCloseAllGaps => "Close All Gaps",
        Key::CommandAddText => "Add Text",
        Key::CommandAddSolid => "Add Solid",
        Key::CommandCaptionsAdd => "Add Captions",
        Key::CommandCaptionsRemove => "Remove Captions",
        Key::CommandAddVideoTrack => "Add Video Track",
        Key::CommandAddAudioTrack => "Add Audio Track",
        Key::CommandAddMarker => "Add Marker",
        Key::CommandClearMarkers => "Clear All Markers",
        Key::CommandSetIn => "Set In",
        Key::CommandSetOut => "Set Out",
        Key::CommandClearInOut => "Clear In and Out",
        Key::CommandZoomIn => "Zoom In",
        Key::CommandZoomOut => "Zoom Out",
        Key::CommandZoomToFit => "Zoom to Fit",
        Key::ProjectUntitled => "Untitled",
        Key::SearchBoolYes => "yes",
        Key::SearchBoolNo => "no",
        Key::MagicLineLabelMusic => "Music",
        Key::MagicLineLabelTitle => "Title",
        Key::MagicLineLabelPlace => "Place",
        Key::MagicLineLabelTrim => "Trim",
        Key::MagicLineLabelMove => "Move",
        Key::MagicLineLabelCut => "✂ Cut",
        Key::MagicLineLabelDelete => "Delete",
        Key::MagicLineLabelGainDb => "{} dB",
        Key::MagicLineLabelFadeIn => "Fade in",
        Key::MagicLineLabelFadeOut => "Fade out",
        Key::MagicLineLabelSpeed => "Speed ×{}",
        Key::MagicLineLabelSpeedRamp => "Speed ramp",
        Key::MagicLineLabelNoSpeedRamp => "No speed ramp",
        Key::MagicLineLabelFrame => "Frame",
        Key::MagicLineLabelFreeze => "Freeze",
        Key::MagicLineLabelUnfreeze => "Unfreeze",
        Key::MagicLineLabelMute => "Mute",
        Key::MagicLineLabelUnmute => "Unmute",
        Key::MagicLineLabelLoudness => "Loudness",
        Key::MagicLineLabelMarker => "Marker",
        Key::MagicLineLabelZoom => "Zoom",
        Key::MagicLineLabelZoomOff => "Zoom off",
        Key::MagicLineLabelInOut => "In/Out",
        Key::MagicLineLabelAddVideoTrack => "Add video track",
        Key::MagicLineLabelAddAudioTrack => "Add audio track",
        Key::MagicLinePlaceOne => "Place {} clip: {}",
        Key::MagicLinePlaceOther => "Place {} clips: {}",
        Key::MagicLinePlacedClip => "{} {} on {} from {} for {}",
        Key::MagicLineKindVideo => "video",
        Key::MagicLineKindAudio => "audio",
        Key::MagicLineKindImage => "image",
        Key::MagicLineKindSolid => "solid",
        Key::MagicLineKindText => "text",
        Key::MagicLineNameTitle => "title",
        Key::MagicLineNameClip => "clip",
        Key::MagicLineNameText => "Text",
        Key::MagicLineNameSolid => "Solid",
        Key::MagicLineNoClips => "no clips",
        Key::MagicLineTrackFallback => "track {}",
        Key::MagicLineTrimHead => "Trim head of {} to {}",
        Key::MagicLineTrimTail => "Trim tail of {} to {}",
        Key::MagicLineMove => "Move {} from {} to {}",
        Key::MagicLineMoveTrackChangeOne => "({} track change)",
        Key::MagicLineMoveTrackChangeOther => "({} track changes)",
        Key::MagicLineBlade => "Cut {} at {}",
        Key::MagicLineDelete => "Delete {} ({})",
        Key::MagicLineRipple => "ripple",
        Key::MagicLineLeaveGap => "leave gap",
        Key::MagicLineType => "Type \"{}\" into title {}",
        Key::MagicLineGain => "Set gain of {} to {:.1} dB",
        Key::MagicLineFadeIn => "Fade in {} over {}",
        Key::MagicLineFadeOut => "Fade out {} over {}",
        Key::MagicLineLookOff => "Take the look off {}",
        Key::MagicLineLookSet => "Give {} the {} look",
        Key::MagicLineGrade => "Set {} of {} to {:.2}",
        Key::MagicLineGradeSaturation => "Saturation",
        Key::MagicLineGradeTemperature => "Temperature",
        Key::MagicLineTransition => "Add {} ({}) into {}",
        Key::MagicLineSetSpeed => "Set speed of {} to ×{}",
        Key::MagicLineSetSpeedRamp => "Set speed ramp on {}",
        Key::MagicLineClearSpeedRamp => "Clear speed ramp on {}",
        Key::MagicLineSetFrame => "Set frame to {}×{}",
        Key::MagicLineFreeze => "Freeze {}",
        Key::MagicLineUnfreeze => "Unfreeze {}",
        Key::MagicLineMute => "Mute {}",
        Key::MagicLineUnmute => "Unmute {}",
        Key::MagicLineLoudness => "Set loudness target to {:.1} LUFS, {:.1} dBTP",
        Key::MagicLineAddMarker => "Add marker \"{}\" at {}",
        Key::MagicLineZoom => "Zoom {} ×{}{} on {}",
        Key::MagicLineZoomModeIn => "In",
        Key::MagicLineZoomModeOut => "Out",
        Key::MagicLineZoomModeInOut => "InOut",
        Key::MagicLineZoomLinear => "(linear)",
        Key::MagicLineZoomOff => "Take the zoom off {}",
        Key::MagicLineInOutClear => "Clear in and out points",
        Key::MagicLineInOutSet => "Set in/out to {} / {}",
        Key::MagicLineNone => "none",
        Key::MagicLineAddTrack => "Add {} track {}",
        Key::MagicLineRelayoutOne => "Relayout {} group: {}",
        Key::MagicLineRelayoutOther => "Relayout {} groups: {}",
        Key::MagicLineRelayoutItem => "{} → {}",
        Key::MagicProviderNoteLocal => {
            "offline rule planner; nothing leaves this machine; deterministic"
        }
        Key::MagicProviderNoteOpenai => {
            "OpenAI-compatible /v1/chat/completions endpoint; a local endpoint (settings magic.baseUrl) is allowed without remote and uses EDITROOM_MAGIC_LOCAL_KEY only; remote needs the settings switch magic.remoteEnabled and OPENAI_API_KEY; https:// (rustls) or local http://"
        }
        Key::MagicProviderNoteAnthropic => {
            "Anthropic-compatible /v1/messages endpoint; a local endpoint (settings magic.baseUrl) is allowed without remote and uses EDITROOM_MAGIC_LOCAL_KEY only; remote needs the settings switch magic.remoteEnabled and ANTHROPIC_API_KEY; https:// (rustls) or local http://"
        }
        Key::MagicProviderNoteApple => {
            "macOS FoundationModels placeholder: reports Unsupported (Apple-only API)"
        }
        Key::SearchTranscriptAvailable => {
            "{} available; transcripts from the cache and fresh transcriptions are searched"
        }
        Key::SearchTranscriptUnavailable => "whisper CLI unavailable",
        Key::SearchTranscriptUnknown => "whisper CLI status unknown",
        Key::SearchTaggerAvailable => {
            "{} available; content tags from the cache and fresh tagging are searched"
        }
        Key::SearchTaggerUnavailable => "{} unavailable",
        Key::SearchTaggerNotConfigured => "no local tagger configured yet",
        Key::LibraryPhoto => "Photo",
        Key::MenuAddToTimeline => "Add to Timeline",
        Key::MenuMatchSequence => "Match Sequence to Clip",
        Key::MenuLocate => "Locate…",
        Key::MenuShowInFinder => "Show in Finder",
        Key::MenuReloadFromDisk => "Reload from Disk",
        Key::MenuReloadFolder => "Reload Folder from Disk",
        Key::MenuDelete => "Delete",
        Key::MenuOpenFolder => "Open",
        Key::MenuDeleteFolder => "Delete Folder",
        Key::MenuViewAs => "View as",
        Key::LibraryLayoutThumbnails => "Thumbnails",
        Key::LibraryLayoutList => "List",
        Key::MenuAddText => "Add Text",
        Key::MenuAddSolid => "Add Solid",
        Key::MenuImportMedia => "Import Media…",
        Key::LibraryFolderItemOne => "{} item",
        Key::LibraryFolderItemOther => "{} items",
        Key::LibraryFolderMissing => "Missing",
        Key::LibraryFolderMissingNamed => "“{}” can't be found",
        Key::LibrarySearchFolder => "Search folder",
        Key::LibraryNoMatch => "No media matches “{}”",
        Key::DialogDeleteAssetTitle => "Delete “{}”?",
        Key::DialogDeleteFolderTitle => "Delete the folder “{}”?",
        Key::DialogDeleteBodyOne => {
            "{} clip on the timeline uses it and will be deleted too. The files stay on your Mac, and Undo brings everything back."
        }
        Key::DialogDeleteBodyOther => {
            "{} clips on the timeline use it and will be deleted too. The files stay on your Mac, and Undo brings everything back."
        }
        Key::MenuNameTrack => "Name Track…",
        Key::MenuRenameTrack => "Rename Track…",
        Key::MenuClearName => "Clear Name",
        Key::MenuDuckUnder => "Duck Under",
        Key::MenuDuckNone => "None",
        Key::MenuDuckDownDb => "Down {} dB",
        Key::MenuDeleteTrack => "Delete Track",
        Key::TrackNamePlaceholder => "Name",
        Key::StatusReloaded => "Reloaded from disk",
        Key::StatusReloadFailed => "Reload failed: {}",
        Key::StatusRemoveFailed => "Delete failed: {}",
        Key::StatusMatchSequenceFailed => "Match Sequence failed: {}",
        Key::StatusShowInFinderFailed => "Show in Finder failed: {}",
        Key::StatusTrackRenameFailed => "Track rename failed: {}",
        Key::StatusTrackDeleteFailed => "Track delete failed: {}",
        Key::StatusDuckFailed => "Duck failed: {}",
        Key::TimelineCaptionLabel => "Captions",
        Key::TimelineCaptionListening => "Listening for what's said…",
        Key::CaptionStatusListening => "Listening for what's said in the captioned clips…",
        Key::CaptionStatusUnavailable => "Captions are unavailable: {}",
        Key::CaptionStatusError => "Transcription failed: {}",
        Key::CaptionStatusNoSpeech => "No speech heard in the captioned clips",
        Key::CaptionNotesLabel => "Transcription notes",
        Key::MenuShowCaptions => "Show Captions",
        Key::MenuHideCaptions => "Hide Captions",
        Key::MenuDeleteCaptionTrack => "Delete Caption Track",
        Key::InspectorCaptionTitle => "Captions",
        Key::InspectorCaptionTitleOne => "Caption",
        Key::InspectorCaptionTitleMany => "{} captions",
        Key::InspectorCaptionSectionCaption => "CAPTION",
        Key::InspectorCaptionSectionStyle => "STYLE",
        Key::InspectorCaptionSectionShadow => "SHADOW",
        Key::InspectorCaptionSectionTransform => "TRANSFORM",
        Key::InspectorCaptionNote => {
            "Corrections apply wherever this clip is used. Delete removes these words from the captions."
        }
        Key::InspectorCaptionFont => "Font",
        Key::InspectorCaptionFontSystem => "System",
        Key::InspectorCaptionWeight => "Weight",
        Key::InspectorCaptionTracking => "Tracking",
        Key::InspectorCaptionAlign => "Align",
        Key::InspectorCaptionLeft => "Left",
        Key::InspectorCaptionCenter => "Center",
        Key::InspectorCaptionRight => "Right",
        Key::InspectorCaptionWords => "Words",
        Key::InspectorCaptionWordsTogether => "Together",
        Key::InspectorCaptionWordsAsSaid => "As said",
        Key::InspectorCaptionWordsHelp => "Show each caption whole, or each word as it's said",
        Key::InspectorCaptionText => "Text",
        Key::InspectorCaptionHighlight => "Word highlight",
        Key::InspectorCaptionColor => "Color",
        Key::InspectorCaptionBlur => "Blur",
        Key::InspectorCaptionDistance => "Distance",
        Key::InspectorCaptionAngle => "Angle",
        Key::InspectorCaptionAngleHelp => "Which way the shadow falls: 0° up, 90° right, 180° down",
        Key::InspectorCaptionAxisX => "X",
        Key::InspectorCaptionAxisY => "Y",
        Key::StatusCaptionEditFailed => "Caption edit failed: {}",
        Key::StatusCaptionColorInvalid => "Invalid colour {}: use #RRGGBB or #RRGGBBAA",
        Key::SettingsDocAppMediaLayout => {
            "How the Media panel shows its items: thumbnails (the default) or list."
        }
        Key::MenuEditCaption => "Edit Caption",
        Key::MenuDeleteCaption => "Delete Caption",
        Key::MenuDeleteCaptions => "Delete Captions",
        Key::MenuRemoveCaptionsFromClip => "Remove Captions from Clip",
        Key::InspectorCaptionSearchFonts => "Search fonts",
        Key::InspectorCaptionNoFontsMatch => "No fonts match",
    }
}
