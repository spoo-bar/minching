fn main() {
    println!("cargo:rerun-if-changed=assets/minching.manifest");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let root = std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{root}\\assets\\minching.manifest");
        println!("cargo:rerun-if-changed=assets/minching.ico");
        embed_resource::compile("assets/minching.rc", embed_resource::NONE)
            .manifest_required()
            .expect("assets/minching.rc compiles");
    }
}
