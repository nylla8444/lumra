#[path = "../tools/version.rs"]
mod version;

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rerun-if-changed=../tools/version.rs");
    println!("cargo:rerun-if-changed=setup.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bins=/MANIFESTINPUT:{dir}\\setup.manifest");
    println!("cargo:rustc-link-arg-bins=/MANIFESTUAC:NO");
    version::put("bins", "lumra-setup.exe", "Lumra Setup", Some("../assets/lumra.ico"));
}
