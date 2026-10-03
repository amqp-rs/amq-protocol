fn main() {
    println!("cargo::rerun-if-env-changed=AMQ_PROTOCOL_CODEGEN_DIR");
    println!("cargo::rerun-if-env-changed=AMQ_PROTOCOL_CODEGEN_FILE");
    println!("cargo::rerun-if-changed=templates/protocol.rs");

    #[cfg(feature = "codegen-internal")]
    codegen()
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
