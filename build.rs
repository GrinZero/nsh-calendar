fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os != "ios" && target_os != "macos" {
        return;
    }

    println!("cargo:rerun-if-changed=native/apple/CalendarNative.m");

    cc::Build::new()
        .file("native/apple/CalendarNative.m")
        .flag("-fobjc-arc")
        .flag("-fblocks")
        .flag("-Wall")
        .flag("-Wextra")
        .compile("nsh_calendar_apple");

    println!("cargo:rustc-link-lib=framework=EventKit");
    println!("cargo:rustc-link-lib=framework=Foundation");
    println!("cargo:rustc-link-lib=framework=CoreGraphics");
    if target_os == "ios" {
        println!("cargo:rustc-link-lib=framework=UIKit");
    } else {
        println!("cargo:rustc-link-lib=framework=AppKit");
    }
}
