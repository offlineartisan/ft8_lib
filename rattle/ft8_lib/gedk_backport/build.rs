use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_RATTLE");
    if env::var_os("CARGO_FEATURE_RATTLE").is_none() {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo_root = manifest_dir
        .join("../../..")
        .canonicalize()
        .expect("resolve repo root");
    let proto_dir = repo_root.join("prototypes");
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());

    for rel in [
        "ft8_lib/BUILD.bazel",
        "ft8_lib/src/lib.rt",
        "ft8_lib/proofs/Lib.antt",
        "ft8_lib/base/BUILD.bazel",
        "ft8_lib/base/src/lib.rt",
        "ft8_lib/base/specs/Lib.antt",
        "ft8_lib/base/proofs/Lib.antt",
        "ft8_lib/base/proofs/Invariants.antt",
        "ft8_lib/base/proofs/Ft8Theorems.antt",
        "ft8_lib/opt/BUILD.bazel",
        "ft8_lib/opt/src/lib.rt",
        "ft8_lib/opt/specs/Lib.antt",
        "ft8_lib/opt/proofs/Lib.antt",
        "ft8_lib/opt/proofs/Invariants.antt",
        "ft8_lib/opt/proofs/Ft8OptTheorems.antt",
    ] {
        println!("cargo:rerun-if-changed={}", proto_dir.join(rel).display());
    }

    let status = Command::new("bazel")
        .current_dir(&proto_dir)
        .args([
            "build",
            "//ft8_lib:ft8_lib_bridge",
            "//ft8_lib:libft8_lib_rattle.so",
        ])
        .status()
        .expect("invoke bazel build for ft8_lib Rattle library");
    assert!(
        status.success(),
        "bazel build //ft8_lib:ft8_lib_bridge //ft8_lib:libft8_lib_rattle.so failed"
    );

    let built_so = proto_dir.join("bazel-bin/ft8_lib/libft8_lib_rattle.so");
    let staged_so = out_dir.join("libft8_lib_rattle.so");
    let _ = fs::remove_file(&staged_so);
    fs::copy(&built_so, &staged_so).expect("copy libft8_lib_rattle.so");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=dylib=ft8_lib_rattle");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", out_dir.display());
}
