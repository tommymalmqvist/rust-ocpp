mod gen;

use std::{env, path::Path, process::ExitCode};

fn main() -> ExitCode {
    let check = match env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [arg] if arg == "--check" => true,
        _ => {
            eprintln!("Usage: cargo run -- [--check]");
            return ExitCode::FAILURE;
        }
    };

    match gen::generate(Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), check) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
