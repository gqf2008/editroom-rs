//! Japanese translations: one exhaustive `match` over every [`Key`].

use super::key::Key;

pub(super) fn tr(key: Key) -> &'static str {
    match key {
        Key::CommonCancel => "キャンセル",
        Key::CommonClose => "閉じる",
        Key::CommonSave => "保存",
        Key::CommonApply => "適用",
        Key::CommonClear => "クリア",
        Key::CommonReset => "リセット",
        Key::CommonRemove => "削除",
        Key::CommonReplace => "置き換え",
        Key::CommonDiscard => "破棄",
        Key::CommonStart => "開始",
        Key::CommonOk => "OK",
        Key::CommonOn => "オン",
        Key::CommonOff => "オフ",
        Key::CommonCheck => "確認",
        Key::CommonPlan => "プラン",
        Key::TitleSearch => "検索",
        Key::TitleMcp => "MCP",
        Key::TitleMcpServer => "MCP サーバー",
        Key::TitleSettings => "設定",
        Key::TitleMagic => "マジック",
        Key::TitleExport => "書き出し",
        Key::TitleQuit => "editroom-rs を終了",
        Key::LibraryMedia => "メディア",
        Key::LibrarySearch => "検索",
        Key::LibraryRelink => "再リンク…",
        Key::LibraryOffline => "オフライン",
        Key::LibraryOfflineNamed => "オフライン：{}",
        Key::LibraryEmpty => "インポートしたメディアが\nここに表示されます",
        Key::PreviewDrop => "動画・音声・画像をどこかにドロップ",
        Key::PreviewImportHint => {
            "または ⌘I でインポート  ·  MP4, MOV, MKV, WebM, WAV, MP3, JPG, PNG"
        }
        Key::PreviewFit => "フィット",
        Key::TimelineSplit => "分割",
        Key::TimelineDelete => "削除",
        Key::TimelineStrip => "ストリップ",
        Key::TimelineSnap => "スナップ",
        Key::TimelineSticky => "スティッキー",
        Key::TimelineSkim => "スキム",
        Key::TimelineAudio => "オーディオ",
        Key::TimelineAddVideo => "動画",
        Key::TimelineAddAudio => "音声",
        Key::TimelineEmptyHint => "メディアをここにドラッグするか、ライブラリでダブルクリック",
        Key::TimelineBadgeFreeze => " · フリーズ",
        Key::TimelineBadgeRev => " · 逆再生",
        Key::TimelineBadgeRamp => " · ランプ",
        Key::InspectorSectionVideoFade => "ビデオフェード",
        Key::InspectorSectionAudioFade => "オーディオフェード",
        Key::InspectorSectionGrade => "カラーグレーディング",
        Key::InspectorSectionTransition => "トランジション",
        Key::InspectorSectionSpeed => "スピード",
        Key::InspectorSectionText => "テキスト",
        Key::InspectorSectionGeometry => "ジオメトリ",
        Key::InspectorSectionAudio => "オーディオ",
        Key::InspectorFadeIn => "フェードイン",
        Key::InspectorFadeOut => "フェードアウト",
        Key::InspectorLook => "ルック",
        Key::InspectorNone => "なし",
        Key::InspectorExposure => "露出",
        Key::InspectorContrast => "コントラスト",
        Key::InspectorSaturate => "彩度",
        Key::InspectorTemp => "色温度",
        Key::InspectorTint => "色合い",
        Key::InspectorShadows => "シャドウ",
        Key::InspectorMidtones => "ミッドトーン",
        Key::InspectorHighlights => "ハイライト",
        Key::InspectorLookAmount => "ルック量",
        Key::InspectorLutPlaceholder => "LUT パス（.cube）",
        Key::InspectorLutError => "LUT エラー：{}",
        Key::InspectorLutLoaded => "LUT を読み込みました：{}",
        Key::InspectorGradeOn => "グレーディング ON",
        Key::InspectorGradeOff => "グレーディング OFF",
        Key::InspectorCopyGrade => "グレーディングをコピー",
        Key::InspectorPasteGrade => "グレーディングを貼り付け",
        Key::InspectorSelectClip => "グレーディングする動画または画像クリップを選択",
        Key::InspectorNothingSelected => "何も選択されていません",
        Key::InspectorSequence => "シーケンス",
        Key::InspectorDuration => "長さ",
        Key::InspectorDirection => "方向",
        Key::InspectorSoftness => "やわらかさ",
        Key::InspectorSpeed => "スピード",
        Key::InspectorStart => "開始",
        Key::InspectorEnd => "終点",
        Key::InspectorSize => "サイズ",
        Key::InspectorTrack => "トラッキング",
        Key::InspectorPosX => "位置 X",
        Key::InspectorPosY => "位置 Y",
        Key::InspectorScale => "スケール",
        Key::InspectorRotate => "回転",
        Key::InspectorOpacity => "不透明度",
        Key::InspectorGain => "ゲイン",
        Key::InspectorBlend => "ブレンド",
        Key::InspectorKind => "種類",
        Key::InspectorAddDissolve => "ディゾルブを追加",
        Key::InspectorAddSpeedRamp => "スピードランプを追加",
        Key::InspectorRegular => "標準",
        Key::InspectorBold => "太字",
        Key::InspectorOutline => "アウトライン",
        Key::InspectorShadow => "シャドウ",
        Key::InspectorUnmute => "ミュート解除",
        Key::InspectorMute => "ミュート",
        Key::InspectorUnsolo => "ソロ解除",
        Key::InspectorSolo => "ソロ",
        Key::InspectorUnlock => "ロック解除",
        Key::InspectorLock => "ロック",
        Key::InspectorPreset => "プリセット",
        Key::InspectorOff => "オフ",
        Key::InspectorCustomEq => "カスタム（{:+.0}/{:.0}/{:.0}）",
        Key::InspectorSpeedRamp => "スピードランプ {:.2}× → {:.2}×（素材 {:.2}s–{:.2}s）",
        Key::InspectorPeakRms => "ピーク {:.1} dB · RMS {:.1} dB",
        Key::InspectorMeterSource => {
            "メーターのソース：キャッシュされた波形ピーク（RMS エンベロープ + ピーク、dBFS）。波形のデコード後にレベルが更新されます"
        }
        Key::InspectorNoWaveform => {
            "波形がまだありません（レベルメーターにはキャッシュされた波形が必要です）"
        }
        Key::InspectorDipToBlack => "ディップ・トゥ・ブラック",
        Key::InspectorWipe => "ワイプ",
        Key::InspectorDissolve => "ディゾルブ",
        Key::InspectorDirLtr => "左 → 右",
        Key::InspectorDirRtl => "右 → 左",
        Key::InspectorDirTtb => "上 → 下",
        Key::InspectorDirBtt => "下 → 上",
        Key::InspectorCurveLinear => "リニア",
        Key::InspectorCurveEaseIn => "指数",
        Key::InspectorCurveEaseOut => "対数",
        Key::InspectorCurveSmooth => "S カーブ",
        Key::InspectorLookWarmFilm => "ウォームフィルム",
        Key::InspectorLookGoldenHour => "ゴールデンアワー",
        Key::InspectorLookFilmPrint => "フィルムプリント",
        Key::InspectorLookTealOrange => "ティール＆オレンジ",
        Key::InspectorLookPastel => "パステル",
        Key::InspectorLookBleachBypass => "ブリーチバイパス",
        Key::InspectorLookMono => "モノクロ",
        Key::InspectorLookCoolNight => "クールナイト",
        Key::ExportFormat => "フォーマット",
        Key::ExportResolution => "解像度",
        Key::ExportHeight => "高さ",
        Key::ExportCropCentreX => "クロップ中心 X",
        Key::ExportCropCentreY => "クロップ中心 Y",
        Key::ExportQuality => "品質",
        Key::ExportLoudness => "ラウドネス",
        Key::ExportTruePeak => "トゥルーピーク",
        Key::ExportShapeVertical => "縦型 9:16",
        Key::ExportShapeSquare => "正方形 1:1",
        Key::ExportShapeCustom => "カスタム {}×{}",
        Key::ExportShapeOriginal => "オリジナル",
        Key::ExportHeightSource => "ソース",
        Key::ExportQualityHigh => "高画質",
        Key::ExportQualityWeb => "Web（小サイズ）",
        Key::ExportLoudnessAsMixed => "ミックスのまま",
        Key::ExportPeakDefault => "フォーマット既定",
        Key::ExportRangeInOut => "範囲：イン→アウト",
        Key::ExportRangeWhole => "範囲：全体",
        Key::ExportAudioOn => "音声：オン",
        Key::ExportAudioOff => "音声：オフ",
        Key::ExportComposedNote => {
            "合成書き出し：グレーディング/LUT、トランジション、テキスト、オーバーレイ、フリーズ/スピード、ラウドネス正規化 + トゥルーピークリミッター、リフレーム。Web 品質は低ビットレートで再エンコード、WebM は VP9/Opus を使用します。"
        }
        Key::ExportOutputCrop => {
            "出力 {}×{} · クロップ中心 X {:.2} · Y {:.2} — 明るい枠をドラッグして残す範囲を選択"
        }
        Key::ExportOutputNocrop => {
            "出力 {}×{} はシーケンスの形状を維持します：クロップするには別の解像度を選択してください"
        }
        Key::ExportExporting => "{} に書き出し中 … {:.0}%",
        Key::ExportFailed => "失敗：{}",
        Key::ExportEnterPath => "出力パスを入力（既定：プロジェクトと同じ場所、または ~/Movies）",
        Key::ExportNoFrame => "この再生位置にフレームがありません",
        Key::ExportFormatWav => "WAV オーディオ",
        Key::ExportFormatFcpxml => "FCPXML タイムライン",
        Key::ExportWavSummary => "48 kHz · 24-bit",
        Key::ExportXmlNote => {
            "Final Cut Pro と DaVinci Resolve 用。ディスク上の元のメディアファイルをレンダリングせずに参照します。"
        }
        Key::ExportXmlSummaryTitle => "FCPXML 1.10 タイムライン",
        Key::ExportXmlSummaryVideo => "ビデオトラック {} · クリップ {}",
        Key::ExportXmlSummaryAudio => "オーディオトラック {} · クリップ {}",
        Key::ExportXmlSummaryEdits => "カット、変形、速度、ディゾルブ、音声レベル",
        Key::ExportXmlSummaryEditsMarkers => {
            "カット、変形、速度、ディゾルブ、音声レベル、マーカー {} 個"
        }
        Key::ExportXmlSummaryNote => {
            "Editroom 固有のエフェクト（カラーグレーディング、ボイス分離、イコライザー、スピードランプ）は XML では引き継がれません。"
        }
        Key::ExportXmlVersion => "FCPXML 1.10",
        Key::ExportXmlClips => "クリップ {}",
        Key::ExportNoAudio => "タイムラインにオーディオがありません。",
        Key::ExportNothingOnTimeline => "タイムラインに何もありません。",
        Key::DialogOpenTitle => "プロジェクトを開く",
        Key::DialogOpenHint => {
            ".room または .cutplay ファイルのパス——相対パスは開いているプロジェクトファイルのフォルダ、新規プロジェクトではホームフォルダから解決します（Enter で開く、Esc でキャンセル）"
        }
        Key::DialogSaveAsTitle => "プロジェクトを別名で保存",
        Key::DialogSaveAsHint => {
            ".room プロジェクトの保存先パス——相対パスはプロジェクトファイルのあるフォルダー（新規プロジェクトはホームフォルダー）から解決（Enter で保存、Esc でキャンセル）"
        }
        Key::DialogImportTitle => "メディアをインポート",
        Key::DialogImportHint => {
            "メディアまたはフォルダのパス（';' 区切り）（Enter でインポート、Esc でキャンセル）"
        }
        Key::DialogRelinkTitle => "見つからないメディアを再リンク",
        Key::DialogRelinkHint => {
            "再リンクするメディアファイルのパス（Enter で再リンク、Esc でキャンセル）"
        }
        Key::DialogLocateFolderTitle => "フォルダを特定",
        Key::DialogLocateFolderHint => "フォルダの現在のパス（Enter で特定、Esc でキャンセル）",
        Key::DialogOverwriteTitle => "既存のファイルを置き換えますか？",
        Key::DialogOverwriteBody => "{} は既に存在します。置き換えますか？",
        Key::DialogUnsavedTitle => "未保存の変更",
        Key::DialogUnsavedBody => "{} に未保存の変更があります。{}前に保存しますか？",
        Key::DialogUnsavedActionNew => "新しいプロジェクトを開始する",
        Key::DialogUnsavedActionOpen => "{} を開く",
        Key::DialogUnsavedActionCloseTab => "このプロジェクトを閉じる",
        Key::DialogUnsavedActionCloseWindow => "ウィンドウを閉じる",
        Key::DialogUnsavedActionQuit => "editroom-rs を終了する",
        Key::DialogUnsavedThisProject => "このプロジェクト",
        Key::SearchTitle => "検索とトランスクリプト",
        Key::SearchQueryLabel => "クエリ（メディアの検索ボックスに入力）",
        Key::SearchPlaceholder => "メディアを検索…",
        Key::SearchStatus => "検索：{} · タグ検索：{} · トランスクリプト検索：{} · {}",
        Key::SearchModeDegraded => "縮退",
        Key::SearchModeFull => "完全",
        Key::SearchTranscription => "トランスクリプト：{}",
        Key::SearchTagging => "タグ付け：{}",
        Key::SearchRunningOne => {
            "分析中：{} / {} 個の素材が完了（トランスクリプトとタグ付けをバックグラウンドで実行）"
        }
        Key::SearchRunningOther => {
            "分析中：{} / {} 個の素材が完了（トランスクリプトとタグ付けをバックグラウンドで実行）"
        }
        Key::SearchCompleteOne => "分析完了：{} / {} 個の素材を分析しました",
        Key::SearchCompleteOther => "分析完了：{} / {} 個の素材を分析しました",
        Key::SearchNote => "分析メモ：{}",
        Key::SearchNoMatches => "一致するものはありません。",
        Key::SearchExplainer => {
            "メディアパネルの検索ボックスに入力してください。名前、メタデータ、コンテンツタグ、トランスクリプトが検索されます。タグにはローカルタガー（設定ファイルの analysis.taggerCmd または analysis.taggerUrl）、トランスクリプトには whisper 互換の CLI（analysis.whisperBin/model）が必要です。ない場合は検索が縮退し、上に理由が表示されます。"
        }
        Key::SearchSources => "ソース：{} · スコア {:.2}{}",
        Key::MagicPromptLabel => "プロンプト",
        Key::MagicPromptPlaceholder => "変更内容を入力（例：4 秒にトリム、タイトルを追加、詰める）",
        Key::MagicConfirmApply => "適用を確認",
        Key::MagicProvider => "プロバイダー：{}",
        Key::MagicLocalDefault => "ローカルルール（既定）",
        Key::MagicProvidersLabel => "プロバイダー",
        Key::MagicSettingsLine => "設定（ホットリロード）：remoteEnabled={} · allowInsecureHttp={}",
        Key::MagicBaseModelLine => "baseUrl={} · model={} — 設定パネルで編集",
        Key::MagicOfficialDefaults => "（公式の既定値）",
        Key::MagicProviderDefault => "（プロバイダーの既定値）",
        Key::MagicRemote => "リモート",
        Key::MagicLocalRules => "ローカルルール",
        Key::MagicReady => "準備完了",
        Key::MagicOff => "オフ",
        Key::MagicKeyEnvOnly => " · キー：環境変数のみ",
        Key::MagicProviderHeader => "{} {} [{}] {}",
        Key::MagicChecking => "{} を確認中…",
        Key::MagicCheckResult => "確認 {}：{} — {}",
        Key::MagicOk => "OK",
        Key::MagicError => "エラー",
        Key::MagicPrivacy => {
            "プライバシー：ローカルルールのプランナーは決定的かつオフラインです。リモートの OpenAI 互換 / Anthropic プロバイダーは、設定ファイルで magic.remoteEnabled をオンにし、環境変数にキー（OPENAI_API_KEY / ANTHROPIC_API_KEY。ここには保存・表示されません）が設定されない限りオフのままです。確認は設定を検証し、ローカルエンドポイントの場合のみ TCP ポートをプローブします。有料サービスは一切呼び出しません。"
        }
        Key::MagicPreviewLabel => "プレビュー（確認して適用）",
        Key::MagicRecentPrompts => "最近のプロンプト",
        Key::MagicHistoryLine => "· {}",
        Key::MagicNeedsProject => "マジックには開いているプロジェクトが必要です",
        Key::MagicNothingToDo => {
            "ローカルプランナーはそのリクエストに対する操作を見つけられませんでした"
        }
        Key::MagicPlannedStepsOne => "{} 個のステップを計画しました",
        Key::MagicPlannedStepsOther => "{} 個のステップを計画しました",
        Key::MagicCheckLocalReady => "ローカルルール準備完了（オフライン、決定的）",
        Key::MagicCheckLocalReachable => "{}：ローカルエンドポイント {} に {:.0} ms で到達可能",
        Key::MagicCheckConnectError => "{} への接続エラー：{}",
        Key::MagicCheckRemoteValid => {
            "{}：{} の設定は有効です（リモートリクエストは自動送信されません）"
        }
        Key::MagicCheckOfficialValid => {
            "{}：設定は有効です（公式リモートエンドポイント、自動接続しません）"
        }
        Key::SettingsFileLabel => "設定ファイル（ホットリロード）",
        Key::SettingsFileLine => "ファイル：{}",
        Key::SettingsStatusLine => {
            "ステータス：{} · スタンプ {} · 由来：file = settings.json、default = 組み込み既定 · {} {}"
        }
        Key::SettingsKeyWordOne => "個のキー",
        Key::SettingsKeyWordOther => "個のキー",
        Key::SettingsError => "設定エラー：{}",
        Key::SettingsEmptyField => "（空 — クリックして編集）",
        Key::SettingsValueNotSet => "（未設定）",
        Key::SettingsOriginFile => "ファイル",
        Key::SettingsOriginDefault => "既定",
        Key::SettingsStatusMissing => "ファイルなし（既定値を使用）",
        Key::SettingsStatusLoaded => "読み込み済み",
        Key::SettingsStatusCorrupt => "破損（既定値を使用、ファイルは未変更）",
        Key::SettingsStatusUnreadable => "読み取り不可",
        Key::SettingsAreaMagic => "マジック",
        Key::SettingsAreaMcp => "MCP",
        Key::SettingsAreaAnalysis => "分析",
        Key::SettingsAreaApp => "アプリ",
        Key::SettingsAreaOther => "その他",
        Key::SettingsAreaExport => "書き出し",
        Key::SettingsCredentialsLabel => {
            "認証情報（環境変数 — 存在のみ確認、表示・保存はしません）"
        }
        Key::SettingsCredProvided => "環境変数で提供（値は非表示）",
        Key::SettingsCredNotSet => "環境変数に未設定",
        Key::SettingsPrivacyLabel => "プライバシー",
        Key::SettingsPrivacyText => {
            "上記の各スイッチは使用のたびに設定ファイルから読み込まれます（ホットリロード）。アプリ外でファイルを編集すると再起動なしで反映されます。認証情報（API キー）は環境変数にのみ保持され、ここに書き込んだり表示したりしません。テレメトリーはありません。"
        }
        Key::SettingsDocMagicRemoteEnabled => {
            "互換プロバイダーのリモートエンドポイントへのアクセスを許可します（オフ：ローカルエンドポイントのみ）。"
        }
        Key::SettingsDocMagicAllowInsecureHttp => {
            "ループバック以外のホストへ平文 http:// でキーを送信することを許可します。"
        }
        Key::SettingsDocMagicBaseUrl => {
            "互換プロバイダーのルート URL。空なら各プロバイダーの公式エンドポイント。"
        }
        Key::SettingsDocMagicModel => {
            "両方の互換プロバイダーに要求するモデル。空なら各プロバイダーの既定。"
        }
        Key::SettingsDocMagicTimeoutSeconds => {
            "1 回のプロバイダーリクエストの合計制限時間（秒、1..=600）。"
        }
        Key::SettingsDocMagicHistoryEnabled => {
            "マジックに送信したプロンプトをプロンプト履歴ファイルに記録します。"
        }
        Key::SettingsDocMcpAllowDownload => {
            "MCP サーバーがインターネットからメディアをダウンロードすることを許可します（download_media）。"
        }
        Key::SettingsDocMcpPort => "MCP サーバーが待ち受ける TCP ポート。",
        Key::SettingsDocAnalysisWhisperEnabled => {
            "トランスクリプトにローカルの whisper 互換コマンドラインを使用します。"
        }
        Key::SettingsDocAnalysisWhisperBin => {
            "whisper 互換プログラム。空なら PATH で最初に見つかったもの。"
        }
        Key::SettingsDocAnalysisWhisperModel => {
            "読み込む whisper モデル。空ならプログラム自身の既定。"
        }
        Key::SettingsDocAnalysisWhisperArgs => {
            "whisper コマンドラインの追加引数（空白区切り）。プレースホルダーを含む場合は完全なテンプレートになります。"
        }
        Key::SettingsDocAnalysisTaggerCmd => "ローカルタガープログラム。空なら未設定。",
        Key::SettingsDocAnalysisTaggerArgs => {
            "タガープログラムの追加引数（空白区切り）。プレースホルダーを含む場合は完全なテンプレートになります。"
        }
        Key::SettingsDocAnalysisTaggerUrl => {
            "ローカル HTTP タガーエンドポイント。タガープログラムが未設定のときに使用します。"
        }
        Key::SettingsDocAnalysisTaggerEnabled => {
            "コンテンツタグにローカルタガーを使用します。オフの場合検索はタグなしになります。"
        }
        Key::SettingsDocAnalysisWhisperFlavor => {
            "whisper プログラムの CLI ファミリー上書き：whisper-cpp、ctranslate2、openai。空なら --help から判定。"
        }
        Key::SettingsDocAnalysisWhisperLanguage => {
            "トランスクリプトの既定言語コード。空なら自動検出。"
        }
        Key::SettingsDocAnalysisWhisperTimeoutSecs => {
            "whisper コマンドライン 1 回あたりのタイムアウト（秒）。"
        }
        Key::SettingsDocAnalysisCacheDir => {
            "トランスクリプトとタグのキャッシュ先。空ならプラットフォームのキャッシュディレクトリ。"
        }
        Key::SettingsDocAppTheme => {
            "テーマ：dark（既定、オリジナル同様）、system（OS に追従）、light、grey、amber。"
        }
        Key::SettingsDocAppAudioScrubbing => "再生ヘッドをドラッグ中に音が聞こえます。",
        Key::SettingsDocAppFilmstrips => "動画クリップにフィルムストリップを表示します。",
        Key::SettingsDocAppSnapping => {
            "ドラッグした端を再生ヘッド、マーカー、クリップの端にスナップします。"
        }
        Key::SettingsDocAppSkimming => {
            "タイムラインにカーソルを合わせるとフレームをプレビューします。"
        }
        Key::SettingsDocAppPlayFromSkimmer => {
            "スキミング中にスペースキーを押すとスキマー位置から再生します。オフの場合は再生ヘッドから再生します。"
        }
        Key::SettingsDocAppLanguage => {
            "インターフェース言語：system（OS に追従）、en、zh-Hans、zh-Hant、ja。"
        }
        Key::SettingsDocExportFcpxmlEnabled => {
            "書き出しパネルのフォーマットメニューに FCPXML タイムラインを表示します。"
        }
        Key::McpStartLabel => "ローカル MCP サーバーを起動",
        Key::McpEndpoint => {
            "エンドポイント：http://127.0.0.1:47920/mcp · Host/Origin を検証（ループバックのみ）· 56 ツール（読み取り/編集/トリム/グレーディング/トランジション/書き出し/元に戻す/保存）。アプリ自体はソケットを開きません。ターミナルからサーバーを起動し、MCP クライアントをそこに向けてください。"
        }
        Key::StatusSettingOn => "{}：オン",
        Key::StatusSettingOff => "{}：オフ",
        Key::StatusSettingError => "設定 {}：{}",
        Key::StatusSettingSaved => "設定 {} を保存しました",
        Key::StatusSettingReset => "設定 {} を既定値にリセットしました",
        Key::StatusSettingEqual => "設定 {} = {}",
        Key::StatusMagicPlanReady => "マジックプランの準備ができました — 手順を確認してください",
        Key::StatusMagicPlanReadyShort => "マジックプランの準備ができました",
        Key::StatusMagicCancelled => "マジックプランをキャンセルしました",
        Key::StatusMagicError => "マジック：{}",
        Key::StatusMagicProviderError => "マジック {}：{}",
        Key::StatusExportCancelling => "書き出しをキャンセル中…",
        Key::StatusExportStartFailed => "書き出しを開始できませんでした：{}",
        Key::StatusGiveOutputPath => "先に出力パスを入力してください",
        Key::StatusOpenCancelled => "開くのをキャンセル：パスが未入力",
        Key::StatusSaveCancelled => "保存をキャンセル：パスが未入力",
        Key::StatusSaving => "{} を保存中…",
        Key::StatusSaveFailed => "保存に失敗しました：{}",
        Key::StatusImportCancelled => "インポートをキャンセル：パスが未入力",
        Key::StatusImporting => "インポート中…",
        Key::StatusImportFailed => "インポートに失敗しました：{}",
        Key::StatusRelinkCancelledItem => "再リンクをキャンセル：ライブラリ項目がありません",
        Key::StatusRelinkCancelledPath => "再リンクをキャンセル：パスが未入力",
        Key::StatusRelinked => "{} に再リンクしました",
        Key::StatusRelinkFailed => "再リンクに失敗しました：{}",
        Key::StatusLocateFolderCancelled => "フォルダの特定をキャンセル：パスが未入力",
        Key::StatusFolderLocated => "フォルダを {} に特定しました",
        Key::StatusLocateFolderFailed => "フォルダの特定に失敗しました：{}",
        Key::StatusFolderReloaded => "フォルダをディスクから再読み込みしました",
        Key::StatusReloadFolderFailed => "フォルダの再読み込みに失敗しました：{}",
        Key::StatusRelocatingFolder => "フォルダを再配置しています…",
        Key::StatusReloadingFolder => "フォルダをディスクから再読み込みしています…",
        Key::StatusFolderReloadedWarnings => {
            "フォルダをディスクから再読み込みしました（警告あり）：{}"
        }
        Key::StatusFolderLocatedWarnings => "フォルダを {} に特定しました（警告：{}）",
        Key::StatusFolderSyncedWarnings => "フォルダ同期の警告：{}",
        Key::StatusOpening => "{} を開いています…",
        Key::StatusOpenFailed => "開くのに失敗しました：{}",
        Key::StatusMarkerDeleted => "マーカーを削除しました",
        Key::StatusDeleteMarkerFailed => "マーカーの削除に失敗しました：{}",
        Key::StatusSplitFailed => "分割に失敗しました：{}",
        Key::StatusMoved => "クリップを {:+.2}s 移動しました",
        Key::StatusMoveFailed => "移動に失敗しました：{}",
        Key::StatusMoveCancelled => "移動をキャンセル（変更なし）",
        Key::StatusStickyTrim => "スティッキートリム {:+.2}s",
        Key::StatusStickyTrimFailed => "スティッキートリムに失敗しました：{}",
        Key::StatusTrimFailed => "トリムに失敗しました：{}",
        Key::StatusTrackFailed => "トラックの更新に失敗しました：{}",
        Key::StatusTrackGainFailed => "トラックゲインの設定に失敗しました：{}",
        Key::StatusFadeFailed => "フェードの設定に失敗しました：{}",
        Key::StatusGainFailed => "ゲインの設定に失敗しました：{}",
        Key::StatusTrimmedTo => "{:.2}s にトリムしました",
        Key::StatusNoProjectTimeline => {
            "タイムラインを編集するにはプロジェクトを開くか新規作成してください（⌘N 新規、⌘O 開く）"
        }
        Key::StatusMarkerSelected => "マーカー「{}」を選択：⌫ で削除",
        Key::MarkerPanelTitle => "マーカー",
        Key::MarkerNamePlaceholder => "名前",
        Key::MarkerDelete => "マーカーを削除",
        Key::StatusFullscreenNeedsWindow => "フルスクリーンビューアにはウィンドウが必要です",
        Key::StatusStickyOn => {
            "スティッキーエッジ オン：R を押しながらクリップの端をドラッグ（ツールバー参照）すると隣接クリップも動きます"
        }
        Key::StatusStickyOff => "スティッキーエッジ オフ",
        Key::StatusRevealed => "メディアで表示しました",
        Key::StatusLibraryItemMissing => "クリップのライブラリ項目が見つかりません",
        Key::StatusLastTab => {
            "これが最後のタブです — ウィンドウを閉じるか終了してください（⌘N で新しいタブ）"
        }
        Key::StatusClosedTabOne => "タブ {} を閉じました。{} 個のタブが開いています",
        Key::StatusClosedTabOther => "タブ {} を閉じました。{} 個のタブが開いています",
        Key::StatusCommandUnavailable => "{} は現在利用できません",
        Key::StatusOnlyOneTab => "{}：タブは 1 つだけ開いています",
        Key::StatusTabOf => "タブ {} / {}",
        Key::StatusNewProjectOne => {
            "タブ {} に新しいプロジェクトを作成しました（{} 個のタブが開いています）"
        }
        Key::StatusNewProjectOther => {
            "タブ {} に新しいプロジェクトを作成しました（{} 個のタブが開いています）"
        }
        Key::StatusNoMediaInDrop => "ドロップされたファイルにサポートされたメディアがありません",
        Key::MenuApp => "editroom-rs",
        Key::MenuFile => "ファイル",
        Key::MenuEdit => "編集",
        Key::MenuClip => "クリップ",
        Key::MenuMarker => "マーカー",
        Key::MenuView => "表示",
        Key::CommandNew => "新規",
        Key::CommandOpen => "開く…",
        Key::CommandSave => "保存",
        Key::CommandSaveAs => "別名で保存…",
        Key::CommandImportMedia => "メディアをインポート…",
        Key::CommandExport => "書き出し…",
        Key::CommandCloseTab => "閉じる",
        Key::TabClose => "タブを閉じる",
        Key::TabCloseOthers => "他のタブを閉じる",
        Key::TabMoreTabsOne => "他に {} 個のタブ",
        Key::TabMoreTabsOther => "他に {} 個のタブ",
        Key::TooltipHide => "隠す",
        Key::TooltipShow => "表示",
        Key::TooltipUnlock => "ロック解除",
        Key::TooltipViewerZoom => "表示倍率",
        Key::CommandPreviousTab => "前のタブを表示",
        Key::CommandNextTab => "次のタブを表示",
        Key::CommandUndo => "元に戻す",
        Key::CommandRedo => "やり直す",
        Key::CommandPlayPause => "再生 / 一時停止",
        Key::CommandStepBack => "1 フレーム戻る",
        Key::CommandStepForward => "1 フレーム進む",
        Key::CommandPreviousEdit => "前の編集点",
        Key::CommandNextEdit => "次の編集点",
        Key::CommandGoToStart => "先頭へ",
        Key::CommandGoToEnd => "末尾へ",
        Key::CommandLoop => "ループ再生",
        Key::CommandFullScreenViewer => "フルスクリーンビューア",
        Key::CommandSelectTool => "選択ツール",
        Key::CommandCutTool => "カットツール",
        Key::CommandThumbnails => "フィルムストリップ",
        Key::CommandSnapping => "スナップ",
        Key::CommandSticky => "スティッキーエッジ",
        Key::CommandSkimming => "スキミング",
        Key::CommandAudioScrubbing => "オーディオスクラブ",
        Key::CommandSplit => "再生位置で分割",
        Key::CommandAddDissolve => "ディゾルブを追加",
        Key::CommandEvenOutLevels => "音声レベルを均一化",
        Key::CommandCutToBeat => "ビートでカット",
        Key::CommandDetachAudio => "音声を分離",
        Key::CommandDuplicate => "複製",
        Key::CommandFreezeFrame => "フリーズフレーム",
        Key::CommandReverse => "逆再生",
        Key::CommandCopyProperties => "プロパティをコピー",
        Key::CommandPasteProperties => "プロパティを貼り付け",
        Key::CommandCopyGrade => "グレーディングをコピー",
        Key::CommandPasteGrade => "グレーディングを貼り付け",
        Key::CommandMatchSequence => "シーケンスをクリップに合わせる",
        Key::CommandRevealInMedia => "メディアで表示",
        Key::CommandDelete => "削除",
        Key::CommandRippleDelete => "リップル削除",
        Key::CommandRippleTrimStart => "リップルトリム開始を再生位置へ",
        Key::CommandRippleTrimEnd => "リップルトリム終了を再生位置へ",
        Key::CommandCloseAllGaps => "すべての隙間を閉じる",
        Key::CommandAddText => "テキストを追加",
        Key::CommandAddSolid => "ソリッドを追加",
        Key::CommandCaptionsAdd => "キャプションを追加",
        Key::CommandCaptionsRemove => "キャプションを削除",
        Key::CommandAddVideoTrack => "動画トラックを追加",
        Key::CommandAddAudioTrack => "音声トラックを追加",
        Key::CommandAddMarker => "マーカーを追加",
        Key::CommandClearMarkers => "すべてのマーカーを消去",
        Key::CommandSetIn => "インを設定",
        Key::CommandSetOut => "アウトを設定",
        Key::CommandClearInOut => "イン・アウトを解除",
        Key::CommandZoomIn => "ズームイン",
        Key::CommandZoomOut => "ズームアウト",
        Key::CommandZoomToFit => "全体を表示",
        Key::ProjectUntitled => "名称未設定",
        Key::SearchBoolYes => "はい",
        Key::SearchBoolNo => "いいえ",
        Key::MagicLineLabelMusic => "音楽",
        Key::MagicLineLabelTitle => "タイトル",
        Key::MagicLineLabelPlace => "配置",
        Key::MagicLineLabelTrim => "トリム",
        Key::MagicLineLabelMove => "移動",
        Key::MagicLineLabelCut => "✂ カット",
        Key::MagicLineLabelDelete => "削除",
        Key::MagicLineLabelGainDb => "{} dB",
        Key::MagicLineLabelFadeIn => "フェードイン",
        Key::MagicLineLabelFadeOut => "フェードアウト",
        Key::MagicLineLabelSpeed => "速度 ×{}",
        Key::MagicLineLabelSpeedRamp => "スピードランプ",
        Key::MagicLineLabelNoSpeedRamp => "スピードランプなし",
        Key::MagicLineLabelFrame => "フレームサイズ",
        Key::MagicLineLabelFreeze => "フリーズ",
        Key::MagicLineLabelUnfreeze => "フリーズ解除",
        Key::MagicLineLabelMute => "ミュート",
        Key::MagicLineLabelUnmute => "ミュート解除",
        Key::MagicLineLabelLoudness => "ラウドネス",
        Key::MagicLineLabelMarker => "マーカー",
        Key::MagicLineLabelZoom => "ズーム",
        Key::MagicLineLabelZoomOff => "ズーム解除",
        Key::MagicLineLabelInOut => "イン/アウト",
        Key::MagicLineLabelAddVideoTrack => "ビデオトラックを追加",
        Key::MagicLineLabelAddAudioTrack => "オーディオトラックを追加",
        Key::MagicLinePlaceOne => "{} 個のクリップを配置：{}",
        Key::MagicLinePlaceOther => "{} 個のクリップを配置：{}",
        Key::MagicLinePlacedClip => "{} {} を {} に、{} から {} の長さで配置",
        Key::MagicLineKindVideo => "ビデオ",
        Key::MagicLineKindAudio => "オーディオ",
        Key::MagicLineKindImage => "画像",
        Key::MagicLineKindSolid => "単色",
        Key::MagicLineKindText => "テキスト",
        Key::MagicLineNameTitle => "タイトル",
        Key::MagicLineNameClip => "クリップ",
        Key::MagicLineNameText => "テキスト",
        Key::MagicLineNameSolid => "単色",
        Key::MagicLineNoClips => "クリップなし",
        Key::MagicLineTrackFallback => "トラック {}",
        Key::MagicLineTrimHead => "{} の先頭を {} にトリム",
        Key::MagicLineTrimTail => "{} の末尾を {} にトリム",
        Key::MagicLineMove => "{} を {} から {} へ移動",
        Key::MagicLineMoveTrackChangeOne => "（{} 個のトラック変更）",
        Key::MagicLineMoveTrackChangeOther => "（{} 個のトラック変更）",
        Key::MagicLineBlade => "{} を {} でカット",
        Key::MagicLineDelete => "{} を削除（{}）",
        Key::MagicLineRipple => "リップル",
        Key::MagicLineLeaveGap => "間隔を残す",
        Key::MagicLineType => "「{}」をタイトル {} に入力",
        Key::MagicLineGain => "{} のゲインを {:.1} dB に設定",
        Key::MagicLineFadeIn => "{} を {} でフェードイン",
        Key::MagicLineFadeOut => "{} を {} でフェードアウト",
        Key::MagicLineLookOff => "{} のルックを外す",
        Key::MagicLineLookSet => "{} に {} ルックを適用",
        Key::MagicLineGrade => "{} を {} に対して {:.2} に設定",
        Key::MagicLineGradeSaturation => "彩度",
        Key::MagicLineGradeTemperature => "色温度",
        Key::MagicLineTransition => "{}（{}）を {} に追加",
        Key::MagicLineSetSpeed => "{} の速度を ×{} に設定",
        Key::MagicLineSetSpeedRamp => "{} にスピードランプを設定",
        Key::MagicLineClearSpeedRamp => "{} のスピードランプを解除",
        Key::MagicLineSetFrame => "フレームサイズを {}×{} に設定",
        Key::MagicLineFreeze => "{} をフリーズ",
        Key::MagicLineUnfreeze => "{} のフリーズを解除",
        Key::MagicLineMute => "{} をミュート",
        Key::MagicLineUnmute => "{} のミュートを解除",
        Key::MagicLineLoudness => "ラウドネス目標を {:.1} LUFS、{:.1} dBTP に設定",
        Key::MagicLineAddMarker => "マーカー「{}」を {} に追加",
        Key::MagicLineZoom => "{} ×{}{}：{}",
        Key::MagicLineZoomModeIn => "ズームイン",
        Key::MagicLineZoomModeOut => "ズームアウト",
        Key::MagicLineZoomModeInOut => "ズームイン・アウト",
        Key::MagicLineZoomLinear => "（リニア）",
        Key::MagicLineZoomOff => "{} のズームを解除",
        Key::MagicLineInOutClear => "イン/アウト点をクリア",
        Key::MagicLineInOutSet => "イン/アウトを {} / {} に設定",
        Key::MagicLineNone => "なし",
        Key::MagicLineAddTrack => "{} トラック {} を追加",
        Key::MagicLineRelayoutOne => "{} グループを再レイアウト：{}",
        Key::MagicLineRelayoutOther => "{} グループを再レイアウト：{}",
        Key::MagicLineRelayoutItem => "{} → {}",
        Key::MagicProviderNoteLocal => {
            "オフラインのルールプランナー。データはこのマシンから出ません。決定的です"
        }
        Key::MagicProviderNoteOpenai => {
            "OpenAI 互換の /v1/chat/completions エンドポイント。ローカルエンドポイント（設定 magic.baseUrl）はリモートを有効にせず使用でき、EDITROOM_MAGIC_LOCAL_KEY のみを使います。リモートには設定スイッチ magic.remoteEnabled と OPENAI_API_KEY が必要です。https://（rustls）またはローカル http://"
        }
        Key::MagicProviderNoteAnthropic => {
            "Anthropic 互換の /v1/messages エンドポイント。ローカルエンドポイント（設定 magic.baseUrl）はリモートを有効にせず使用でき、EDITROOM_MAGIC_LOCAL_KEY のみを使います。リモートには設定スイッチ magic.remoteEnabled と ANTHROPIC_API_KEY が必要です。https://（rustls）またはローカル http://"
        }
        Key::MagicProviderNoteApple => {
            "macOS FoundationModels のプレースホルダー：Unsupported を報告（Apple 専用 API）"
        }
        Key::SearchTranscriptAvailable => {
            "{} が利用可能。キャッシュのトランスクリプトと新規の文字起こしが検索対象です"
        }
        Key::SearchTranscriptUnavailable => "whisper CLI は利用できません",
        Key::SearchTranscriptUnknown => "whisper CLI の状態は不明です",
        Key::SearchTaggerAvailable => {
            "{} が利用可能。キャッシュのコンテンツタグと新規のタグ付けが検索対象です"
        }
        Key::SearchTaggerUnavailable => "{} は利用できません",
        Key::SearchTaggerNotConfigured => "ローカルタガーはまだ設定されていません",
        Key::LibraryPhoto => "写真",
        Key::MenuAddToTimeline => "タイムラインに追加",
        Key::MenuMatchSequence => "シーケンスをクリップに合わせる",
        Key::MenuLocate => "見つける…",
        Key::MenuShowInFinder => "Finder で表示",
        Key::MenuReloadFromDisk => "ディスクから再読み込み",
        Key::MenuReloadFolder => "フォルダをディスクから再読み込み",
        Key::MenuDelete => "削除",
        Key::MenuOpenFolder => "開く",
        Key::MenuDeleteFolder => "フォルダを削除",
        Key::MenuViewAs => "表示形式",
        Key::LibraryLayoutThumbnails => "サムネイル",
        Key::LibraryLayoutList => "リスト",
        Key::MenuAddText => "テキストを追加",
        Key::MenuAddSolid => "単色を追加",
        Key::MenuImportMedia => "メディアをインポート…",
        Key::LibraryFolderItemOne => "{} 項目",
        Key::LibraryFolderItemOther => "{} 項目",
        Key::LibraryFolderMissing => "見つかりません",
        Key::LibraryFolderMissingNamed => "「{}」が見つかりません",
        Key::LibrarySearchFolder => "フォルダを検索",
        Key::LibraryNoMatch => "「{}」に一致するメディアはありません",
        Key::DialogDeleteAssetTitle => "「{}」を削除しますか？",
        Key::DialogDeleteFolderTitle => "フォルダ「{}」を削除しますか？",
        Key::DialogDeleteBodyOne => {
            "タイムライン上の {} 個のクリップがこれを使用しており、一緒に削除されます。ファイルはディスクに残り、元に戻すで復元できます。"
        }
        Key::DialogDeleteBodyOther => {
            "タイムライン上の {} 個のクリップがこれを使用しており、一緒に削除されます。ファイルはディスクに残り、元に戻すで復元できます。"
        }
        Key::MenuNameTrack => "トラックに名前を付ける…",
        Key::MenuRenameTrack => "トラック名を変更…",
        Key::MenuClearName => "名前をクリア",
        Key::MenuDuckUnder => "ダッキング",
        Key::MenuDuckNone => "なし",
        Key::MenuDuckDownDb => "{} dB 下げる",
        Key::MenuDeleteTrack => "トラックを削除",
        Key::TrackNamePlaceholder => "名前",
        Key::StatusReloaded => "ディスクから再読み込みしました",
        Key::StatusReloadFailed => "再読み込みに失敗しました：{}",
        Key::StatusRemoveFailed => "削除に失敗しました：{}",
        Key::StatusMatchSequenceFailed => "シーケンスの一致に失敗しました：{}",
        Key::StatusShowInFinderFailed => "Finder で表示できませんでした：{}",
        Key::StatusTrackRenameFailed => "トラック名の変更に失敗しました：{}",
        Key::StatusTrackDeleteFailed => "トラックの削除に失敗しました：{}",
        Key::StatusDuckFailed => "ダッキングの設定に失敗しました：{}",
        Key::TimelineCaptionLabel => "キャプション",
        Key::TimelineCaptionListening => "話している内容を聞き取り中…",
        Key::CaptionStatusListening => "キャプション付きクリップの音声を聞き取り中…",
        Key::CaptionStatusUnavailable => "キャプションを利用できません：{}",
        Key::CaptionStatusError => "文字起こしに失敗しました：{}",
        Key::CaptionStatusNoSpeech => "キャプション付きクリップに音声はありません",
        Key::CaptionNotesLabel => "文字起こしメモ",
        Key::MenuShowCaptions => "キャプションを表示",
        Key::MenuHideCaptions => "キャプションを隠す",
        Key::MenuDeleteCaptionTrack => "キャプショントラックを削除",
        Key::InspectorCaptionTitle => "キャプション",
        Key::InspectorCaptionTitleOne => "キャプション",
        Key::InspectorCaptionTitleMany => "{} 件のキャプション",
        Key::InspectorCaptionSectionCaption => "キャプション",
        Key::InspectorCaptionSectionStyle => "スタイル",
        Key::InspectorCaptionSectionShadow => "シャドウ",
        Key::InspectorCaptionSectionTransform => "トランスフォーム",
        Key::InspectorCaptionNote => {
            "修正はこのクリップが使われているすべての場所に適用されます。削除するとキャプションからこれらの単語が取り除かれます。"
        }
        Key::InspectorCaptionFont => "フォント",
        Key::InspectorCaptionFontSystem => "システム",
        Key::InspectorCaptionWeight => "ウェイト",
        Key::InspectorCaptionTracking => "トラッキング",
        Key::InspectorCaptionAlign => "配置",
        Key::InspectorCaptionLeft => "左",
        Key::InspectorCaptionCenter => "中央",
        Key::InspectorCaptionRight => "右",
        Key::InspectorCaptionWords => "単語",
        Key::InspectorCaptionWordsTogether => "まとめて",
        Key::InspectorCaptionWordsAsSaid => "話したとおり",
        Key::InspectorCaptionWordsHelp => {
            "キャプションをまとめて表示するか、話したとおりに単語ごとに表示します"
        }
        Key::InspectorCaptionText => "テキスト",
        Key::InspectorCaptionHighlight => "単語ハイライト",
        Key::InspectorCaptionColor => "カラー",
        Key::InspectorCaptionBlur => "ぼかし",
        Key::InspectorCaptionDistance => "距離",
        Key::InspectorCaptionAngle => "角度",
        Key::InspectorCaptionAngleHelp => "影の方向：0° 上、90° 右、180° 下",
        Key::InspectorCaptionAxisX => "X",
        Key::InspectorCaptionAxisY => "Y",
        Key::StatusCaptionEditFailed => "キャプションの編集に失敗しました：{}",
        Key::StatusCaptionColorInvalid => {
            "色が無効です {}：#RRGGBB または #RRGGBBAA を使用してください"
        }
        Key::SettingsDocAppMediaLayout => {
            "メディアパネルの表示形式：thumbnails（既定）または list。"
        }
        Key::MenuEditCaption => "キャプションを編集",
        Key::MenuDeleteCaption => "キャプションを削除",
        Key::MenuDeleteCaptions => "キャプションを削除",
        Key::MenuRemoveCaptionsFromClip => "クリップからキャプションを削除",
        Key::InspectorCaptionSearchFonts => "フォントを検索",
        Key::InspectorCaptionNoFontsMatch => "一致するフォントがありません",
    }
}
