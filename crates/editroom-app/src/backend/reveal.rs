//! "Show in Finder" (and its Windows / Linux counterparts): the platform
//! command that reveals a file or folder on disk, built as plain data so the
//! choice can be unit tested without opening a file manager.
//!
//! - macOS: `open -R <path>` (Finder selects the file).
//! - Windows: `explorer /select,<path>` (Explorer selects the file).
//! - Linux: there is no standard "select" verb, so the parent folder is
//!   opened with `xdg-open`, falling back to `gio open`.

use std::path::Path;
use std::process::Command;

/// The platform a reveal command is built for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RevealPlatform {
    MacOs,
    Windows,
    Linux,
}

/// The platform this binary runs on.
pub fn current_platform() -> RevealPlatform {
    if cfg!(target_os = "macos") {
        RevealPlatform::MacOs
    } else if cfg!(target_os = "windows") {
        RevealPlatform::Windows
    } else {
        RevealPlatform::Linux
    }
}

/// One program invocation of a reveal: the program and its arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevealCommand {
    pub program: String,
    pub args: Vec<String>,
}

/// The commands that reveal `path`, tried in order until one starts and
/// exits successfully.
pub fn reveal_commands(platform: RevealPlatform, path: &Path) -> Vec<RevealCommand> {
    let full = path.to_string_lossy().into_owned();
    match platform {
        RevealPlatform::MacOs => vec![RevealCommand {
            program: "open".to_string(),
            args: vec!["-R".to_string(), full],
        }],
        RevealPlatform::Windows => vec![RevealCommand {
            program: "explorer".to_string(),
            args: vec![format!("/select,{full}")],
        }],
        RevealPlatform::Linux => {
            // Reveal the parent folder: the asset's own folder for a file,
            // the folder above for a directory (Linux file managers have no
            // select verb to open).
            let parent = path.parent().unwrap_or(path);
            let dir = parent.to_string_lossy().into_owned();
            vec![
                RevealCommand {
                    program: "xdg-open".to_string(),
                    args: vec![dir.clone()],
                },
                RevealCommand {
                    program: "gio".to_string(),
                    args: vec!["open".to_string(), dir],
                },
            ]
        }
    }
}

/// Runs the platform reveal command for `path`. A failure is logged to
/// stderr and returned as a readable message (the caller shows it as a
/// toast); success is silent.
pub fn reveal(path: &Path) -> Result<(), String> {
    let commands = reveal_commands(current_platform(), path);
    let mut errors = Vec::new();
    for command in &commands {
        match Command::new(&command.program).args(&command.args).status() {
            Ok(status) if status.success() => return Ok(()),
            Ok(status) => {
                errors.push(format!(
                    "{} {} exited with {status}",
                    command.program,
                    command.args.join(" ")
                ));
            }
            Err(error) => {
                errors.push(format!("{}: {error}", command.program));
            }
        }
    }
    let message = format!("could not reveal {}: {}", path.display(), errors.join("; "));
    eprintln!("editroom-app: {message}");
    Err(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reveal_commands_are_platform_specific() {
        let path = Path::new("/Users/x/Movies/Clip One.mov");
        let mac = reveal_commands(RevealPlatform::MacOs, path);
        assert_eq!(mac.len(), 1);
        assert_eq!(mac[0].program, "open");
        assert_eq!(mac[0].args, ["-R", "/Users/x/Movies/Clip One.mov"]);

        let win = reveal_commands(RevealPlatform::Windows, path);
        assert_eq!(win.len(), 1);
        assert_eq!(win[0].program, "explorer");
        assert_eq!(win[0].args, ["/select,/Users/x/Movies/Clip One.mov"]);

        let linux = reveal_commands(RevealPlatform::Linux, path);
        assert_eq!(linux.len(), 2, "xdg-open then gio open");
        assert_eq!(linux[0].program, "xdg-open");
        assert_eq!(linux[0].args, ["/Users/x/Movies"]);
        assert_eq!(linux[1].program, "gio");
        assert_eq!(linux[1].args, ["open", "/Users/x/Movies"]);
    }

    #[test]
    fn the_current_platform_has_at_least_one_command() {
        assert!(!reveal_commands(current_platform(), Path::new("/tmp/a.mov")).is_empty());
    }
}
