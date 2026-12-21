//! MCP `get_frame` draws the project's captions: the real `editroom-mcp
//! --stdio` binary runs with a settings file pointing at a fake whisper CLI
//! (no model, no network) and the PNG frames it returns are decoded and
//! checked for caption pixels over a black solid.
#![cfg(unix)]

mod common;

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use base64::Engine as _;
use common::scratch_dir;
use serde_json::{Value, json};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_editroom-mcp")
}

/// Writes an executable `#!/bin/sh` script atomically (temp + chmod + rename).
fn shell_script(path: &Path, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let temp = path.with_extension("tmp");
    {
        let mut file = std::fs::File::create(&temp).expect("script temp");
        file.write_all(body.as_bytes()).expect("script body");
    }
    let mut permissions = std::fs::metadata(&temp)
        .expect("script metadata")
        .permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&temp, permissions).expect("script chmod");
    std::fs::rename(&temp, path).expect("script rename");
    path.to_path_buf()
}

/// A fake whisper.cpp CLI writing one phrase timed 0–0.9 s.
fn fake_whisper(dir: &Path) -> PathBuf {
    let json = r#"{"transcription":[{"offsets":{"from":0,"to":900},"text":" quick brown","tokens":[{"text":" quick","t0":0,"t1":400},{"text":" brown","t0":450,"t1":900}]}]}"#;
    let body = format!(
        "#!/bin/sh\nout=\"\"\nprev=\"\"\nfor a in \"$@\"; do\n  if [ \"$prev\" = \"-of\" ]; then out=\"$a\"; fi\n  prev=\"$a\"\ndone\nprintf '%s' '{}' > \"$out.json\"\n",
        json.replace('\'', "'\\''")
    );
    shell_script(&dir.join("fake-whisper-cli"), &body)
}

fn ffmpeg() -> Option<PathBuf> {
    common::find_ffmpeg()
}

/// A 2 s mono tone WAV (an asset with sound to caption).
fn make_wav(ffmpeg: &Path, dir: &Path) -> PathBuf {
    let wav = dir.join("tone.wav");
    let status = Command::new(ffmpeg)
        .args([
            "-y",
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
            "-c:a",
            "pcm_s16le",
        ])
        .arg(&wav)
        .status()
        .expect("ffmpeg spawns");
    assert!(status.success(), "ffmpeg made the tone");
    wav
}

struct Session {
    child: Child,
    stdin: std::process::ChildStdin,
    reader: BufReader<std::process::ChildStdout>,
    next_id: u64,
}

impl Session {
    fn start(settings: &Path) -> Session {
        let mut child = Command::new(bin())
            .args(["--stdio", "--open", "new"])
            .env("EDITROOM_SETTINGS_PATH", settings)
            .env_remove("EDITROOM_WHISPER_BIN")
            .env_remove("EDITROOM_WHISPER_MODEL")
            .env_remove("EDITROOM_WHISPER_FLAVOR")
            .env_remove("EDITROOM_ANALYSIS_CACHE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn editroom-mcp --stdio");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let mut stdio = Session {
            child,
            stdin,
            reader: BufReader::new(stdout),
            next_id: 1,
        };
        let init = stdio.exchange(json!({
            "jsonrpc": "2.0", "id": 0, "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "clientInfo": {"name": "captions-test"}}
        }));
        assert_eq!(init["result"]["serverInfo"]["name"], json!("editroom"));
        let line = serde_json::to_string(
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        )
        .unwrap();
        writeln!(stdio.stdin, "{line}").expect("write notification");
        stdio.stdin.flush().expect("flush notification");
        stdio
    }

    fn exchange(&mut self, message: Value) -> Value {
        let line = serde_json::to_string(&message).expect("serialize");
        writeln!(self.stdin, "{line}").expect("write line");
        self.stdin.flush().expect("flush line");
        let mut response = String::new();
        self.reader.read_line(&mut response).expect("read reply");
        serde_json::from_str(&response)
            .unwrap_or_else(|error| panic!("reply is not JSON ({error}): {response:?}"))
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let reply = self.exchange(json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": name, "arguments": args}
        }));
        assert_eq!(reply["result"]["isError"], json!(false), "{name}: {reply}");
        let text = reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("null");
        serde_json::from_str(text).unwrap_or(Value::Null)
    }

    /// `get_frame`'s PNG (base64-decoded) and its text note.
    fn get_frame(&mut self, time: f64) -> (Vec<u8>, String) {
        let id = self.next_id;
        self.next_id += 1;
        let reply = self.exchange(json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": "get_frame", "arguments": {"time": time}}
        }));
        assert_eq!(
            reply["result"]["isError"],
            json!(false),
            "get_frame: {reply}"
        );
        let content = reply["result"]["content"].as_array().expect("content");
        assert_eq!(content[0]["type"], json!("image"));
        assert_eq!(content[0]["mimeType"], json!("image/png"));
        let data = content[0]["data"].as_str().expect("base64 data");
        let png = base64::engine::general_purpose::STANDARD
            .decode(data)
            .expect("valid base64");
        let text = content[1]["text"].as_str().unwrap_or("").to_owned();
        (png, text)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Pixels whose brightest channel is clearly lit (white caption words over
/// the black solid).
fn bright_pixels(png: &[u8]) -> usize {
    let image = image::load_from_memory(png)
        .expect("PNG decodes")
        .to_rgba8();
    image
        .pixels()
        .filter(|pixel| pixel[0].max(pixel[1]).max(pixel[2]) > 128)
        .count()
}

#[test]
fn get_frame_draws_captions_and_hides_them_with_the_track() {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("SKIPPED: no ffmpeg on this machine");
        return;
    };
    let dir = scratch_dir("captions-frame");
    let wav = make_wav(&ffmpeg, &dir);
    let model = dir.join("model.bin");
    std::fs::write(&model, b"model").expect("model");
    let script = fake_whisper(&dir);
    let cache = dir.join("analysis-cache");
    let settings = dir.join("settings.json");
    std::fs::write(
        &settings,
        serde_json::to_string(&json!({
            "analysis.whisperBin": script.display().to_string(),
            "analysis.whisperModel": model.display().to_string(),
            "analysis.whisperFlavor": "whisper-cpp",
            "analysis.whisperLanguage": "en",
            "analysis.cacheDir": cache.display().to_string(),
        }))
        .expect("settings JSON"),
    )
    .expect("write settings");

    let mut stdio = Session::start(&settings);
    let imported = stdio.call(
        "import_media",
        json!({"paths": [wav.display().to_string()]}),
    );
    let asset_id = imported["imported"][0]["id"]
        .as_str()
        .expect("asset id")
        .to_owned();
    stdio.call("set_sequence", json!({"width": 320, "height": 180}));
    stdio.call(
        "add_solid",
        json!({"color": "#000000", "start": 0.0, "duration": 1.0}),
    );
    let added = stdio.call(
        "add_clip",
        json!({"asset_id": asset_id, "track": "A1", "duration": 1.0}),
    );
    let audio_clip = added["added"][0]["id"]
        .as_str()
        .expect("audio clip id")
        .to_owned();

    // Before captions: a black frame.
    let (plain, plain_text) = stdio.get_frame(0.3);
    assert_eq!(
        bright_pixels(&plain),
        0,
        "no caption pixels before the caption track exists"
    );
    assert!(
        !plain_text.contains("transcripts unavailable"),
        "no caption track means no transcript note: {plain_text}"
    );

    let captioned = stdio.call(
        "set_captions",
        json!({
            "clip_ids": [audio_clip],
            "size": 90,
            "outline": false,
            "highlight": false,
        }),
    );
    assert!(
        captioned["captions"]["count"].as_u64().unwrap_or(0) >= 1,
        "{captioned}"
    );

    let (frame, frame_text) = stdio.get_frame(0.3);
    assert!(
        bright_pixels(&frame) > 20,
        "caption pixels: {}",
        bright_pixels(&frame)
    );
    assert!(
        !frame_text.contains("transcripts unavailable"),
        "a frame with drawn captions is not labelled unavailable: {frame_text}"
    );

    // The provider becomes unavailable (the CLI is no longer executable)
    // while its transcript stays in the cache: the frame still draws the
    // cached captions and the note must not claim they are unavailable.
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mut permissions = std::fs::metadata(&script)
            .expect("script metadata")
            .permissions();
        permissions.set_mode(0o644);
        std::fs::set_permissions(&script, permissions).expect("script chmod");
    }
    let (cached, cached_text) = stdio.get_frame(0.3);
    assert!(
        bright_pixels(&cached) > 20,
        "cached caption pixels: {}",
        bright_pixels(&cached)
    );
    assert!(
        !cached_text.contains("transcripts unavailable"),
        "cached transcripts are not unavailable: {cached_text}"
    );

    stdio.call("set_captions", json!({"hidden": true}));
    let (hidden, _) = stdio.get_frame(0.3);
    assert_eq!(
        bright_pixels(&hidden),
        0,
        "a hidden caption track draws no captions"
    );
}
