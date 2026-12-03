//! Rebuild the package when its embedded migration set changes.
fn main() {
    println!("cargo::rerun-if-changed=database/migrations");
}
