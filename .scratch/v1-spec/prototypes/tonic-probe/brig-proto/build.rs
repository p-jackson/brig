// Contract codegen without protoc: protox (pure Rust) compiles the .proto
// files to a prost_types::FileDescriptorSet, which tonic-prost-build takes
// directly (no descriptor file on disk, no PROTOC variable).
const FILES: &[&str] =
    &["brig/worker/v1/worker.proto", "brig/host/v1/host.proto", "probe/v1/canon.proto"];

fn main() {
    println!("cargo:rerun-if-changed=proto");
    let fds = protox::compile(FILES, ["proto"]).unwrap_or_else(|e| panic!("protox: {e:?}"));
    tonic_prost_build::configure()
        // Every generated method (client and server) builds this codec
        // instead of tonic_prost::ProstCodec. See src/strict.rs.
        .codec_path("crate::strict::StrictCodec")
        // prost's default map type is HashMap. One probe field is generated
        // as a BTreeMap to compare the two under the strict codec.
        .btree_map(".probe.v1.Canon.sorted_labels")
        .include_file("_brig.rs")
        .compile_fds(fds)
        .unwrap();
}
