use assert_cmd::Command;
use predicates::prelude::*;
use std::io::BufReader;
use tempfile::NamedTempFile;

use tav_core::decoder::TavDecoder;
use tav_format::*;

#[test]
fn encode_gradient_alpha_produces_valid_tav() {
    let output = NamedTempFile::new().unwrap();
    let output_path = output.path().to_str().unwrap();

    Command::cargo_bin("tav-cli")
        .unwrap()
        .args([
            "encode",
            "--synthetic",
            "gradient-alpha",
            "--frames",
            "3",
            "--width",
            "64",
            "--height",
            "64",
            "-o",
            output_path,
        ])
        .assert()
        .success()
        .stdout(predicate::str::contains("Encoded 3 frames"));

    let file = std::fs::File::open(output_path).unwrap();
    let mut decoder = TavDecoder::open(BufReader::new(file)).unwrap();
    assert_eq!(decoder.header().alpha_mode, AlphaMode::Premultiplied);
    assert_eq!(decoder.header().width, 64);
    assert_eq!(decoder.header().height, 64);
    assert_eq!(decoder.frame_count(), 3);
    decoder.validate().unwrap();
}

#[test]
#[ignore] // Requires ffmpeg and ffprobe in PATH
fn convert_alpha_video_roundtrip() {
    // Check FFmpeg availability at runtime
    if std::process::Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_err()
    {
        eprintln!("skipping: ffmpeg not found");
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let input_webm = dir.path().join("alpha_test.webm");
    let output_tav = dir.path().join("alpha_test.tav");

    // Generate a small 32x32, 5-frame semi-transparent green WebM with alpha
    let result = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=green@0.5:size=32x32:duration=0.2:rate=25",
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            "yuva420p",
            "-auto-alt-ref",
            "0",
        ])
        .arg(&input_webm)
        .output()
        .expect("failed to run ffmpeg");

    assert!(
        result.status.success(),
        "ffmpeg failed to create test video: {}",
        String::from_utf8_lossy(&result.stderr)
    );

    // Convert with tav-cli
    Command::cargo_bin("tav-cli")
        .unwrap()
        .args([
            "convert",
            input_webm.to_str().unwrap(),
            "-o",
            output_tav.to_str().unwrap(),
            "--quality",
            "fastest",
        ])
        .assert()
        .success();

    // Verify the output
    let file = std::fs::File::open(&output_tav).unwrap();
    let mut decoder = TavDecoder::open(BufReader::new(file)).unwrap();

    assert_eq!(decoder.header().alpha_mode, AlphaMode::Premultiplied);
    assert_eq!(decoder.header().width, 32);
    assert_eq!(decoder.header().height, 32);
    assert!(decoder.frame_count() > 0);
    decoder.validate().unwrap();
}
