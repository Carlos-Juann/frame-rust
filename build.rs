fn main() {
    println!("cargo:rerun-if-changed=assets");
    #[cfg(windows)]
    embed_resource::compile("assets/app.rc", embed_resource::NONE)
        .manifest_required()
        .expect("could not compile the Windows resources");
}
