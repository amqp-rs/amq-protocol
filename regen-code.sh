#!/usr/bin/env bash
set -euo pipefail

main() {
    cd "$(dirname "${0}")"
    export AMQ_PROTOCOL_CODEGEN_DIR="${PWD}/protocol/src/"
    export AMQ_PROTOCOL_CODEGEN_FILE="generated"

    # Cargo only reruns the build script when one of its inputs changed
    touch protocol/templates/protocol.rs
    # Only the build script is needed, not the default TLS stack: checking
    # the crate still runs it, and checks the code it writes
    cargo check --locked --manifest-path protocol/Cargo.toml --no-default-features --features=codegen-internal
    rustfmt --edition=2024 "${AMQ_PROTOCOL_CODEGEN_DIR}/${AMQ_PROTOCOL_CODEGEN_FILE}.rs"
}

main "${@}"
