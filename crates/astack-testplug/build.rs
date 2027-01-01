//! Gives the plug-in and the library that installs it the same mark: the folder
//! of this build, which has cargo's hash of the package in its name.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let folder = std::env::var("OUT_DIR").unwrap_or_default();
    println!("cargo::rustc-env=ASTACK_TESTPLUG_FOLDER={folder}");
    println!("cargo::rustc-env=ASTACK_TESTPLUG_BUILD=astack-testplug built in {folder}");
}
