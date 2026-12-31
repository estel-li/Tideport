fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/windows.rc");
        println!("cargo:rerun-if-changed=assets/tideport.ico");
        embed_resource::compile("assets/windows.rc", embed_resource::NONE)
            .manifest_required()
            .expect("Unable to embed Tideport icon");
    }
}
