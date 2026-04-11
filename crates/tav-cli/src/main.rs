use clap::{Parser, Subcommand, ValueEnum};
use indicatif::{ProgressBar, ProgressStyle};
use std::fs::File;
use std::io::{BufReader, BufWriter, Cursor, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tav_core::astc::AstcQuality;
use tav_core::decoder::TavDecoder;
use tav_core::encoder::{EncoderConfig, TavEncoder};
use tav_core::test_patterns;
use tav_format::*;

#[derive(Parser)]
#[command(name = "tav-cli", about = "TAV (Thor Alpha Video) container tool")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Encode synthetic or raw RGBA input to a .tav file
    Encode {
        /// Pattern type for synthetic input
        #[arg(long, default_value = "gradient")]
        synthetic: PatternType,

        /// Number of frames
        #[arg(long, default_value = "10")]
        frames: u32,

        /// Image width
        #[arg(long, default_value = "256")]
        width: u32,

        /// Image height
        #[arg(long, default_value = "256")]
        height: u32,

        /// Output file path
        #[arg(short, long)]
        output: PathBuf,

        /// ASTC block size
        #[arg(long, default_value = "4x4")]
        block_size: BlockSize,

        /// Compression type
        #[arg(long, default_value = "zstd")]
        compression: CompressionArg,

        /// ASTC quality preset
        #[arg(long, default_value = "medium")]
        quality: QualityArg,

        /// Frames per second
        #[arg(long, default_value = "30")]
        fps: u32,
    },

    /// Decode a .tav file to raw ASTC block data
    Decode {
        /// Input .tav file
        input: PathBuf,

        /// Output directory for raw frame data
        #[arg(short, long)]
        output: PathBuf,
    },

    /// Print header, footer, and index information
    Inspect {
        /// Input .tav file
        input: PathBuf,
    },

    /// Full integrity check
    Validate {
        /// Input .tav file
        input: PathBuf,
    },

    /// Encode→decode roundtrip with integrity verification
    Roundtrip {
        /// Number of frames
        #[arg(long, default_value = "10")]
        frames: u32,

        /// Image width
        #[arg(long, default_value = "256")]
        width: u32,

        /// Image height
        #[arg(long, default_value = "256")]
        height: u32,
    },

    /// Convert an existing video file to TAV format (requires ffmpeg + ffprobe in PATH)
    Convert {
        /// Input video file (MP4, MOV, ProRes, anything ffmpeg can decode)
        input: PathBuf,

        /// Output .tav file
        #[arg(short, long)]
        output: PathBuf,

        /// ASTC block size
        #[arg(long, default_value = "4x4")]
        block_size: BlockSize,

        /// Compression type
        #[arg(long, default_value = "zstd")]
        compression: CompressionArg,

        /// ASTC quality preset
        #[arg(long, default_value = "medium")]
        quality: QualityArg,

        /// Override detected FPS (default: use source video fps)
        #[arg(long)]
        fps: Option<u32>,

        /// Override detected dimensions (format: WxH, e.g. 1920x1080)
        #[arg(long)]
        size: Option<String>,
    },
}

#[derive(Clone, ValueEnum)]
enum PatternType {
    Gradient,
    Checkerboard,
    Solid,
    Noise,
    GradientAlpha,
}

#[derive(Clone, ValueEnum)]
enum BlockSize {
    #[value(name = "4x4")]
    B4x4,
    #[value(name = "5x5")]
    B5x5,
    #[value(name = "6x6")]
    B6x6,
    #[value(name = "8x8")]
    B8x8,
}

impl BlockSize {
    fn to_pixel_format(&self) -> PixelFormat {
        match self {
            Self::B4x4 => PixelFormat::Astc4x4,
            Self::B5x5 => PixelFormat::Astc5x5,
            Self::B6x6 => PixelFormat::Astc6x6,
            Self::B8x8 => PixelFormat::Astc8x8,
        }
    }
}

#[derive(Clone, ValueEnum)]
enum CompressionArg {
    None,
    Zstd,
}

impl CompressionArg {
    fn to_compression(&self) -> Compression {
        match self {
            Self::None => Compression::None,
            Self::Zstd => Compression::Zstd,
        }
    }
}

#[derive(Clone, ValueEnum)]
enum QualityArg {
    Fastest,
    Fast,
    Medium,
    Thorough,
    Exhaustive,
}

impl QualityArg {
    fn to_quality(&self) -> AstcQuality {
        match self {
            Self::Fastest => AstcQuality::Fastest,
            Self::Fast => AstcQuality::Fast,
            Self::Medium => AstcQuality::Medium,
            Self::Thorough => AstcQuality::Thorough,
            Self::Exhaustive => AstcQuality::Exhaustive,
        }
    }
}

fn generate_frame(pattern: &PatternType, width: u32, height: u32, frame: u32) -> Vec<u8> {
    match pattern {
        PatternType::Gradient => test_patterns::gradient(width, height),
        PatternType::Checkerboard => test_patterns::checkerboard(width, height, 8),
        PatternType::Solid => {
            let t = frame as f32 / 30.0;
            let r = ((t * std::f32::consts::PI).sin() * 127.0 + 128.0) as u8;
            let g = ((t * 1.5 * std::f32::consts::PI).sin() * 127.0 + 128.0) as u8;
            test_patterns::solid(width, height, r, g, 128, 255)
        }
        PatternType::Noise => test_patterns::noise(width, height, frame),
        PatternType::GradientAlpha => test_patterns::gradient_alpha(width, height),
    }
}

fn cmd_encode(
    synthetic: PatternType,
    frames: u32,
    width: u32,
    height: u32,
    output: PathBuf,
    block_size: BlockSize,
    compression: CompressionArg,
    quality: QualityArg,
    fps: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    let config = EncoderConfig {
        width,
        height,
        pixel_format: block_size.to_pixel_format(),
        compression: compression.to_compression(),
        colorspace: Colorspace::Bt709,
        alpha_mode: AlphaMode::Premultiplied,
        quality: quality.to_quality(),
        fps_num: fps,
        fps_den: 1,
    };

    let file = BufWriter::new(File::create(&output)?);
    let mut encoder = TavEncoder::new(file, config)?;

    let pb = ProgressBar::new(frames as u64);
    pb.set_style(
        ProgressStyle::default_bar()
            .template("{spinner:.green} [{bar:40.cyan/blue}] {pos}/{len} frames ({eta})")?
            .progress_chars("#>-"),
    );

    for i in 0..frames {
        let rgba = generate_frame(&synthetic, width, height, i);
        encoder.encode_frame(&rgba)?;
        pb.inc(1);
    }

    encoder.finalize()?;
    pb.finish_with_message("done");

    println!(
        "Encoded {} frames ({}x{}) to {}",
        frames,
        width,
        height,
        output.display()
    );
    Ok(())
}

fn cmd_decode(input: PathBuf, output: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let file = BufReader::new(File::open(&input)?);
    let mut decoder = TavDecoder::open(file)?;

    std::fs::create_dir_all(&output)?;

    let frame_count = decoder.frame_count();
    let pb = ProgressBar::new(frame_count as u64);
    pb.set_style(
        ProgressStyle::default_bar()
            .template("{spinner:.green} [{bar:40.cyan/blue}] {pos}/{len} frames ({eta})")?
            .progress_chars("#>-"),
    );

    for i in 0..frame_count {
        let data = decoder.decode_frame(i)?;
        let frame_path = output.join(format!("frame_{:06}.astc", i));
        std::fs::write(&frame_path, &data)?;
        pb.inc(1);
    }

    pb.finish_with_message("done");
    println!(
        "Decoded {} frames to {}",
        frame_count,
        output.display()
    );
    Ok(())
}

fn cmd_inspect(input: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let file = BufReader::new(File::open(&input)?);
    let decoder = TavDecoder::open(file)?;
    let header = decoder.header();
    let footer = decoder.footer();

    println!("=== TAV File: {} ===", input.display());
    println!();
    println!("Header:");
    println!("  Version:      {}", header.version);
    println!("  Pixel Format: {:?}", header.pixel_format);
    println!("  Compression:  {:?}", header.compression);
    println!("  Colorspace:   {:?}", header.colorspace);
    println!("  Alpha Mode:   {:?}", header.alpha_mode);
    println!("  Flags:        {:?}", header.flags);
    println!("  Dimensions:   {}x{}", header.width, header.height);
    println!("  Frame Count:  {}", header.frame_count);
    println!("  FPS:          {}/{}", header.fps_num, header.fps_den);
    println!("  Index Offset: {}", header.index_offset);
    println!();

    let uncompressed_frame = compute_uncompressed_frame_size(
        header.width,
        header.height,
        header.pixel_format,
    );
    println!("Frame Info:");
    println!(
        "  Uncompressed frame size: {} bytes ({:.1} KB)",
        uncompressed_frame,
        uncompressed_frame as f64 / 1024.0
    );

    if header.frame_count > 0 {
        let index = decoder.index();
        let total_compressed: u64 = index.entries.iter().map(|e| e.compressed_size).sum();
        let total_uncompressed = uncompressed_frame * header.frame_count as u64;

        println!(
            "  Total compressed:   {} bytes ({:.1} KB)",
            total_compressed,
            total_compressed as f64 / 1024.0
        );
        if total_uncompressed > 0 {
            println!(
                "  Compression ratio:  {:.2}x",
                total_uncompressed as f64 / total_compressed as f64
            );
        }

        let show_count = header.frame_count.min(5) as usize;
        println!();
        println!("  Frame Index (first {}):", show_count);
        for (i, entry) in index.entries.iter().enumerate().take(show_count) {
            println!(
                "    [{:4}] offset={}, compressed={}, uncompressed={}",
                i, entry.offset, entry.compressed_size, entry.uncompressed_size
            );
        }
        if header.frame_count > 5 {
            println!("    ... ({} more frames)", header.frame_count - 5);
        }
        println!();
    }

    println!("Footer:");
    println!("  Frame Count:  {}", footer.frame_count);
    println!("  Index Offset: {}", footer.index_offset);
    println!("  File Size:    {} bytes", footer.file_size);
    println!("  Magic:        {:?}", std::str::from_utf8(&footer.magic[..3]).unwrap_or("???"));

    Ok(())
}

fn cmd_validate(input: PathBuf) -> Result<(), Box<dyn std::error::Error>> {
    let file = BufReader::new(File::open(&input)?);
    let mut decoder = TavDecoder::open(file)?;

    print!("Validating {}... ", input.display());
    decoder.validate()?;
    println!("OK");
    println!(
        "  {} frames, {}x{}, {:?} {:?}",
        decoder.header().frame_count,
        decoder.header().width,
        decoder.header().height,
        decoder.header().pixel_format,
        decoder.header().compression,
    );

    Ok(())
}

fn cmd_roundtrip(
    frames: u32,
    width: u32,
    height: u32,
) -> Result<(), Box<dyn std::error::Error>> {
    println!(
        "Roundtrip test: {} frames, {}x{}, ASTC 4x4, Zstd",
        frames, width, height
    );

    let config = EncoderConfig::new(width, height);

    // Encode to memory
    print!("  Encoding... ");
    let buf = Cursor::new(Vec::new());
    let mut encoder = TavEncoder::new(buf, config)?;

    for i in 0..frames {
        let rgba = test_patterns::noise(width, height, i);
        encoder.encode_frame(&rgba)?;
    }

    let buf = encoder.finalize()?;
    let encoded_bytes = buf.get_ref().len();
    println!("{} bytes", encoded_bytes);

    // Decode and validate
    print!("  Decoding and validating... ");
    let mut decoder = TavDecoder::open(Cursor::new(buf.into_inner()))?;

    assert_eq!(decoder.frame_count(), frames);
    assert_eq!(decoder.header().width, width);
    assert_eq!(decoder.header().height, height);

    let expected_frame_size = compute_uncompressed_frame_size(width, height, PixelFormat::Astc4x4);

    for i in 0..frames {
        let data = decoder.decode_frame(i)?;
        assert_eq!(
            data.len() as u64,
            expected_frame_size,
            "frame {} size mismatch",
            i
        );
    }

    decoder.validate()?;
    println!("OK");

    let uncompressed_total = expected_frame_size * frames as u64;
    let ratio = encoded_bytes as f64 / uncompressed_total as f64;
    println!(
        "  Compression ratio: {:.2}x ({} -> {} bytes)",
        1.0 / ratio,
        uncompressed_total,
        encoded_bytes
    );

    println!("Roundtrip test PASSED");
    Ok(())
}

#[derive(Debug)]
struct VideoInfo {
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    frame_count: Option<u32>,
}

fn probe_video(path: &Path) -> Result<VideoInfo, Box<dyn std::error::Error>> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
        ])
        .arg(path)
        .output()
        .map_err(|e| -> Box<dyn std::error::Error> {
            if e.kind() == ErrorKind::NotFound {
                "ffprobe not found in PATH — install ffmpeg from https://ffmpeg.org/".into()
            } else {
                e.into()
            }
        })?;

    if !output.status.success() {
        return Err(format!(
            "ffprobe failed for {}:\n{}",
            path.display(),
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }

    let json: serde_json::Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("failed to parse ffprobe JSON: {}", e))?;

    let streams = json
        .get("streams")
        .and_then(|v| v.as_array())
        .ok_or("ffprobe output missing 'streams' array")?;

    let video_stream = streams
        .iter()
        .find(|s| s.get("codec_type").and_then(|c| c.as_str()) == Some("video"))
        .ok_or_else(|| format!("no video stream found in {}", path.display()))?;

    let width = video_stream
        .get("width")
        .and_then(|v| v.as_u64())
        .ok_or("could not determine video width")? as u32;
    let height = video_stream
        .get("height")
        .and_then(|v| v.as_u64())
        .ok_or("could not determine video height")? as u32;

    // r_frame_rate is a string like "30000/1001" or "30/1"
    let rate_str = video_stream
        .get("r_frame_rate")
        .and_then(|v| v.as_str())
        .ok_or("could not determine video frame rate")?;
    let (fps_num, fps_den) = parse_rational(rate_str)
        .ok_or_else(|| format!("could not parse r_frame_rate '{}'", rate_str))?;
    if fps_num == 0 || fps_den == 0 {
        return Err(format!("invalid frame rate '{}'", rate_str).into());
    }

    // nb_frames may be a string, "N/A", or missing for some containers
    let frame_count = video_stream
        .get("nb_frames")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse::<u32>().ok())
        .or_else(|| {
            // Fallback: duration × fps
            let duration_str = video_stream
                .get("duration")
                .and_then(|v| v.as_str())
                .or_else(|| {
                    json.get("format")
                        .and_then(|f| f.get("duration"))
                        .and_then(|v| v.as_str())
                })?;
            let duration: f64 = duration_str.parse().ok()?;
            let fps = fps_num as f64 / fps_den as f64;
            Some((duration * fps).round() as u32)
        });

    Ok(VideoInfo {
        width,
        height,
        fps_num,
        fps_den,
        frame_count,
    })
}

fn parse_rational(s: &str) -> Option<(u32, u32)> {
    let mut parts = s.split('/');
    let num: u32 = parts.next()?.parse().ok()?;
    let den: u32 = parts.next().unwrap_or("1").parse().ok()?;
    Some((num, den))
}

fn parse_size(s: &str) -> Result<(u32, u32), Box<dyn std::error::Error>> {
    let (w, h) = s
        .split_once('x')
        .ok_or_else(|| format!("invalid --size '{}', expected WxH (e.g. 1920x1080)", s))?;
    let w: u32 = w
        .parse()
        .map_err(|_| format!("invalid width in --size '{}'", s))?;
    let h: u32 = h
        .parse()
        .map_err(|_| format!("invalid height in --size '{}'", s))?;
    if w == 0 || h == 0 {
        return Err(format!("width and height must be > 0 in --size '{}'", s).into());
    }
    Ok((w, h))
}

fn cmd_convert(
    input: PathBuf,
    output: PathBuf,
    block_size: BlockSize,
    compression: CompressionArg,
    quality: QualityArg,
    fps_override: Option<u32>,
    size_override: Option<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    if !input.exists() {
        return Err(format!("input file not found: {}", input.display()).into());
    }

    let info = probe_video(&input)?;

    // Resolve output dimensions
    let (width, height, scale_filter) = if let Some(s) = size_override.as_deref() {
        let (w, h) = parse_size(s)?;
        (w, h, Some(format!("scale={}:{}", w, h)))
    } else {
        (info.width, info.height, None)
    };

    // Resolve fps
    let (fps_num, fps_den) = if let Some(fps) = fps_override {
        (fps, 1)
    } else {
        (info.fps_num, info.fps_den)
    };

    let config = EncoderConfig {
        width,
        height,
        pixel_format: block_size.to_pixel_format(),
        compression: compression.to_compression(),
        colorspace: Colorspace::Bt709,
        alpha_mode: AlphaMode::Premultiplied,
        quality: quality.to_quality(),
        fps_num,
        fps_den,
    };

    println!(
        "Converting {} → {}",
        input.display(),
        output.display()
    );
    println!(
        "  Source: {}x{} @ {}/{} fps{}",
        info.width,
        info.height,
        info.fps_num,
        info.fps_den,
        info.frame_count
            .map(|n| format!(" ({} frames)", n))
            .unwrap_or_default()
    );
    if scale_filter.is_some() {
        println!("  Scaling to: {}x{}", width, height);
    }
    if fps_override.is_some() {
        println!("  FPS override: {}", fps_num);
    }

    let file = BufWriter::new(File::create(&output)?);
    let mut encoder = TavEncoder::new(file, config)?;

    // Spawn ffmpeg to decode to raw RGBA on stdout
    let mut cmd = Command::new("ffmpeg");
    cmd.arg("-nostdin")
        .arg("-i")
        .arg(&input);
    if let Some(scale) = &scale_filter {
        cmd.args(["-vf", scale]);
    }
    cmd.args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"]);
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| -> Box<dyn std::error::Error> {
        if e.kind() == ErrorKind::NotFound {
            "ffmpeg not found in PATH — install from https://ffmpeg.org/".into()
        } else {
            e.into()
        }
    })?;

    // Drain stderr in a background thread to avoid pipe-buffer deadlock
    let stderr = child.stderr.take().expect("stderr was piped");
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = BufReader::new(stderr).read_to_end(&mut buf);
        buf
    });

    let stdout = child.stdout.take().expect("stdout was piped");
    let mut reader = BufReader::new(stdout);

    let frame_size = (width as usize)
        .checked_mul(height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or("frame size overflow")?;
    let mut buf = vec![0u8; frame_size];

    let pb = if let Some(n) = info.frame_count {
        let pb = ProgressBar::new(n as u64);
        pb.set_style(
            ProgressStyle::default_bar()
                .template("{spinner:.green} [{bar:40.cyan/blue}] {pos}/{len} frames ({eta})")?
                .progress_chars("#>-"),
        );
        pb
    } else {
        let pb = ProgressBar::new_spinner();
        pb.set_style(
            ProgressStyle::default_spinner()
                .template("{spinner:.green} {pos} frames")?,
        );
        pb
    };

    let mut frames_encoded: u32 = 0;
    loop {
        match reader.read_exact(&mut buf) {
            Ok(()) => {
                encoder.encode_frame(&buf)?;
                frames_encoded += 1;
                pb.inc(1);
            }
            Err(e) if e.kind() == ErrorKind::UnexpectedEof => break,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.into());
            }
        }
    }

    let status = child.wait()?;
    let stderr_bytes = stderr_handle.join().unwrap_or_default();

    if !status.success() {
        return Err(format!(
            "ffmpeg exited with {}:\n{}",
            status,
            String::from_utf8_lossy(&stderr_bytes)
        )
        .into());
    }

    if frames_encoded == 0 {
        return Err(format!(
            "ffmpeg produced no frames — check that {} is a valid video file",
            input.display()
        )
        .into());
    }

    encoder.finalize()?;
    pb.finish_with_message("done");

    println!(
        "Encoded {} frames ({}x{} @ {}/{} fps) to {}",
        frames_encoded,
        width,
        height,
        fps_num,
        fps_den,
        output.display()
    );
    Ok(())
}

fn main() {
    let cli = Cli::parse();

    let result = match cli.command {
        Commands::Encode {
            synthetic,
            frames,
            width,
            height,
            output,
            block_size,
            compression,
            quality,
            fps,
        } => cmd_encode(synthetic, frames, width, height, output, block_size, compression, quality, fps),
        Commands::Decode { input, output } => cmd_decode(input, output),
        Commands::Inspect { input } => cmd_inspect(input),
        Commands::Validate { input } => cmd_validate(input),
        Commands::Roundtrip {
            frames,
            width,
            height,
        } => cmd_roundtrip(frames, width, height),
        Commands::Convert {
            input,
            output,
            block_size,
            compression,
            quality,
            fps,
            size,
        } => cmd_convert(input, output, block_size, compression, quality, fps, size),
    };

    if let Err(e) = result {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }
}
