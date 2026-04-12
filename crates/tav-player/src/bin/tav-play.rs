//! tav-play — minimum-latency Vulkan player for TAV video files.
//!
//! One input  → normal fullscreen playback.
//! Two inputs → bounce mode (scaled quads bouncing around the window).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use tav_player::{BouncePlayer, Player};

#[derive(Parser)]
#[command(name = "tav-play", about = "Low-latency Vulkan player for .tav files")]
struct Cli {
    /// Input .tav file(s). One file = normal playback, two files = bounce mode.
    input: Vec<PathBuf>,

    /// Enable VK_LAYER_KHRONOS_validation (debug layer)
    #[arg(long)]
    validation: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let validation = cli.validation || cfg!(debug_assertions);

    let result = match cli.input.len() {
        1 => {
            let path = cli.input.into_iter().next().unwrap();
            Player::new(path, validation).and_then(|p| p.run())
        }
        2 => {
            let mut iter = cli.input.into_iter();
            let a = iter.next().unwrap();
            let b = iter.next().unwrap();
            BouncePlayer::new(a, b, validation).and_then(|p| p.run())
        }
        _ => {
            eprintln!("tav-play: expected 1 or 2 input files");
            return ExitCode::FAILURE;
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("tav-play error: {}", e);
            ExitCode::FAILURE
        }
    }
}
