use flate2::write::GzEncoder;
use flate2::Compression;
use std::env;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let payload_path = env::var("LUMA_PAYLOAD_EXE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| manifest_dir.join("..").join("target").join("release").join("luma-rgb.exe"));

    println!("cargo:rerun-if-env-changed=LUMA_PAYLOAD_EXE");
    println!("cargo:rerun-if-changed={}", payload_path.display());

    if !payload_path.exists() {
        panic!(
            "Release payload not found at '{}'. Build `cargo build --release` first before building LumaRGB-Setup.",
            payload_path.display()
        );
    }

    let raw = fs::read(&payload_path).expect("failed to read luma-rgb.exe payload");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    let out_gz = out_dir.join("luma-rgb.exe.gz");

    let mut enc = GzEncoder::new(File::create(&out_gz).expect("create payload gz"), Compression::best());
    enc.write_all(&raw).expect("compress payload");
    enc.finish().expect("finish gzip");

    let gz_len = fs::metadata(&out_gz).map(|m| m.len()).unwrap_or(0);
    let _ = writeln!(
        io::stderr(),
        "Embedded luma-rgb.exe: {} bytes -> {} bytes gzip",
        raw.len(),
        gz_len
    );
}
