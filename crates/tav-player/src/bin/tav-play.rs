//! tav-play — minimum-latency Vulkan player for TAV video files.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use tav_player::Player;

#[derive(Parser)]
#[command(name = "tav-play", about = "Low-latency Vulkan player for .tav files")]
struct Cli {
    /// Input .tav file
    input: PathBuf,

    /// Enable VK_LAYER_KHRONOS_validation (debug layer)
    #[arg(long)]
    validation: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    // Default validation on in debug builds.
    let validation = cli.validation || cfg!(debug_assertions);
    match Player::new(cli.input, validation).and_then(|p| p.run()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tav-play error: {}", e);
            ExitCode::FAILURE
        }
    }
}
