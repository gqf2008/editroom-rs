//! The `editroom-magic` binary: thin wrapper around
//! [`editroom_magic::cli::run`].

#![forbid(unsafe_code)]

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = editroom_magic::cli::run(args);
    std::process::exit(code);
}
