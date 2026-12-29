// Contract codegen without protoc: protox (pure Rust) compiles the .proto
// files to a FileDescriptorSet, and connectrpc-build reads that set.
use std::path::PathBuf;

const FILES: &[&str] = &["brig/worker/v1/worker.proto", "brig/host/v1/host.proto"];

fn main() {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    println!("cargo:rerun-if-changed=proto");

    let mut compiler = protox::Compiler::new(["proto"]).expect("include path");
    compiler.include_imports(true).include_source_info(true);
    compiler.open_files(FILES).unwrap_or_else(|e| panic!("protox: {e:?}"));
    let fds = out.join("brig.fds.bin");
    std::fs::write(&fds, compiler.encode_file_descriptor_set()).unwrap();

    connectrpc_build::Config::new()
        .descriptor_set(&fds)
        // With a precompiled set these are names inside the set, not paths.
        .files(FILES)
        // Binary protobuf only: no serde derives on the message types.
        .generate_json(false)
        .include_file("_connectrpc.rs")
        .compile()
        .unwrap();
}
