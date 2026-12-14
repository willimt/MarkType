#[cfg(windows)]
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=packaging/windows/marktype.rc");
    println!("cargo:rerun-if-changed=assets/icons/marktype.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var_os("CARGO_FEATURE_DESKTOP").is_some()
    {
        println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
        let ver_str = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".into());
        let ver_major = std::env::var("CARGO_PKG_VERSION_MAJOR").unwrap_or_else(|_| "0".into());
        let ver_minor = std::env::var("CARGO_PKG_VERSION_MINOR").unwrap_or_else(|_| "1".into());
        let ver_patch = std::env::var("CARGO_PKG_VERSION_PATCH").unwrap_or_else(|_| "0".into());
        let out_dir = std::env::var("OUT_DIR").unwrap();
        let header_path = std::path::Path::new(&out_dir).join("version_gen.h");
        let header = format!(
            "#define MT_VER_MAJOR {ver_major}\n\
             #define MT_VER_MINOR {ver_minor}\n\
             #define MT_VER_PATCH {ver_patch}\n\
             #define MT_VER_STR \"{ver_str}\"\n"
        );
        std::fs::write(&header_path, header).unwrap();

        embed_resource::compile_for(
            "packaging/windows/marktype.rc",
            ["marktype"],
            embed_resource::ParamsIncludeDirs(["assets/icons", out_dir.as_str()]),
        )
        .manifest_required()
        .unwrap();
    }
}

#[cfg(not(windows))]
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
}
