// rust-embed requires its folder to exist at compile time; create an empty one
// so backend-only builds work before the frontend has been built.
fn main() {
    let _ = std::fs::create_dir_all("../frontend/dist");
    println!("cargo:rerun-if-changed=../frontend/dist");
}
