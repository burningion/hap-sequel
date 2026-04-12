//! Compile GLSL shaders to SPIR-V via `glslangValidator` at build time.
//! Outputs land in `$OUT_DIR` and are loaded via `include_bytes!` in src/vulkan/renderer.rs.
//! Requires `glslangValidator` in PATH (install with `apt install glslang-tools` on Linux,
//! `brew install glslang` on macOS).

use std::path::PathBuf;
use std::process::Command;

fn main() {
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let manifest_dir =
        PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let shaders_dir = manifest_dir.join("shaders");

    for (src_name, stage) in [
        ("fullscreen.vert", "vert"),
        ("fullscreen.frag", "frag"),
        ("quad.vert", "vert"),
    ] {
        let src = shaders_dir.join(src_name);
        let out = out_dir.join(format!("{}.spv", src_name));

        println!("cargo:rerun-if-changed={}", src.display());

        let status = Command::new("glslangValidator")
            .arg("-V")
            .arg("-S")
            .arg(stage)
            .arg(&src)
            .arg("-o")
            .arg(&out)
            .status();

        match status {
            Ok(s) if s.success() => {}
            Ok(s) => panic!("glslangValidator failed for {} (exit {})", src_name, s),
            Err(e) => panic!(
                "could not run glslangValidator for {} — install glslang-tools (Linux) or glslang (brew): {}",
                src_name, e
            ),
        }
    }
}
