fn main() {
    // rustc generates the export .def for cdylib. No client links its import library.
    println!("cargo:rustc-cdylib-link-arg=/IGNORE:4104");
}
