fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.ico");
    embed_resource::compile("app.rc", embed_resource::NONE).manifest_optional().unwrap(); // icon only
    println!("cargo:rerun-if-changed=launcher.rc");
    println!("cargo:rerun-if-changed=launcher.manifest");
    embed_resource::compile_for("launcher.rc", ["rs-launcher"], embed_resource::NONE).manifest_required().unwrap();
}
