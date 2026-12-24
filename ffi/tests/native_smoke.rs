#![cfg(target_os = "linux")]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

fn run(command: &mut Command) {
    let rendered = format!("{command:?}");
    let output = command.output().expect("start native tool");
    assert!(
        output.status.success(),
        "{rendered} failed\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn library_dir() -> PathBuf {
    let exe = std::env::current_exe().expect("current test executable");
    for ancestor in exe.ancestors().skip(1) {
        if ancestor.join("libclick_ffi.so").is_file() {
            return ancestor.to_path_buf();
        }
        let deps = ancestor.join("deps");
        if deps.join("libclick_ffi.so").is_file() {
            return deps;
        }
    }
    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR") {
        let debug = PathBuf::from(target_dir).join("debug");
        if debug.join("libclick_ffi.so").is_file() {
            return debug;
        }
        let deps = debug.join("deps");
        if deps.join("libclick_ffi.so").is_file() {
            return deps;
        }
    }
    let manifest_debug = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../target/debug");
    if manifest_debug.join("libclick_ffi.so").is_file() {
        return manifest_debug;
    }
    exe.parent().expect("test executable parent").to_path_buf()
}

fn compile_and_run(
    compiler: &str,
    standard: &str,
    source: &Path,
    output: &Path,
    manifest: &Path,
    profile: &Path,
) {
    let mut compile = Command::new(compiler);
    compile
        .arg(standard)
        .args(["-Wall", "-Wextra", "-Wpedantic", "-Werror"])
        .arg("-I")
        .arg(manifest.join("include"))
        .arg(source)
        .arg("-L")
        .arg(profile)
        .arg("-lclick_ffi")
        .arg(format!("-Wl,-rpath,{}", profile.display()))
        .arg("-o")
        .arg(output);
    if cfg!(feature = "fault-injection") && standard == "-std=c11" {
        compile.arg("-DCLICK_FFI_FAULT_INJECTION");
    }
    run(&mut compile);
    let mut execute = Command::new(output);
    // Cargo supplies an LD_LIBRARY_PATH containing multiple profile
    // directories. Pin the child to the exact cdylib selected above so an
    // older top-level artifact cannot shadow this test candidate.
    execute.env("LD_LIBRARY_PATH", profile);
    run(&mut execute);
}

fn declared_click_symbols(manifest: &Path) -> BTreeSet<String> {
    let mut preprocess = Command::new(std::env::var("CC").unwrap_or_else(|_| "cc".to_owned()));
    preprocess.args(["-E", "-P", "-x", "c"]);
    if cfg!(feature = "fault-injection") {
        preprocess.arg("-DCLICK_FFI_FAULT_INJECTION");
    }
    let output = preprocess
        .arg(manifest.join("include/click.h"))
        .output()
        .expect("preprocess generated header");
    assert!(output.status.success(), "header preprocessing failed");
    let source = String::from_utf8(output.stdout).expect("preprocessed header is UTF-8");
    let mut symbols = BTreeSet::new();
    let mut remaining = source.as_str();
    while let Some(start) = remaining.find("click_") {
        let candidate = &remaining[start..];
        let len = candidate
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            .count();
        symbols.insert(candidate[..len].to_owned());
        remaining = &candidate[len..];
    }
    symbols
}

#[test]
fn c_and_cpp_consumers_compile_link_and_run() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let libraries = library_dir();
    assert!(libraries.join("libclick_ffi.so").is_file());
    let outputs = libraries
        .parent()
        .expect("profile directory")
        .join(format!("ffi-native-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&outputs).expect("create native smoke output directory");

    compile_and_run(
        &std::env::var("CC").unwrap_or_else(|_| "cc".to_owned()),
        "-std=c11",
        &manifest.join("tests/c_smoke.c"),
        &outputs.join("c_smoke"),
        &manifest,
        &libraries,
    );
    compile_and_run(
        &std::env::var("CXX").unwrap_or_else(|_| "c++".to_owned()),
        "-std=c++17",
        &manifest.join("tests/cpp_smoke.cpp"),
        &outputs.join("cpp_smoke"),
        &manifest,
        &libraries,
    );
    std::fs::remove_dir_all(outputs).expect("remove native smoke output directory");
}

#[test]
fn exported_click_symbol_inventory_is_exact() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let library = library_dir().join("libclick_ffi.so");
    let hash = Command::new("sha256sum")
        .arg(&library)
        .output()
        .expect("hash test-profile cdylib");
    assert!(hash.status.success(), "sha256sum failed");
    let hash = String::from_utf8(hash.stdout).expect("sha256 output is UTF-8");
    eprintln!(
        "CLICK_FFI_TEST_PROFILE_CANDIDATE={} SHA256={}",
        library.display(),
        hash.split_whitespace().next().expect("sha256 field")
    );
    let output = Command::new("nm")
        .args(["-D", "--defined-only"])
        .arg(&library)
        .output()
        .expect("run nm");
    assert!(output.status.success(), "nm failed");
    let actual = String::from_utf8(output.stdout)
        .expect("nm output is UTF-8")
        .lines()
        .filter_map(|line| line.split_whitespace().last())
        .filter(|symbol| symbol.starts_with("click_"))
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();

    let mut expected = std::fs::read_to_string(manifest.join("expected_symbols.txt"))
        .expect("read exact symbol inventory")
        .lines()
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    if cfg!(feature = "fault-injection") {
        expected.insert("click_test_force_panic".to_owned());
    }
    let declared = declared_click_symbols(&manifest);
    assert_eq!(declared, expected, "header declaration inventory drift");
    assert_eq!(actual, expected);
}
