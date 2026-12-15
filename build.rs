fn main() -> std::io::Result<()> {
    println!("cargo:rerun-if-changed=assets/Keyglide.ico");
    winresource::WindowsResource::new()
        .set_icon("assets/Keyglide.ico")
        .set("ProductName", "Keyglide")
        .set("FileDescription", "Keyglide - Caps Lock and Escape remapper")
        .set("OriginalFilename", "Keyglide.exe")
        .compile()
}
