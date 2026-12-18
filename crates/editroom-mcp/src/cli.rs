//! Command-line parsing and the two run modes:
//!
//! ```text
//! editroom-mcp --http <project.room|new> [--port 47920] [--save <path>]
//! editroom-mcp --stdio [--open <project.room|new>] [--save <path>]
//! ```
//!
//! Logs go to stderr; stdout carries protocol frames only.

use std::path::PathBuf;
use std::time::Duration;

use crate::engine::Engine;
use crate::server::{InitialProject, McpServer, McpServerConfig};
use crate::stdio;

const USAGE: &str = "\
editroom-mcp — MCP server and stdio bridge for editroom-rs

usage:
  editroom-mcp --http <project.room|new> [--port 47920] [--save <path>]
  editroom-mcp --stdio [--open <project.room|new>] [--save <path>]

  --http <project>   serve MCP Streamable HTTP on 127.0.0.1 (default port 47920;
                     pass 0 for an ephemeral port). <project> is a .room/.cutplay
                     file or 'new' for an empty project.
  --stdio            run the MCP stdio bridge (newline-delimited JSON-RPC on
                     stdin/stdout). --open selects the initial project (default
                     'new'); open_project switches projects at run time.
  --save <path>      auto-save the project to <path> (must end in .room or
                     .cutplay; never a library media file) after every
                     successful mutating tool and on shutdown. Cleared when
                     open_project switches projects.
";

/// Parses the arguments (without the program name) and runs the CLI.
/// Returns the process exit code.
pub fn run_cli(args: &[String]) -> i32 {
    match args.first().map(String::as_str) {
        Some("--help" | "-h") => {
            eprint!("{USAGE}");
            0
        }
        Some("--http") => run_http(&args[1..]),
        Some("--stdio") => run_stdio(&args[1..]),
        Some(other) => {
            eprintln!("editroom-mcp: unknown option `{other}`\n\n{USAGE}");
            2
        }
        None => {
            eprintln!("editroom-mcp: a mode is required\n\n{USAGE}");
            2
        }
    }
}

fn parse_project(raw: &str) -> InitialProject {
    if raw.trim().eq_ignore_ascii_case("new") {
        InitialProject::New
    } else {
        InitialProject::Open(PathBuf::from(raw))
    }
}

fn run_http(args: &[String]) -> i32 {
    let Some(first) = args.first() else {
        eprintln!("editroom-mcp: --http needs a project path or 'new'\n\n{USAGE}");
        return 2;
    };
    if first.starts_with("--") {
        eprintln!("editroom-mcp: --http needs a project path or 'new' before options\n\n{USAGE}");
        return 2;
    }
    let project = parse_project(first);
    let mut port: u16 = crate::settings::port(editroom_settings::Settings::current()) as u16;
    let mut auto_save: Option<PathBuf> = None;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--port" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("editroom-mcp: --port needs a number");
                    return 2;
                };
                match value.parse::<u16>() {
                    Ok(parsed) => port = parsed,
                    Err(_) => {
                        eprintln!("editroom-mcp: invalid port `{value}`");
                        return 2;
                    }
                }
                index += 2;
            }
            "--save" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("editroom-mcp: --save needs a path");
                    return 2;
                };
                if value.trim().is_empty() {
                    eprintln!("editroom-mcp: --save path must not be empty");
                    return 2;
                }
                auto_save = Some(PathBuf::from(value));
                index += 2;
            }
            other => {
                eprintln!("editroom-mcp: unexpected argument `{other}`\n\n{USAGE}");
                return 2;
            }
        }
    }
    let mut config = McpServerConfig::new(project);
    config.port = port;
    config.auto_save = auto_save;
    config.busy_timeout = Duration::from_secs(15);
    let server = match McpServer::start(config) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("editroom-mcp: could not start the server: {error}");
            return 1;
        }
    };
    // The only line on stderr a script needs to find an ephemeral port.
    eprintln!("editroom-mcp: listening on {}", server.endpoint());
    // Run until the process is signalled (SIGINT/SIGTERM) or killed.
    loop {
        std::thread::park_timeout(Duration::from_secs(3600));
    }
}

fn run_stdio(args: &[String]) -> i32 {
    let mut project = InitialProject::New;
    let mut project_label = "new".to_owned();
    let mut auto_save: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--open" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("editroom-mcp: --open needs a project path or 'new'");
                    return 2;
                };
                project = parse_project(value);
                project_label = value.clone();
                index += 2;
            }
            "--save" => {
                let Some(value) = args.get(index + 1) else {
                    eprintln!("editroom-mcp: --save needs a path");
                    return 2;
                };
                if value.trim().is_empty() {
                    eprintln!("editroom-mcp: --save path must not be empty");
                    return 2;
                }
                auto_save = Some(PathBuf::from(value));
                index += 2;
            }
            other => {
                eprintln!("editroom-mcp: unexpected argument `{other}`\n\n{USAGE}");
                return 2;
            }
        }
    }
    let mut engine = match Engine::new(project, auto_save) {
        Ok(engine) => engine,
        Err(message) => {
            eprintln!("editroom-mcp: {message}");
            return 1;
        }
    };
    eprintln!("editroom-mcp: stdio bridge ready (project: {project_label})");
    stdio::run(&mut engine)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_project_maps_new_and_paths() {
        assert!(matches!(parse_project("new"), InitialProject::New));
        assert!(matches!(parse_project("New"), InitialProject::New));
        match parse_project("/tmp/a.room") {
            InitialProject::Open(path) => assert_eq!(path, PathBuf::from("/tmp/a.room")),
            InitialProject::New => panic!("expected a file"),
        }
    }

    #[test]
    fn usage_errors_return_exit_code_2() {
        assert_eq!(run_cli(&[]), 2);
        assert_eq!(run_cli(&["--bogus".to_owned()]), 2);
        assert_eq!(run_cli(&["--http".to_owned()]), 2);
        assert_eq!(
            run_cli(&["--http".to_owned(), "--port".to_owned(), "1".to_owned()]),
            2
        );
        assert_eq!(
            run_cli(&[
                "--http".to_owned(),
                "new".to_owned(),
                "--port".to_owned(),
                "nope".to_owned()
            ]),
            2
        );
        assert_eq!(run_cli(&["--stdio".to_owned(), "--bogus".to_owned()]), 2);
        assert_eq!(run_cli(&["--help".to_owned()]), 0);
    }
}
