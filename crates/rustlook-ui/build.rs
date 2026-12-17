//! Puts the logo in `rustlook.exe` on Windows, as the icon resource GPUI gives the window.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/logo/rustlook.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut resource = winresource::WindowsResource::new();
        // Resource 1 is the icon GPUI loads for its windows.
        resource.set_icon_with_id("../../assets/logo/rustlook.ico", "1");
        resource
            .compile()
            .expect("the icon of rustlook.exe is compiled in");
    }
}
