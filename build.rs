use std::{path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // The ONNX Runtime Core ML backend uses @available. rustc links with -nodefaultlibs,
    // so add the Apple Clang runtime providing __isPlatformVersionAtLeast.
    let output = Command::new("xcrun")
        .args(["clang", "-print-resource-dir"])
        .output()
        .expect("Install Xcode Command Line Tools");
    assert!(output.status.success(), "Cannot locate Apple Clang");
    let dir = String::from_utf8(output.stdout).unwrap();
    let lib = PathBuf::from(dir.trim()).join("lib/darwin/libclang_rt.osx.a");
    assert!(lib.is_file(), "Missing {}", lib.display());
    println!("cargo:rustc-link-arg={}", lib.display());
}
