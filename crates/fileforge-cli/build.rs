fn main() {
    println!("cargo::rustc-check-cfg=cfg(embedded_notices)");
    println!("cargo::rerun-if-env-changed=FILEFORGE_NOTICES");
    let Some(path) = std::env::var_os("FILEFORGE_NOTICES") else {
        // Local builds, including --all-features, do not have a distribution bundle.
        return;
    };
    #[cfg(feature = "runtime-notices")]
    embed(std::path::Path::new(&path));
    #[cfg(not(feature = "runtime-notices"))]
    panic!("FILEFORGE_NOTICES requires runtime-notices: {path:?}");
}

#[cfg(feature = "runtime-notices")]
fn embed(path: &std::path::Path) {
    use std::{env, fs, path::PathBuf};
    println!("cargo::rerun-if-changed={}", path.display());
    let input = fs::read(path).expect("read reviewed runtime notices");
    assert!(!input.is_empty(), "missing notices");
    let params = brotli::enc::BrotliEncoderParams {
        quality: 7,
        lgwin: 23,
        ..Default::default()
    };
    let mut packed = Vec::new();
    brotli::BrotliCompress(&mut &input[..], &mut packed, &params).expect("compress notices");
    let mut restored = Vec::new();
    brotli::BrotliDecompress(&mut &packed[..], &mut restored).expect("decode notices");
    assert!(input == restored, "runtime notices changed");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("notices.br"), packed).expect("write embedded notices");
    println!("cargo::rustc-cfg=embedded_notices");
}
