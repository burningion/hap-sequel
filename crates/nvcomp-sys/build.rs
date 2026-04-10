fn main() {
    // nvCOMP is only available on Linux with CUDA.
    // On other platforms, this crate compiles as an empty shell.
    #[cfg(target_os = "linux")]
    {
        // Look for nvCOMP in standard paths
        if let Ok(nvcomp_path) = std::env::var("NVCOMP_PATH") {
            println!("cargo:rustc-link-search=native={}/lib", nvcomp_path);
        } else {
            println!("cargo:rustc-link-search=native=/usr/local/lib");
            println!("cargo:rustc-link-search=native=/usr/lib/x86_64-linux-gnu");
        }

        println!("cargo:rustc-link-lib=nvcomp");
        println!("cargo:rustc-link-lib=cudart");
    }
}
