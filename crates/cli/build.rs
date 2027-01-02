fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // Load Vulkan only when Hy-MT3 is used, so that the program also starts on computers without it.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:vulkan-1.dll");
        println!("cargo:rustc-link-arg-bins=delayimp.lib");
    }
}
