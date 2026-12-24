//! The icon and the details Windows shows of the program. Elsewhere there is nothing to do.
use std::{env, fs, path::Path};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=../../assets/pr00fview.ico");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let var = |name: &str| env::var(name).expect("set by Cargo");
    let icon = Path::new(&var("CARGO_MANIFEST_DIR")).join("../../assets/pr00fview.ico");
    let icon = icon.to_str().expect("a path in Unicode").replace('\\', "/");
    let version = var("CARGO_PKG_VERSION");
    let numbers = ["MAJOR", "MINOR", "PATCH"].map(|n| var(&format!("CARGO_PKG_VERSION_{n}")));
    let numbers = numbers.join(",");
    // GPUI takes the icon of its windows from the first resource.
    let script = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numbers},0
PRODUCTVERSION {numbers},0
FILEOS 0x40004
FILETYPE 0x1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "Pr00fview"
      VALUE "ProductName", "Pr00fview"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "InternalName", "pr00fview"
      VALUE "OriginalFilename", "pr00fview.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x0409, 0x04B0
  END
END
"#
    );
    let path = Path::new(&var("OUT_DIR")).join("pr00fview.rc");
    fs::write(&path, script).expect("the resource script");
    embed_resource::compile(&path, embed_resource::NONE)
        .manifest_required()
        .expect("the resources of the program");
}
