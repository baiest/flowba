fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("failed to compile Slint UI");

    // Windows: embed the icon and version info in every executable, so
    // Explorer, the taskbar and shortcuts show Flowba's icon.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/icons/flowba.ico");
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icons/flowba.ico")
            .set("ProductName", "Flowba")
            .set("FileDescription", "Flowba")
            .set("CompanyName", "Flowba")
            .set("LegalCopyright", "MIT License");
        res.compile().expect("failed to embed Windows resources");
    }
}
