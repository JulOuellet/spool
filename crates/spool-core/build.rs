fn main() {
    // Migrations are embedded at compile time, so rebuild when one is added.
    println!("cargo:rerun-if-changed=migrations");
}
