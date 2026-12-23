fn main() {
    #[cfg(windows)]
    {
        let version = format!("{}.0", env!("CARGO_PKG_VERSION"));
        tauri_winres::WindowsResource::new()
            .set("ProductName", "AsePoly GPU Renderer")
            .set("FileDescription", "AsePoly GPU Renderer")
            .set("CompanyName", "AsePoly")
            .set("OriginalFilename", "model3d-gpu.exe")
            .set("InternalName", "model3d-gpu")
            .set("LegalCopyright", "Copyright (c) 2026 AsePoly")
            .set("ProductVersion", &version)
            .set("FileVersion", &version)
            .compile()
            .expect("Could not embed the Windows version resource");
    }
}
