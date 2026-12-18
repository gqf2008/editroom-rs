fn main() {
    let path = std::path::Path::new(
        "/Volumes/DataExt/GitHub/editroom-rs/.worktrees/ui-shell/.media/music.m4a",
    );
    let w = editroom_media::waveform(
        path,
        std::time::Duration::from_millis(500),
        std::time::Duration::from_secs_f64(17.9),
        50,
    );
    match w {
        Ok(w) => {
            let max = w.rms.iter().cloned().fold(0.0f32, f32::max);
            println!(
                "rms len {} max {:.4} pps {}",
                w.rms.len(),
                max,
                w.peaks_per_second
            );
        }
        Err(e) => println!("ERR {e}"),
    }
}
