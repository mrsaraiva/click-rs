#[path = "../header_generation.rs"]
mod header_generation;

#[test]
fn canonical_header_matches_rust_abi_generation() {
    let crate_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let generated = header_generation::generate(&crate_dir);
    let canonical =
        std::fs::read(crate_dir.join("include/click.h")).expect("read canonical generated header");
    header_generation::ensure_matches(&canonical, &generated).expect("canonical header drift");
    let header = std::str::from_utf8(&canonical).expect("canonical header UTF-8");
    assert!(header.contains("#define CLICK_FFI_ASSERT_TYPE"));
    assert!(header.contains("CLICK_FFI_ASSERT_TYPE(ClickInvocationInput, 88, 8);"));
    assert!(header.contains("CLICK_FFI_ASSERT_FIELD(ClickCommandCallbackDescriptor, invoke, 16);"));
    assert!(header.contains("CLICK_FFI_ASSERT_FIELD(ClickAbiLayout, struct_size, 0);"));
    assert!(header.contains(
        "CLICK_FFI_ASSERT_FIELD(ClickGraphAbiLayout, registration_input_reserved_offset, 108);"
    ));

    let mut stale = canonical;
    stale[0] ^= 1;
    assert!(header_generation::ensure_matches(&stale, &generated).is_err());
}
