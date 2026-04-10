use std::env;
use std::path::PathBuf;

fn main() {
    let source_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("../../vendor/astc-encoder/Source");

    let source_dir = source_dir
        .canonicalize()
        .expect("Cannot find vendor/astc-encoder/Source — did you init the git submodule?");

    let source_files = [
        "astcenc_averages_and_directions.cpp",
        "astcenc_block_sizes.cpp",
        "astcenc_color_quantize.cpp",
        "astcenc_color_unquantize.cpp",
        "astcenc_compress_symbolic.cpp",
        "astcenc_compute_variance.cpp",
        "astcenc_decompress_symbolic.cpp",
        "astcenc_diagnostic_trace.cpp",
        "astcenc_entry.cpp",
        "astcenc_find_best_partitioning.cpp",
        "astcenc_ideal_endpoints_and_weights.cpp",
        "astcenc_image.cpp",
        "astcenc_integer_sequence.cpp",
        "astcenc_mathlib.cpp",
        "astcenc_mathlib_softfloat.cpp",
        "astcenc_partition_tables.cpp",
        "astcenc_percentile_tables.cpp",
        "astcenc_pick_best_endpoint_format.cpp",
        "astcenc_quantization.cpp",
        "astcenc_symbolic_physical.cpp",
        "astcenc_weight_align.cpp",
        "astcenc_weight_quant_xfer_tables.cpp",
    ];

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++14")
        .include(&source_dir)
        .warnings(false);

    for f in &source_files {
        build.file(source_dir.join(f));
    }

    // ISA selection based on target architecture
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

    match target_arch.as_str() {
        "aarch64" => {
            // ARM: use NEON
            build
                .define("ASTCENC_NEON", "1")
                .define("ASTCENC_SVE", "0")
                .define("ASTCENC_SSE", "0")
                .define("ASTCENC_AVX", "0")
                .define("ASTCENC_POPCNT", "0")
                .define("ASTCENC_F16C", "0");
        }
        "x86_64" => {
            // x86_64: use SSE4.1 as safe default
            build
                .define("ASTCENC_NEON", "0")
                .define("ASTCENC_SVE", "0")
                .define("ASTCENC_SSE", "41")
                .define("ASTCENC_AVX", "0")
                .define("ASTCENC_POPCNT", "1")
                .define("ASTCENC_F16C", "0")
                .define("ASTCENC_X86_GATHERS", "0")
                .flag("-msse4.1")
                .flag("-mpopcnt");
        }
        _ => {
            // Fallback: no SIMD
            build
                .define("ASTCENC_NEON", "0")
                .define("ASTCENC_SVE", "0")
                .define("ASTCENC_SSE", "0")
                .define("ASTCENC_AVX", "0")
                .define("ASTCENC_POPCNT", "0")
                .define("ASTCENC_F16C", "0");
        }
    }

    // Link C++ stdlib
    if target_os == "macos" {
        println!("cargo:rustc-link-lib=c++");
    } else {
        println!("cargo:rustc-link-lib=stdc++");
    }

    build.compile("astcenc");

    // Generate bindings
    let bindings = bindgen::Builder::default()
        .header(
            PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap())
                .join("wrapper.h")
                .to_string_lossy()
                .to_string(),
        )
        .clang_arg(format!("-I{}", source_dir.display()))
        .clang_arg("-x")
        .clang_arg("c++")
        .clang_arg("-std=c++14")
        .allowlist_function("astcenc_.*")
        .allowlist_type("astcenc_.*")
        .allowlist_var("ASTCENC_.*")
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()))
        .generate()
        .expect("Failed to generate astcenc bindings");

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings
        .write_to_file(out_dir.join("bindings.rs"))
        .expect("Failed to write bindings");
}
