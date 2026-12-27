fn main() {
    println!("cargo:rerun-if-changed=assets/bobamanager.ico");
    println!("cargo:rerun-if-changed=assets/app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/bobamanager.ico")
            .set("FileDescription", "bobamanager")
            .set("ProductName", "bobamanager")
            .set_manifest_file("assets/app.manifest");
        r.compile().expect("embed icon and manifest");
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            // Look for Windows' libraries in Windows' folder only, never next
            // to the exe, since that sits in Downloads and may run as admin.
            println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        }
    }
}
