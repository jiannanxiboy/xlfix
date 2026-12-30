fn main() {
    let source = "../excel/desktop/src/main.rs";
    println!("cargo:rerun-if-changed={source}");
    let desktop = std::fs::read_to_string(source).unwrap();
    let (_, shared) = desktop
        .split_once("mod ui;")
        .expect("check the desktop entry point");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out.join("diagnostics.rs"), shared).unwrap();

    #[cfg(not(feature = "gp"))]
    {
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'"
        );
    }
    #[cfg(any(feature = "femto", feature = "skia"))]
    slint_build::compile_with_config(
        "ui/window.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent-light".into()),
    )
    .unwrap();
}
