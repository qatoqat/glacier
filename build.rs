// Release links go through link/cc-order.sh (.cargo/config.toml), which reads the code layout in
// link/hot-functions.txt: relink when either changes.
fn main() {
    println!("cargo:rerun-if-changed=link/hot-functions.txt");
    println!("cargo:rerun-if-changed=link/cc-order.sh");
}
