fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=assets/windows.rc");
        println!("cargo:rerun-if-changed=assets/tideport.ico");
        let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
        let version = env!("CARGO_PKG_VERSION");
        let numbers = concat!(
            env!("CARGO_PKG_VERSION_MAJOR"),
            ",",
            env!("CARGO_PKG_VERSION_MINOR"),
            ",",
            env!("CARGO_PKG_VERSION_PATCH"),
            ",0"
        );
        std::fs::write(
            out.join("tideport_version.h"),
            format!("#define TP_VERSION {numbers}\n#define TP_VERSION_TEXT \"{version}\"\n"),
        )
        .expect("Unable to write Windows version header");
        embed_resource::compile("assets/windows.rc", embed_resource::NONE)
            .manifest_required()
            .expect("Unable to embed Tideport icon");
    }
}
