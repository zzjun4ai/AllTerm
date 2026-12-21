fn main() {
    println!("cargo:rerun-if-changed=../../assets/icon-0.3.0.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let numeric = format!("{},0", version.replace('.', ","));
    let icon = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap())
        .join("../../assets/icon-0.3.0.ico").to_string_lossy().replace('\\', "/");
    let rc = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("allterm.rc");
    std::fs::write(&rc, format!(r#"
1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
FILEOS 0x40004
FILETYPE 1
BEGIN
 BLOCK "StringFileInfo"
 BEGIN
  BLOCK "040904B0"
  BEGIN
   VALUE "ProductName", "AllTerm"
   VALUE "FileDescription", "AllTerm Native Workspace"
   VALUE "FileVersion", "{version}"
   VALUE "ProductVersion", "{version}"
   VALUE "OriginalFilename", "AllTerm.exe"
  END
 END
 BLOCK "VarFileInfo"
 BEGIN
  VALUE "Translation", 0x0409, 1200
 END
END
"#)).unwrap();
    embed_resource::compile(rc, embed_resource::NONE).manifest_required().unwrap();
}
