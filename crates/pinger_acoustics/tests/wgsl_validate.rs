//! Offline validation of every `*.wgsl` shader under `assets/shaders/`.
//!
//! Uses the same naga major version as Bevy 0.20's wgpu, so a shader that
//! passes here will at least parse and type-check at runtime. Shaders that use
//! Bevy/naga_oil `#import` preprocessing cannot be validated this way; keep
//! compute shaders self-contained (see `assets/shaders/README.md`).

use std::path::{Path, PathBuf};

fn shader_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/shaders")
}

fn wgsl_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).expect("assets/shaders exists") {
        let path = entry.expect("readable dir entry").path();
        if path.is_dir() {
            out.extend(wgsl_files(&path));
        } else if path.extension().is_some_and(|e| e == "wgsl") {
            out.push(path);
        }
    }
    out.sort();
    out
}

#[test]
fn all_wgsl_shaders_parse_and_validate() {
    let files = wgsl_files(&shader_dir());
    assert!(!files.is_empty(), "no shaders found in {:?}", shader_dir());

    let mut failures = Vec::new();
    for path in &files {
        let src = std::fs::read_to_string(path).expect("readable shader");
        let module = match naga::front::wgsl::parse_str(&src) {
            Ok(m) => m,
            Err(e) => {
                failures.push(format!("{}:\n{}", path.display(), e.emit_to_string(&src)));
                continue;
            }
        };
        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        if let Err(e) = validator.validate(&module) {
            failures.push(format!("{}:\n{}", path.display(), e.emit_to_string(&src)));
        }
    }
    assert!(
        failures.is_empty(),
        "shader validation failed:\n\n{}",
        failures.join("\n\n")
    );
}
