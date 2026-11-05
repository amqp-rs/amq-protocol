#!/usr/bin/env bash
set -euo pipefail

main() {
    cd "$(dirname "${0}")"
    export AMQ_PROTOCOL_CODEGEN_DIR="${PWD}/protocol/src/"
    export AMQ_PROTOCOL_CODEGEN_FILE="generated"

    # Cargo only reruns the build script when one of its inputs changed
    touch protocol/templates/protocol.rs
    cargo build --locked --manifest-path protocol/Cargo.toml --features=codegen-internal
    rustfmt --edition=2024 "${AMQ_PROTOCOL_CODEGEN_DIR}/${AMQ_PROTOCOL_CODEGEN_FILE}.rs"
}

main "${@}"
