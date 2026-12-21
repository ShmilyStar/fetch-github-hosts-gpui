fn main() {
    #[cfg(target_os = "windows")]
    {
        // Embed the original app icon and metadata into the Windows executable.
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon.ico");
        res.set("ProductName", "Fetch Github Hosts");
        res.set("FileDescription", "Fetch Github Hosts");
        res.set("CompanyName", "ShmilyStar");
        res.set("LegalCopyright", "GPL-3.0");
        if let Err(error) = res.compile() {
            println!("cargo:warning=failed to embed Windows icon: {error}");
        }
    }
    println!("cargo:rerun-if-changed=assets/icon.ico");
}
