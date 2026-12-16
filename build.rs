use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    println!("cargo:rerun-if-changed=assets/app.manifest.admin");
    println!("cargo:rerun-if-changed=assets/app.manifest.user");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest = if env::var("PROFILE").as_deref() == Ok("release") { "app.manifest.admin" } else { "app.manifest.user" };
    let root = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let esc = |p: PathBuf| p.to_string_lossy().replace('\\', "/");
    let rc = format!(
        "1 ICON \"{}\"\n1 24 \"{}\"\n",
        esc(root.join("assets/icon.ico")),
        esc(root.join("assets").join(manifest))
    );
    let rc_path = out.join("rescueforge.rc");
    fs::write(&rc_path, rc).unwrap();
    embed_resource::compile(&rc_path, embed_resource::NONE).manifest_optional().unwrap();
}
