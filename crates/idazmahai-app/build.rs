//! Gives the Windows program its icon. Does nothing on other systems.

fn main() {
    println!("cargo:rerun-if-changed=assets/app/idazmahai.rc");
    println!("cargo:rerun-if-changed=assets/app/idazmahai.ico");
    if let Err(e) = embed_resource::compile("assets/app/idazmahai.rc", embed_resource::NONE).manifest_required() {
        println!("cargo:warning=the program has no icon: {e}");
    }
}
