use std::env;

fn main() {
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "macos" {
        for framework in [
            "AppKit",
            "Foundation",
            "CoreFoundation",
            "CoreGraphics",
            "CoreText",
            "CoreVideo",
            "ImageIO",
            "IOSurface",
            "QuartzCore",
            "Metal",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        println!("cargo:rustc-link-lib=objc");
    }
}
