use std::path::{Path, PathBuf};
use std::process::Command;

fn find_rc_exe() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path) {
            let cand = dir.join("rc.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    let kits_bin = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let entries = std::fs::read_dir(kits_bin).ok()?;
    let mut versions: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path().join("x64").join("rc.exe"))
        .filter(|p| p.is_file())
        .collect();
    versions.sort();
    versions.pop()
}

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let manifest = manifest_dir.join("app.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
        manifest.display()
    );

    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let rc_file = manifest_dir.join("assets").join("litepaper.rc");
        let ico_file = manifest_dir.join("assets").join("litepaper.ico");
        println!("cargo:rerun-if-changed={}", rc_file.display());
        println!("cargo:rerun-if-changed={}", ico_file.display());
        if rc_file.is_file() && ico_file.is_file() {
            let rc_exe = find_rc_exe().expect(
                "Windows SDK rc.exe not found; install Visual Studio Build Tools with a Windows 10/11 SDK to embed assets/litepaper.ico",
            );
            let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
            let res_file = out_dir.join("litepaper.res");
            let status = Command::new(&rc_exe)
                .args(["/nologo", "/fo"])
                .arg(&res_file)
                .arg(&rc_file)
                .status()
                .expect("failed to execute rc.exe");
            assert!(status.success(), "rc.exe failed to compile litepaper.rc");
            println!("cargo:rustc-link-arg-bins={}", res_file.display());
        }

        println!("cargo:rustc-link-arg-bins=/OPT:REF");
        println!("cargo:rustc-link-arg-bins=/OPT:ICF");
        println!("cargo:rustc-link-arg-bins=/RELEASE");
    }
}
