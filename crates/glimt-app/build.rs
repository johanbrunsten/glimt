//! Embeds the Windows icon, manifest and version info. No-op elsewhere.

fn main() {
    println!("cargo:rerun-if-changed=glimt.rc");
    println!("cargo:rerun-if-changed=../../assets/icon/glimt.ico");
    println!("cargo:rerun-if-changed=../../packaging/windows/glimt.exe.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        if let Err(e) =
            embed_resource::compile("glimt.rc", embed_resource::NONE).manifest_required()
        {
            panic!("failed to embed Windows resources: {e}");
        }
    }
}
