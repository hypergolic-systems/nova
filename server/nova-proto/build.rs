use std::path::PathBuf;

fn main() {
    let root = PathBuf::from("../../proto");
    let files = ["nova.proto", "nova_control.proto", "nova_topics.proto", "nova_debug.proto", "nova_realtime.proto", "nova_journal.proto"].map(|f| root.join(f));
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let descriptors = out.join("descriptors.bin");
    prost_build::Config::new()
        // Maps in key order: the same message is the same bytes (the
        // server core is deterministic).
        .btree_map(["."])
        .file_descriptor_set_path(&descriptors)
        .compile_protos(&files, &[&root])
        .expect("compile proto/*.proto");

    // The `json` feature: serde impls in protobuf's JSON mapping, written to
    // `<package>.serde.rs` beside prost's output and included by lib.rs.
    if std::env::var_os("CARGO_FEATURE_JSON").is_some() {
        let set = std::fs::read(&descriptors).expect("read the descriptor set");
        pbjson_build::Builder::new()
            .register_descriptors(&set)
            .expect("register descriptors")
            .preserve_proto_field_names()
            .btree_map(["."])
            // Default values printed too: a debugging tool shows `false` and 0.
            .emit_fields()
            .build(&[".nova"])
            .expect("generate serde impls");
    }
}
