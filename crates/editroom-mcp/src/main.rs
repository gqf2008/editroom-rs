//! The `editroom-mcp` binary: parses arguments and runs the HTTP server or
//! the stdio bridge (`editroom_mcp::run_cli`).

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(editroom_mcp::run_cli(&args));
}
