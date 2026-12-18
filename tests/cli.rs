//! The `kite` binary: usage, program output, and a nonzero status on errors.

use std::fs;
use std::process::Command;

fn kite(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_kite"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn no_args_prints_usage() {
    let output = kite(&[]);
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("kite run <file.kite>"));
    assert!(output.stderr.is_empty());
}

#[test]
fn run_prints_program_output() {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/fib.kite");
    let output = kite(&["run", path.to_str().unwrap()]);
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "55\n");
}

#[test]
fn compile_and_runtime_errors_exit_nonzero() {
    let dir = std::env::temp_dir();
    let type_error = dir.join("kite-type-error.kite");
    let runtime_error = dir.join("kite-div-zero.kite");
    fs::write(&type_error, "print(1 + true);\n").unwrap();
    fs::write(&runtime_error, "print(1 / 0);\n").unwrap();

    let bad_type = kite(&["run", type_error.to_str().unwrap()]);
    assert!(!bad_type.status.success());
    let stderr = String::from_utf8(bad_type.stderr).unwrap();
    assert!(stderr.contains("line 1:"), "{stderr}");
    assert!(bad_type.stdout.is_empty());

    let bad_run = kite(&["run", runtime_error.to_str().unwrap()]);
    assert!(!bad_run.status.success());
    assert!(String::from_utf8(bad_run.stderr)
        .unwrap()
        .contains("line 1:"));

    let missing = kite(&["run", dir.join("kite-missing.kite").to_str().unwrap()]);
    assert!(!missing.status.success());
    assert!(String::from_utf8(missing.stderr)
        .unwrap()
        .contains("file not found"));
}
