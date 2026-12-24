fn main() {
    let crate_dir = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"),
    );
    let generated = header_generation::generate(&crate_dir);
    let out_dir = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    std::fs::write(out_dir.join("click.h"), &generated).expect("write OUT_DIR Click C header");

    let canonical_path = crate_dir.join("include/click.h");
    if std::env::var_os("CLICK_FFI_REGENERATE_HEADER").is_some() {
        std::fs::write(&canonical_path, &generated).expect("refresh canonical Click C header");
    } else {
        let canonical = std::fs::read(&canonical_path).expect("read canonical Click C header");
        header_generation::ensure_matches(&canonical, &generated)
            .expect("run `bash ffi/regenerate-header.sh` after intentional ABI changes");
    }

    println!("cargo:rerun-if-changed=src");
    println!("cargo:rerun-if-changed=cbindgen.toml");
    println!("cargo:rerun-if-changed=header_generation.rs");
    println!("cargo:rerun-if-changed=include/click.h");
    println!("cargo:rerun-if-env-changed=CLICK_FFI_REGENERATE_HEADER");
}

mod header_generation;
