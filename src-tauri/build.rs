fn main() {
    let windows = tauri_build::WindowsAttributes::new().app_manifest(include_str!("app.manifest"));
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
        .expect("failed to build Tauri resources");

    if std::env::var("TARGET").as_deref() == Ok("x86_64-pc-windows-gnu") {
        // MinGW can add its own RT_MANIFEST after Tauri has compiled ours.
        // Discard only that object's resources, preserving the default linker script.
        let script =
            std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("manifest.ld");
        std::fs::write(
            &script,
            "SECTIONS { /DISCARD/ : { *default-manifest.o(.rsrc) } } INSERT BEFORE .rsrc;",
        )
        .expect("failed to write MinGW manifest linker script");
        println!("cargo:rustc-link-arg=-T{}", script.display());
    }
}
