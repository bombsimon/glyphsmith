const PROTO_FILE: &str = "proto/project.proto";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed={PROTO_FILE}");

    let file_descriptors = protox::compile([PROTO_FILE], ["proto"])?;

    prost_build::Config::new()
        // Sorted maps keep encoded files stable between saves.
        .btree_map(["."])
        // Font files can be megabytes and projects are cloned on every rebuild, so they're shared.
        .bytes([".FontResource.font"])
        .compile_fds(file_descriptors)?;

    Ok(())
}
