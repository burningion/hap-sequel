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

        // CUDA toolkit installed via apt or JetPack — probe standard paths.
        if let Ok(cuda_path) = std::env::var("CUDA_PATH") {
            println!("cargo:rustc-link-search=native={}/lib64", cuda_path);
            println!("cargo:rustc-link-search=native={}/lib", cuda_path);
        } else {
            // JetPack / manual installs land in /usr/local/cuda*/
            for entry in std::fs::read_dir("/usr/local").into_iter().flatten() {
                if let Ok(e) = entry {
                    let name = e.file_name();
                    if name.to_string_lossy().starts_with("cuda") {
                        let lib64 = e.path().join("lib64");
                        if lib64.is_dir() {
                            println!("cargo:rustc-link-search=native={}", lib64.display());
                        }
                        let targets_lib = e.path().join("targets/sbsa-linux/lib");
                        if targets_lib.is_dir() {
                            println!("cargo:rustc-link-search=native={}", targets_lib.display());
                        }
                    }
                }
            }
        }

        println!("cargo:rustc-link-lib=nvcomp");
        println!("cargo:rustc-link-lib=cudart");
    }
}
