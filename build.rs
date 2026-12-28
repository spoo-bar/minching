use std::path::Path;

fn main() {
    println!("cargo:rerun-if-changed=assets/minching.manifest");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let root = std::env::var("CARGO_MANIFEST_DIR").expect("set by cargo");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{root}\\assets\\minching.manifest");
        println!("cargo:rerun-if-changed=assets/minching.ico");
        let out = std::env::var("OUT_DIR").expect("set by cargo");
        let file = Path::new(&out).join("minching.rc");
        std::fs::write(
            &file,
            resources(&Path::new(&root).join("assets/minching.ico")),
        )
        .expect("the build folder is writable");
        embed_resource::compile(&file, embed_resource::NONE)
            .manifest_required()
            .expect("the resources compile");
    }
}

/// The icon, and the name that Windows shows for the exe, such as under "Open with".
fn resources(icon: &Path) -> String {
    let icon = icon.display().to_string().replace('\\', "\\\\");
    let version = env!("CARGO_PKG_VERSION");
    let numbers = [
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
        "0",
    ]
    .join(",");
    format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers}
PRODUCTVERSION {numbers}
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Minching"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "minching"
      VALUE "OriginalFilename", "minching.exe"
      VALUE "ProductName", "Minching"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}
