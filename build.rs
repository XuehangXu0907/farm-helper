//! Puts the icon into the program file, and the lines that tell Windows what the program is and which rights it needs.
//! Virus scanners that do not know a program trust it less without them.

fn main() {
    println!("cargo:rerun-if-changed=icon");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if msvc {
        // As much as the GNU linker gives to the first thread. The one of Visual Studio gives half of it.
        println!("cargo:rustc-link-arg-bins=/STACK:2097152");
    }
    let made = winresource::WindowsResource::new()
        .set_language(0x0409) // English
        .set("ProductName", "Farm Helper")
        .set("FileDescription", "Farm Helper")
        .set("CompanyName", "XuehangXu0907")
        .set("LegalCopyright", "Copyright (c) 2026 XuehangXu0907, MIT License")
        .set("InternalName", "farm-helper")
        .set("OriginalFilename", "FarmHelper.exe")
        .set_icon("icon/app.ico")
        .set_manifest_file("icon/app.manifest")
        .compile();
    if let Err(error) = made {
        // The GNU toolchain works without `windres`, so only the icon is needed then. `icon/app.o` is made from `icon/app.rc`,
        // inside the `icon` folder: `windres app.rc -O coff -o app.o`
        assert!(!msvc, "the details of the program could not be made: {error}");
        println!("cargo:warning=No windres was found: the program gets its icon, but no name and version ({error})");
        println!("cargo:rustc-link-arg-bins={}/icon/app.o", std::env::var("CARGO_MANIFEST_DIR").unwrap());
    }
}
