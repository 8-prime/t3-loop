// The dashboard is embedded from web/dist. Make sure the folder exists so the crate
// builds even when the frontend hasn't been built (the server then shows a hint).
fn main() {
    let dist = std::path::Path::new("web/dist");
    if !dist.exists() {
        std::fs::create_dir_all(dist).expect("create web/dist");
    }
    println!("cargo:rerun-if-changed=web/dist");
}
