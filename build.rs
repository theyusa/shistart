fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "ShiStart");
        res.set(
            "FileDescription",
            "ShiStart — Shizuku, Shizuku+, Dhizuku & ADB Addons Manager",
        );
        res.set("LegalCopyright", "MIT License — theyusa");
        if let Err(e) = res.compile() {
            println!("cargo:warning=Failed to embed Windows icon resource: {e}");
        }
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
