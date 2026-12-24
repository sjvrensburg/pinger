//! Gives the Windows executable its icon (Q338). Every other target builds without this step.

use std::path::Path;
use std::process::Command;

fn main() {
    let icons = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/icon");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={}", icons.display());

    let var = |name: &str| std::env::var(name).unwrap_or_default();
    if var("CARGO_CFG_TARGET_OS") != "windows" || var("CARGO_CFG_TARGET_ENV") != "gnu" {
        return;
    }
    let object = Path::new(&var("OUT_DIR")).join("icon.o");
    let made = Command::new("x86_64-w64-mingw32-windres")
        .current_dir(&icons)
        .args(["pinger.rc", "-O", "coff", "-o"])
        .arg(&object)
        .status();
    match made {
        Ok(status) if status.success() => {
            println!("cargo::rustc-link-arg-bins={}", object.display());
        }
        other => println!("cargo::warning=pinger.exe gets no icon: windres said {other:?}"),
    }
}
