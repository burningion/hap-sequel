// nvcomp-sys: FFI bindings to NVIDIA nvCOMP
// This crate requires Linux + CUDA. On other platforms, it provides no bindings.
//
// Build will succeed on all platforms but bindings are only generated on Linux.
// Bindings would be included here via:
//   include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
// when built on Linux with CUDA available.
