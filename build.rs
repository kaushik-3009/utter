//! Compiles the Slint UI (`ui/*.slint`) into Rust code at build time.

fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint UI failed to compile");
}
