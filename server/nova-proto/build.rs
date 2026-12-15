use std::path::PathBuf;

fn main() {
    let root = PathBuf::from("../../proto");
    let files = ["nova.proto", "nova_control.proto", "nova_topics.proto", "nova_debug.proto"].map(|f| root.join(f));
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
    }
    prost_build::Config::new()
        .compile_protos(&files, &[&root])
        .expect("compile proto/*.proto");
}
