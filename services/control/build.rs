use std::{env, fs, path::PathBuf};
fn main() {
    let dist = PathBuf::from("../../apps/admin/dist");
    println!("cargo:rerun-if-changed=../../apps/admin/dist");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for (name, fallback) in [
        (
            "index.html",
            "Build apps/admin first (npm ci && npm run build).",
        ),
        ("admin.js", ""),
        ("admin.css", ""),
    ] {
        let path = dist.join(name);
        if path.exists() {
            fs::copy(path, out.join(name)).unwrap();
        } else {
            fs::write(out.join(name), fallback).unwrap();
        }
    }
}
