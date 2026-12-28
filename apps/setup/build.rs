fn main() {
    println!("cargo:rerun-if-changed=icons/icon.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icons/icon.ico");
        res.set("ProductName", "Fraglink");
        res.set("FileDescription", "Fraglink Setup");
        res.set("OriginalFilename", "FraglinkSetup.exe");
        res.set("LegalCopyright", "© 2026 Lucrona. All rights reserved.");
        res.set("CompanyName", "Lucrona");
        // File/Product version come from the crate version via winresource.
        res.compile().expect("embed Windows version info and icon");
    }
}
