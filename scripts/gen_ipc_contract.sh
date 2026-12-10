#!/usr/bin/env bash
# Regenerate (or, with --check, verify) the client bindings of the IPC contract
# crate `desktop/ipc-contract`: the wire types from typeshare, and the policy
# constants, layout tokens, route paths and user-visible copy from the crate's
# `ipc-contract-constants` bin.
#
#   web/ui/src/contract/                            types.ts, policy.ts, layout.ts, copy.ts
#   apple-kit/Sources/SyncdenKit/Contract/          Contract.swift, Contract{Policy,Layout,Routes,Copy}.swift
#   android-app/app/src/main/kotlin/app/syncden/contract/
#                                                   Contract.kt, Contract{Policy,Layout,Routes,Copy}.kt
#
# Every web UI uses the TypeScript files through `web/ui`, and the macOS and
# iPhone apps the Swift files through `SyncdenKit`. TypeScript has no routes
# file: the Tauri webview invokes host commands, never a path.
#
# Requires the pinned typeshare CLI:  cargo install typeshare-cli --version 1.13.4 --locked
#
# Usage:
#   scripts/gen_ipc_contract.sh          # rewrite the generated files
#   scripts/gen_ipc_contract.sh --check  # exit 1 if any generated file is stale
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CRATE="$ROOT/desktop/ipc-contract"
TS_DIR="$ROOT/web/ui/src/contract"
SWIFT_DIR="$ROOT/apple-kit/Sources/SyncdenKit/Contract"
# The directory is the package, which the constants bin declares too
# (`KOTLIN_PACKAGE` in `ipc-contract-constants.rs`).
KOTLIN_PACKAGE="app.syncden.contract"
KOTLIN_DIR="$ROOT/android-app/app/src/main/kotlin/${KOTLIN_PACKAGE//.//}"
TYPESHARE_VERSION="1.13.4"

if ! command -v typeshare >/dev/null 2>&1; then
  echo "typeshare not found: cargo install typeshare-cli --version $TYPESHARE_VERSION --locked" >&2
  exit 2
fi
installed="$(typeshare --version | awk '{print $2}')"
if [[ "$installed" != "$TYPESHARE_VERSION" ]]; then
  echo "typeshare $installed installed, $TYPESHARE_VERSION required (pinned so the generated files are reproducible)" >&2
  exit 2
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# fresh-file:committed-file pairs, one per generated target.
PAIRS=()

# Run typeshare for one language ($1) into the committed file ($2); any further
# arguments go to typeshare.
wire_types() {
  local lang="$1" committed="$2" name fresh
  shift 2
  name="$(basename "$committed")"
  fresh="$tmp/$lang-$name"
  # `${1+"$@"}`: a bare "$@" with no arguments left is an unbound variable to
  # `set -u` in some bash versions.
  (cd "$CRATE" && typeshare . --lang="$lang" ${1+"$@"} --output-file="$fresh" >/dev/null 2>&1)
  PAIRS+=("$fresh:$committed")
}

# Run the constants bin for one language ($1) and one table ($2) into the
# committed file ($3).
constants() {
  local name fresh
  name="$(basename "$3")"
  fresh="$tmp/$1-$name"
  (cd "$ROOT/desktop" && cargo run -q -p syncden-ipc-contract --bin ipc-contract-constants -- "$1" "$2" >"$fresh")
  PAIRS+=("$fresh:$3")
}

wire_types typescript "$TS_DIR/types.ts"
constants ts policy "$TS_DIR/policy.ts"
constants ts layout "$TS_DIR/layout.ts"
constants ts copy "$TS_DIR/copy.ts"

wire_types swift "$SWIFT_DIR/Contract.swift"
constants swift policy "$SWIFT_DIR/ContractPolicy.swift"
constants swift layout "$SWIFT_DIR/ContractLayout.swift"
constants swift routes "$SWIFT_DIR/ContractRoutes.swift"
constants swift copy "$SWIFT_DIR/ContractCopy.swift"

wire_types kotlin "$KOTLIN_DIR/Contract.kt" --java-package="$KOTLIN_PACKAGE"
constants kotlin policy "$KOTLIN_DIR/ContractPolicy.kt"
constants kotlin layout "$KOTLIN_DIR/ContractLayout.kt"
constants kotlin routes "$KOTLIN_DIR/ContractRoutes.kt"
constants kotlin copy "$KOTLIN_DIR/ContractCopy.kt"

if [[ "${1:-}" == "--check" ]]; then
  stale=0
  for pair in "${PAIRS[@]}"; do
    fresh="${pair%%:*}"; committed="${pair##*:}"
    if ! diff -q "$fresh" "$committed" >/dev/null 2>&1; then
      echo "STALE: $committed (run scripts/gen_ipc_contract.sh)" >&2
      stale=1
    fi
  done
  exit $stale
fi

for pair in "${PAIRS[@]}"; do
  fresh="${pair%%:*}"; committed="${pair##*:}"
  mkdir -p "$(dirname "$committed")"
  cp "$fresh" "$committed"
  echo "generated: $committed"
done
