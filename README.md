# TAV — Thor Alpha Video

TAV is an intra-only, GPU-friendly video container for alpha-channel video, designed for NVIDIA Jetson AGX Thor. Inspired by [HAP](https://github.com/Vidvox/hap) but built for modern GPU texture formats, Vulkan 1.3, and GPU-accelerated compression.

Each frame stores ASTC-compressed texture data that can be uploaded directly to the GPU without CPU-side decompression.

## Features

- **ASTC texture compression** via ARM's [astc-encoder](https://github.com/ARM-software/astc-encoder), compiled from source with NEON (aarch64) or SSE4.1 (x86_64) acceleration
- **ZSTD frame compression** for smaller files on disk, with fast bulk decompression
- **O(1) frame access** via a CRC32-checked frame index
- **64-byte header / 32-byte footer** with cross-validation for corruption detection
- **nvCOMP GPU compression** support behind a feature flag (requires Linux + CUDA)

## Project Structure

```
crates/
  tav-format/    Pure format types, serialization, CRC32 — zero FFI
  astcenc-sys/   FFI bindings to astc-encoder (vendored, built via cc)
  nvcomp-sys/    FFI bindings to nvCOMP (optional, Linux + CUDA only)
  tav-core/      Encoder/decoder pipeline, color math, compression
  tav-cli/       CLI tool for encoding, decoding, and inspecting TAV files
vendor/
  astc-encoder/  ARM astc-encoder (git submodule)
```

## Building

Requires a C++14 compiler and Rust 1.70+.

```sh
sudo apt-get install libclang-dev build-essential 
git clone --recursive <repo-url>
cd hap-sequel
cargo build --release
```

If you cloned without `--recursive`:

```sh
git submodule update --init
```

## CLI Usage

### Encode synthetic video

```sh
tav-cli encode --synthetic gradient --frames 30 --width 1920 --height 1080 -o video.tav
```

Options: `--block-size` (4x4, 5x5, 6x6, 8x8), `--compression` (none, zstd), `--quality` (fastest, fast, medium, thorough, exhaustive), `--fps`.

### Convert an existing video file

```sh
tav-cli convert input.mp4 -o output.tav
tav-cli convert input.mov --block-size 8x8 --quality fast -o output.tav
tav-cli convert input.mp4 --size 1920x1080 --fps 30 -o output.tav
```

Auto-detects width, height, fps, and frame count from the source. Supports any format `ffmpeg` can decode (MP4, MOV, ProRes, MKV, image sequences, etc.). Use `--size WxH` to scale and `--fps N` to override the source frame rate.

Requires `ffmpeg` and `ffprobe` in `PATH`. Install from https://ffmpeg.org/

### Inspect a file

```sh
tav-cli inspect video.tav
```

### Validate integrity

```sh
tav-cli validate video.tav
```

### Decode to raw ASTC blocks

```sh
tav-cli decode video.tav -o frames/
```

### Roundtrip test

```sh
tav-cli roundtrip --frames 10 --width 256 --height 256
```

## Playback

`tav-player` is a low-latency Vulkan 1.3 player that uploads each frame's raw ASTC blocks directly into a GPU texture — no CPU ASTC decode. On Jetson AGX Thor (primary target) it uses the native Vulkan driver; on macOS it runs via MoltenVK.

```sh
tav-play /path/to/video.tav
```

For minimum playback latency, encode with `--compression none` — the player `mmap`s the file and does one `memcpy` straight into a persistent Vulkan staging buffer, skipping CPU decompression entirely:

```sh
tav-cli convert input.mp4 --compression none -o playback.tav
tav-play playback.tav
```

Zstd-compressed files also play — the player reuses a scratch buffer via the zero-alloc `decode_frame_into` API. For absolute lowest latency stick with `--compression none`.

### Requirements

- **Jetson / Linux:** `sudo apt install libvulkan1 libvulkan-dev vulkan-tools vulkan-validationlayers glslang-tools`
- **macOS:** LunarG Vulkan SDK from https://vulkan.lunarg.com/ and `brew install glslang`

The player uses `MAILBOX` present mode when available (falls back to `FIFO`), two frames in flight, and Vulkan 1.3 `dynamic_rendering`. Validation layers are enabled automatically in debug builds; pass `--validation` on a release build to opt in.

## File Format

All values are little-endian.

### Header (64 bytes, offset 0)

| Offset | Size | Field |
|--------|------|-------|
| 0 | 4 | Magic: `TAV\0` |
| 4 | 2 | Version (1) |
| 6 | 1 | Pixel format |
| 7 | 1 | Compression |
| 8 | 1 | Colorspace |
| 9 | 1 | Alpha mode |
| 10 | 2 | Flags |
| 12 | 2 | Reserved |
| 14 | 4 | Width |
| 18 | 4 | Height |
| 22 | 4 | Frame count |
| 26 | 4 | FPS numerator |
| 30 | 4 | FPS denominator |
| 34 | 8 | Index offset |
| 42 | 22 | Reserved |

### Frame Data

Frames are stored sequentially after the header. Each frame contains (optionally compressed) ASTC block data.

### Frame Index (at index offset)

Array of 24-byte entries, one per frame:

| Size | Field |
|------|-------|
| 8 | File offset |
| 8 | Compressed size |
| 8 | Uncompressed size |

Followed by a 4-byte CRC32 of the entry data.

### Footer (last 32 bytes)

| Size | Field |
|------|-------|
| 4 | Frame count |
| 8 | Index offset |
| 8 | File size |
| 8 | Reserved |
| 4 | Magic: `TAV\0` |

## Pixel Formats

| Value | Format |
|-------|--------|
| 0x01 | ASTC 4x4 |
| 0x02 | ASTC 5x5 |
| 0x03 | ASTC 6x6 |
| 0x04 | ASTC 8x8 |
| 0x10 | BC7 (parsed but not yet implemented) |

## Feature Flags

```toml
[features]
default = ["cpu-zstd"]
cpu-zstd = ["dep:zstd"]       # CPU ZSTD compression (default)
nvcomp = ["dep:nvcomp-sys"]   # GPU compression via nvCOMP (Linux + CUDA)
```

## Testing

```sh
cargo test --workspace
```

55 tests covering format serialization, CRC validation, color math, padding, compression round-trips, ASTC encode/decode, full encode-decode pipelines, edge cases (1x1, non-aligned dimensions), and corruption detection.

## Platform Notes

- **macOS / general development**: Uses CPU ZSTD fallback. Full functionality except GPU compression.
- **Linux + CUDA + nvCOMP**: Enable the `nvcomp` feature for GPU-accelerated ZSTD and GDeflate compression.

## License

TBD
