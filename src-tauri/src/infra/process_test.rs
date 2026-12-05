use std::path::{Path, PathBuf};
use std::process::Command;

/// Build a native stand-in so the same argument contract is tested on every OS.
pub(super) fn compile_program(dir: &Path, name: &str, source: &str) -> PathBuf {
    let input = dir.join(format!("{name}.rs"));
    let program = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&input, source).unwrap();
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc)
        .current_dir(dir)
        .args(["--edition=2021", "--crate-name", name])
        .arg(&input)
        .arg("-o")
        .arg(&program)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    program
}
