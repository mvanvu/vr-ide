//! Reads the helper manifests (dev `dist/server/manifest.toml`, committed `server-release.toml`).

fn main() {
    println!("cargo:rerun-if-changed=server-release.toml");
    println!("cargo:rerun-if-changed=build.rs");
}
