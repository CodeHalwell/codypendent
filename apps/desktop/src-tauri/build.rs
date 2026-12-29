fn main() {
    #[cfg(all(feature = "app", target_os = "macos"))]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let source = "src/studio/browser.m";
        println!("cargo:rerun-if-changed={source}");
        println!("cargo:rerun-if-changed=src/workspace_files/pdf.m");
        println!("cargo:rerun-if-changed=src/companion/window.m");
        cc::Build::new()
            .file(source)
            .file("src/companion/window.m")
            .file("src/workspace_files/pdf.m")
            .flag("-fobjc-arc")
            .compile("browser");
        println!("cargo:rustc-link-lib=framework=WebKit");
        println!("cargo:rustc-link-lib=framework=CoreGraphics");
        // The CLI fallback remains available on pre-ScreenCaptureKit systems.
        println!("cargo:rustc-link-arg=-Wl,-weak_framework,ScreenCaptureKit");
        println!("cargo:rustc-link-lib=framework=AppKit");
    }
    #[cfg(feature = "app")]
    tauri_build::build();
}
