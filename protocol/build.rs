fn main() {
    println!("cargo::rerun-if-env-changed=AMQ_PROTOCOL_CODEGEN_DIR");
    println!("cargo::rerun-if-env-changed=AMQ_PROTOCOL_CODEGEN_FILE");
    println!("cargo::rerun-if-changed=templates/protocol.rs");
    readme();

    #[cfg(feature = "codegen-internal")]
    codegen()
}

/// Lets the README's example run as a doctest: cargo packages the README next
/// to the manifest, while the repository keeps it at the workspace root
fn readme() {
    println!("cargo::rustc-check-cfg=cfg(readme)");
    let manifest_dir = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR is not defined"),
    );
    if let Some(readme) = ["README.md", "../README.md"]
        .into_iter()
        .map(|path| manifest_dir.join(path))
        .find(|path| path.is_file())
    {
        // Moving or removing it then reruns this script
        println!("cargo::rerun-if-changed={}", readme.display());
        println!("cargo::rustc-cfg=readme");
        println!("cargo::rustc-env=AMQ_PROTOCOL_README={}", readme.display());
    }
}

#[cfg(feature = "codegen-internal")]
fn codegen() {
    use amq_protocol_codegen::{CodeGenerator, HandlebarsAMQPExtension};

    let cargo_out_dir = std::env::var("OUT_DIR").expect("OUT_DIR is not defined");
    let out_dir =
        std::env::var("AMQ_PROTOCOL_CODEGEN_DIR").unwrap_or_else(|_| cargo_out_dir.clone());
    let out_file =
        std::env::var("AMQ_PROTOCOL_CODEGEN_FILE").unwrap_or_else(|_| "protocol".to_string());
    let template = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/templates/protocol.rs"
    ));

    CodeGenerator::simple_codegen(&out_dir, &out_file, "protocol", template, "protocol");
    // The crate includes OUT_DIR/protocol.rs with the codegen feature
    #[cfg(feature = "codegen")]
    if out_dir != cargo_out_dir || out_file != "protocol" {
        CodeGenerator::simple_codegen(&cargo_out_dir, "protocol", "protocol", template, "protocol");
    }
}
