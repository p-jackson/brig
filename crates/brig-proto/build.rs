use std::error::Error;
use std::path::PathBuf;
use std::{env, fs};

use prost::Message;

const FILES: [&str; 2] = ["brig/host/v1/host.proto", "brig/worker/v1/worker.proto"];

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=proto");
    let output = PathBuf::from(env::var_os("OUT_DIR").ok_or("OUT_DIR is not set")?);
    let descriptors = protox::compile(FILES, ["proto"])?;
    fs::write(output.join("descriptors.bin"), descriptors.encode_to_vec())?;

    tonic_prost_build::configure()
        .build_client(false)
        .codec_path("crate::StrictCodec")
        .compile_fds(descriptors.clone())?;

    let clients = output.join("clients");
    fs::create_dir_all(&clients)?;
    tonic_prost_build::configure()
        .build_server(false)
        .extern_path(".brig.host.v1", "crate::host")
        .extern_path(".brig.worker.v1", "crate::worker")
        .out_dir(clients)
        .compile_fds(descriptors)?;
    Ok(())
}
