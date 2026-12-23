//! Puts the icon into the program file.
//!
//! `icon/app.o` is made from `icon/app.rc`, inside the `icon` folder: `windres app.rc -O coff -o app.o`

fn main() {
    println!("cargo:rerun-if-changed=icon/app.o");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        println!("cargo:rustc-link-arg-bins={}/icon/app.o", std::env::var("CARGO_MANIFEST_DIR").unwrap());
    }
}
