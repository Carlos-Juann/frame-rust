fn main() {
    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=assets/app.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app.ico");
        res.set("ProductName", "frame-rust");
        // The fork shows `3.4.0+1` as `3.4.0.1`.
        let version = env!("CARGO_PKG_VERSION").replace('+', ".");
        res.set("FileVersion", &version);
        res.set("ProductVersion", &version);
        res.set("CompanyName", "frame-rust Contributors");
        res.set("OriginalFilename", "frame-rust.exe");
        res.set("LegalCopyright", "GPL-3.0-only, frame-rust Contributors");
        res.set(
            "FileDescription",
            "frame-rust — Windows Live Wallpaper Engine",
        );
        if let Err(err) = res.compile() {
            println!("cargo:warning=winresource skipped: {err}");
        }
    }
}
