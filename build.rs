#[cfg(windows)]
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=packaging/windows/marktype.rc");
    println!("cargo:rerun-if-changed=assets/icons/marktype.ico");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var_os("CARGO_FEATURE_DESKTOP").is_some()
    {
        embed_resource::compile_for(
            "packaging/windows/marktype.rc",
            ["marktype"],
            embed_resource::ParamsIncludeDirs(["assets/icons"]),
        )
        .manifest_required()
        .unwrap();
    }
}

#[cfg(not(windows))]
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
}
