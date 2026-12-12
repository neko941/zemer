//! The `zemer` command-line tool: inspection, conversion, metadata editing,
//! cue sheets, disc images and ZIP archives.

mod cli;

fn main() -> std::process::ExitCode {
    cli::run()
}
