fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || std::env::var_os("CARGO_FEATURE_DESKTOP").is_none()
    {
        return;
    }

    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/monitor-rs.ico");
    embed_resource::compile_for("app.rc", ["monitor-rs"], embed_resource::NONE)
        .manifest_optional()
        .expect("compile the Windows application icon");
}
