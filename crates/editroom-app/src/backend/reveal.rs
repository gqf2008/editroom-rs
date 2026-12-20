//! "Show in Finder" (and its Windows / Linux counterparts): the platform
//! command that reveals a file or folder on disk, built as plain data so the
//! choice can be unit tested without opening a file manager.
//!
//! - macOS: `open -R <path>` (Finder selects the file).
//! - Windows: `explorer /select,"<path>"` (Explorer selects the file; the
//!   inner quotes around the path are what Explorer's own command-line
//!   parser expects, so the path is passed as one argument string).
//! - Linux: there is no standard "select" verb, so the parent folder is
//!   opened with `xdg-open`, falling back to `gio open`.
//!
//! Paths are passed as `OsString`s (never through `to_string_lossy`), so a
//! path that is not valid UTF-8 still reaches the file manager unchanged.
//! The reveal command is spawned without waiting: the caller holds the
//! backend lock, so a file manager that blocks (or simply takes a moment)
//! must not freeze the UI; a detached thread reaps the child, and when it
//! exits non-zero (Linux: `xdg-open` present but failed) the thread tries the
//! next command (`gio open`) without blocking the UI.

use std::ffi::OsString;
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
    pub args: Vec<OsString>,
}

impl RevealCommand {
    /// The command line as text, for diagnostics only.
    fn label(&self) -> String {
        let mut out = self.program.clone();
        for arg in &self.args {
            out.push(' ');
            out.push_str(&arg.to_string_lossy());
        }
        out
    }
}

/// The commands that reveal `path`, tried in order until one starts.
pub fn reveal_commands(platform: RevealPlatform, path: &Path) -> Vec<RevealCommand> {
    match platform {
        RevealPlatform::MacOs => vec![RevealCommand {
            program: "open".to_string(),
            args: vec![OsString::from("-R"), path.as_os_str().to_os_string()],
        }],
        RevealPlatform::Windows => {
            // Explorer parses its own command line: the path goes in quotes
            // right after `/select,` as one argument string.
            let mut arg = OsString::from("/select,\"");
            arg.push(path.as_os_str());
            arg.push("\"");
            vec![RevealCommand {
                program: "explorer".to_string(),
                args: vec![arg],
            }]
        }
        RevealPlatform::Linux => {
            // Reveal the parent folder: the asset's own folder for a file,
            // the folder above for a directory (Linux file managers have no
            // select verb to open).
            let parent = path.parent().unwrap_or(path);
            let dir = parent.as_os_str().to_os_string();
            vec![
                RevealCommand {
                    program: "xdg-open".to_string(),
                    args: vec![dir.clone()],
                },
                RevealCommand {
                    program: "gio".to_string(),
                    args: vec![OsString::from("open"), dir],
                },
            ]
        }
    }
}

/// Starts the platform reveal command for `path` without blocking. A spawn
/// failure is logged to stderr and returned as a readable message (the
/// caller shows it as a toast); the child is reaped on a detached thread and
/// a non-zero exit is logged there.
pub fn reveal(path: &Path) -> Result<(), String> {
    let commands = reveal_commands(current_platform(), path);
    let mut errors = Vec::new();
    let mut started: Option<(usize, std::process::Child)> = None;
    for (index, command) in commands.iter().enumerate() {
        match Command::new(&command.program).args(&command.args).spawn() {
            Ok(child) => {
                started = Some((index, child));
                break;
            }
            Err(error) => errors.push(format!("{}: {error}", command.program)),
        }
    }
    let Some((index, child)) = started else {
        let message = format!("could not reveal {}: {}", path.display(), errors.join("; "));
        eprintln!("editroom-app: {message}");
        return Err(message);
    };
    let spawned = std::thread::Builder::new()
        .name("editroom-reveal-wait".to_string())
        .spawn(move || {
            let mut child = child;
            let mut index = index;
            loop {
                match child.wait() {
                    Ok(status) if status.success() => return,
                    Ok(status) => {
                        eprintln!(
                            "editroom-app: {} exited with {status}",
                            commands[index].label()
                        );
                    }
                    Err(error) => {
                        eprintln!("editroom-app: {}: {error}", commands[index].label());
                    }
                }
                // The command ran but failed: try the next one (Linux's
                // `xdg-open` failing falls back to `gio open`), still off
                // the UI thread.
                index += 1;
                loop {
                    let Some(command) = commands.get(index) else {
                        return;
                    };
                    match Command::new(&command.program).args(&command.args).spawn() {
                        Ok(next) => {
                            child = next;
                            break;
                        }
                        Err(error) => {
                            eprintln!("editroom-app: {}: {error}", command.program);
                            index += 1;
                        }
                    }
                }
            }
        });
    if let Err(error) = spawned {
        // No reaper thread: the child still runs; report why it cannot be
        // waited on, but the reveal itself was started.
        eprintln!("editroom-app: could not start reveal waiter: {error}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(command: &RevealCommand) -> Vec<String> {
        command
            .args
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn reveal_commands_are_platform_specific() {
        let path = Path::new("/Users/x/Movies/Clip One.mov");
        let mac = reveal_commands(RevealPlatform::MacOs, path);
        assert_eq!(mac.len(), 1);
        assert_eq!(mac[0].program, "open");
        assert_eq!(args(&mac[0]), ["-R", "/Users/x/Movies/Clip One.mov"]);

        let win = reveal_commands(RevealPlatform::Windows, path);
        assert_eq!(win.len(), 1);
        assert_eq!(win[0].program, "explorer");
        assert_eq!(
            args(&win[0]),
            ["/select,\"/Users/x/Movies/Clip One.mov\""],
            "Explorer needs the inner quotes around the path"
        );

        let linux = reveal_commands(RevealPlatform::Linux, path);
        assert_eq!(linux.len(), 2, "xdg-open then gio open");
        assert_eq!(linux[0].program, "xdg-open");
        assert_eq!(args(&linux[0]), ["/Users/x/Movies"]);
        assert_eq!(linux[1].program, "gio");
        assert_eq!(args(&linux[1]), ["open", "/Users/x/Movies"]);
    }

    #[test]
    fn paths_are_passed_as_os_strings_without_utf8_conversion() {
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let raw = b"/tmp/Clip \xff.mov";
            let path = Path::new(std::ffi::OsStr::from_bytes(raw));
            let expected = path.as_os_str().to_os_string();
            let mac = reveal_commands(RevealPlatform::MacOs, path);
            assert_eq!(mac[0].args[1], expected, "the Mac path is untouched");
            let linux = reveal_commands(RevealPlatform::Linux, path);
            let parent = Path::new("/tmp").as_os_str().to_os_string();
            assert_eq!(linux[0].args[0], parent);
            let win = reveal_commands(RevealPlatform::Windows, path);
            let mut want = OsString::from("/select,\"");
            want.push(expected);
            want.push("\"");
            assert_eq!(win[0].args[0], want);
        }
    }

    #[test]
    fn the_current_platform_has_at_least_one_command() {
        assert!(!reveal_commands(current_platform(), Path::new("/tmp/a.mov")).is_empty());
    }
}
