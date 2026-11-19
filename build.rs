//! Compiles the Slint UI (`ui/*.slint`) into Rust code at build time.

fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint UI failed to compile");

    // Give Utter.exe its icon in Explorer, the taskbar and Alt+Tab.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=ui/icons/app.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("ui/icons/app.ico");
        res.compile().expect("couldn't embed the Windows icon");
    }

    // Speaker detection: load the sherpa-onnx DLL only when it's first used,
    // so Utter.exe still starts on a computer without it.
    if std::env::var_os("CARGO_FEATURE_SPEAKERS").is_some()
        && std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
    {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:sherpa-onnx-c-api.dll");
        println!("cargo:rustc-link-lib=delayimp");
    }
}
