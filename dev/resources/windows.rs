//! Windows application identity shared by the game and launcher build scripts.

fn main() {
    println!("cargo:rerun-if-changed=../../dev/resources/windows.rs");
    println!("cargo:rerun-if-changed=../../dev/resources/cyrus.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let name = std::env::var("CARGO_PKG_NAME").expect("Cargo supplies the package name");
    let version = std::env::var("CARGO_PKG_VERSION").expect("Cargo supplies the version");
    let numeric = version
        .split('.')
        .take(3)
        .map(|part| {
            part.parse::<u64>()
                .expect("workspace uses numeric versions")
        })
        .fold(0, |result, part| (result << 16) | part)
        << 16;
    let launcher = name == "cyrus-launcher";
    let description = if launcher {
        "Cyrus Launcher"
    } else {
        "The Elder Scrolls Adventures: Redguard (Cyrus)"
    };
    let mut resource = winresource::WindowsResource::new();
    resource
        .set("CompanyName", "Cyrus contributors")
        .set("FileDescription", description)
        .set("FileVersion", &version)
        .set("InternalName", &name)
        .set("OriginalFilename", &format!("{name}.exe"))
        .set("ProductName", "Cyrus")
        .set("ProductVersion", &version)
        .set("LegalCopyright", "Cyrus contributors. MIT License.")
        .set_version_info(winresource::VersionInfo::FILEVERSION, numeric)
        .set_version_info(winresource::VersionInfo::PRODUCTVERSION, numeric);
    if launcher {
        resource.set_icon("../../dev/resources/cyrus.ico");
    }
    resource
        .compile()
        .expect("compile Windows application metadata");
}
