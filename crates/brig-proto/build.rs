use std::error::Error;
use std::path::PathBuf;
use std::{env, fs};

use prost::Message;

const FILES: [&str; 2] = ["brig/host/v1/host.proto", "brig/worker/v1/worker.proto"];
const WORKER_PACKAGE: &str = "brig.worker.v1";

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo::rerun-if-changed=proto");
    let output = PathBuf::from(env::var_os("OUT_DIR").ok_or("OUT_DIR is not set")?);
    let descriptors = protox::compile(FILES, ["proto"])?;
    fs::write(output.join("descriptors.bin"), descriptors.encode_to_vec())?;

    let worker_calls: Vec<(String, &str)> = descriptors
        .file
        .iter()
        .filter(|file| file.package() == WORKER_PACKAGE)
        .flat_map(|file| &file.service)
        .flat_map(|service| {
            let methods = service.method.iter();
            methods.map(|method| {
                let name = method.name();
                (format!("/{WORKER_PACKAGE}.{}/{name}", service.name()), name)
            })
        })
        .collect();
    fs::write(output.join("worker_calls.rs"), format!("&{worker_calls:?}"))?;

    tonic_prost_build::configure()
        .build_client(false)
        .generate_default_stubs(true)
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
