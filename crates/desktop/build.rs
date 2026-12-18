// Windows SDK resource compiler. Native packages opt in via the build scripts.
// Cross-checks on macOS do not try to execute Windows programs.
use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=PROJECT_PEEK_RC");
    for resource in ["ProjectPeek.rc", "ProjectPeek.ico", "ProjectPeek.manifest"] {
        println!("cargo:rerun-if-changed=../../packaging/{resource}");
    }
    if env::var("TARGET").as_deref() != Ok("x86_64-pc-windows-msvc") {
        return;
    }
    let Some(rc) = env::var_os("PROJECT_PEEK_RC") else {
        println!(
            "cargo:warning=Use scripts/package-windows.ps1 to include the icon and DPI manifest."
        );
        return;
    };
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("ProjectPeek.res");
    let version = [
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
        "0",
    ];
    let status = Command::new(rc)
        .current_dir("../../packaging")
        .args(["/nologo", "/fo"])
        .arg(&output)
        .args(["/d", &format!("PRODUCT_VERSION={}", version.join(","))])
        .arg("ProjectPeek.rc")
        .status()
        .expect("Run Windows SDK rc.exe");
    assert!(status.success(), "Failed to embed application resources");
    println!("cargo:rustc-link-arg-bin=project-peek-desktop=/MANIFEST:NO");
    println!(
        "cargo:rustc-link-arg-bin=project-peek-desktop={}",
        output.display()
    );
}
