#!/usr/bin/env bash
# Run every fast check the repo has, cheapest first, and stop at the first
# failure. It never starts a daemon, a relay or Docker. A step whose module is
# not in this checkout is skipped.
#
#   Comments                   no published file names a private document, an
#                              internal plan or the e2e suite
#   Rust workspace (desktop/)  cargo fmt --check, clippy pedantic with warnings
#                              as errors, cargo test; the same clippy and the
#                              tests of the core's e2e arm (`e2e-remote`)
#   Android target             clippy pedantic of the core and the library the
#                              Android app loads, for aarch64-linux-android;
#                              only on a machine set up for it (cargo-ndk, the
#                              rustup target and an NDK), skipped elsewhere
#   iOS target                 clippy pedantic of the core and the library the
#                              iPhone app links, for aarch64-apple-ios; only on
#                              a Mac with Xcode and the rustup target, skipped
#                              elsewhere; again with the e2e arm, which the
#                              e2e app's core carries
#   IPC contract              scripts/gen_ipc_contract.sh --check
#   Go modules                 gofmt and go vet in each Go module present, go test
#                              in relay/ only (the e2e module's tests need a
#                              running stack)
#   Web workspace              pnpm check (svelte-check in every project that has it),
#                              pnpm test (Vitest in every project that has tests)
#   Swift kit (macOS only)     swift test in apple-kit/, and its build for iOS
#                              when the iOS toolchain is there
#   SwiftUI app (macOS only)   swift build
#
# Usage:
#   scripts/verify_before_commit.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

step() {
  printf '\n==> %s\n' "$1"
}

require() {
  if ! command -v "$1" >/dev/null 2>&1; then
    echo "$1 not found: $2" >&2
    exit 2
  fi
}

# gofmt -l lists the files it would rewrite and still exits 0, so the listing
# itself is the failure.
check_gofmt() {
  local unformatted
  unformatted="$(cd "$1" && gofmt -l .)"
  if [[ -n "$unformatted" ]]; then
    echo "gofmt would rewrite:" >&2
    echo "$unformatted" >&2
    exit 1
  fi
}

# The paths the public mirror carries, besides README.md and LICENSE. This
# script is left out because its own pattern and module lists match.
COMMENT_CHECK_PATHS=(desktop apple-kit ios-app android-app web relay scripts
  .gitignore .dockerignore package.json pnpm-workspace.yaml)
COMMENT_CHECK_EXCLUDES=(':(exclude)scripts/deploy_*.sh' ':(exclude)scripts/verify_before_commit.sh')

# Names a published file must not carry: private documents and their sections,
# internal plans and their finding IDs, and the e2e suite. POSIX ERE has no
# `\b`, so the finding ID spells its word boundaries out.
FORBIDDEN_COMMENT_PATTERNS=(
  'blackbox-e2e'
  '(FRONTEND|TECHNICAL|DESIGN|ROADMAP|STYLE|AGENTS|CLAUDE)\.md'
  '§[0-9]'
  'docs/(plans|analysis)'
  '(^|[^A-Za-z0-9_])[TF][0-9]{1,2}-[0-9]+([^A-Za-z0-9_]|$)'
  'Observability Plan'
  '[Bb]lack-box'
  '[Tt]he harness'
)

# Print every line of the published paths that matches a forbidden pattern, as
# path:line:text, and fail if there is one. Whole lines are searched, so string
# literals count too. Files .gitignore excludes are skipped, which also works in
# a copy of the tree that is not a Git checkout.
check_comments() {
  local path pattern hits status=0
  local paths=() patterns=()
  for path in "${COMMENT_CHECK_PATHS[@]}"; do
    if [[ -e "$ROOT/$path" ]]; then
      paths+=("$path")
    fi
  done
  for pattern in "${FORBIDDEN_COMMENT_PATTERNS[@]}"; do
    patterns+=(-e "$pattern")
  done
  # git grep exits 1 when nothing matches and above 1 on an error.
  hits="$(cd "$ROOT" && git grep --no-index --exclude-standard -nIE "${patterns[@]}" \
    -- "${paths[@]}" "${COMMENT_CHECK_EXCLUDES[@]}")" || status=$?
  if (( status > 1 )); then
    exit "$status"
  fi
  if [[ -n "$hits" ]]; then
    echo "$hits" >&2
    echo "$(wc -l <<<"$hits" | tr -d ' ') lines name a private document, an internal plan or the e2e suite" >&2
    exit 1
  fi
}

# The Go modules of the full repository; the public mirror lacks some of them.
GO_MODULES=(relay blackbox-e2e)

go_module_present() {
  local module
  for module in "${GO_MODULES[@]}"; do
    if [[ -d "$ROOT/$module" ]]; then
      return 0
    fi
  done
  return 1
}

require cargo "install the stable Rust toolchain (https://rustup.rs)"
if go_module_present; then
  require go "install Go (https://go.dev/dl)"
fi
require pnpm "install pnpm (https://pnpm.io/installation)"

step "Comments: no private references in the published paths"
check_comments

step "Rust: format"
(cd "$ROOT/desktop" && cargo fmt --all -- --check)

step "Rust: clippy pedantic, warnings are errors"
(cd "$ROOT/desktop" && cargo clippy --workspace --all-targets -- -D warnings)

step "Rust: tests"
(cd "$ROOT/desktop" && cargo test --workspace)

# The e2e arm is off in every build above, so its code is checked on its own.
step "Rust: clippy pedantic and tests of the core's e2e arm"
(cd "$ROOT/desktop" && cargo clippy -p syncden-core -p syncden-uniffi --all-targets \
  --features syncden-uniffi/e2e-remote -- -D warnings)
(cd "$ROOT/desktop" && cargo test -p syncden-core --features e2e-remote --lib e2e_remote)

# Whether the workspace's toolchain has the rustup target $1. The list is read
# whole before it is searched: `grep -q` stops at the first match, and under
# `pipefail` rustup's failed write of the rest would fail the check.
rust_target_installed() {
  local installed
  installed="$(cd "$ROOT/desktop" && rustup target list --installed 2>/dev/null)" || return 1
  grep -qx "$1" <<<"$installed"
}

# The Android toolchain is optional (desktop-only machines do not carry it), so
# its absence skips the step; its presence makes a failure count.
android_toolchain_present() {
  cargo ndk --version >/dev/null 2>&1 \
    && [[ -n "${ANDROID_NDK_HOME:-}" && -d "$ANDROID_NDK_HOME" ]] \
    && rust_target_installed aarch64-linux-android
}

if android_toolchain_present; then
  step "Rust: clippy pedantic for Android (arm64)"
  (cd "$ROOT/desktop" && cargo ndk -t arm64-v8a clippy -p syncden-core -p syncden-uniffi -- -D warnings)
else
  step "Rust: Android clippy skipped (needs cargo-ndk, the aarch64-linux-android target and ANDROID_NDK_HOME)"
fi

# The same for iOS: Xcode's iOS SDK and the rustup target, on a Mac only.
ios_toolchain_present() {
  xcrun --sdk iphoneos --show-sdk-path >/dev/null 2>&1 \
    && rust_target_installed aarch64-apple-ios
}

if ios_toolchain_present; then
  step "Rust: clippy pedantic for iOS (arm64)"
  (cd "$ROOT/desktop" && cargo clippy -p syncden-core -p syncden-uniffi --target aarch64-apple-ios -- -D warnings)
  (cd "$ROOT/desktop" && cargo clippy -p syncden-core -p syncden-uniffi --target aarch64-apple-ios \
    --features syncden-uniffi/e2e-remote -- -D warnings)
else
  step "Rust: iOS clippy skipped (needs Xcode and the aarch64-apple-ios target)"
fi

step "IPC contract: generated files are current"
"$ROOT/scripts/gen_ipc_contract.sh" --check

for module in "${GO_MODULES[@]}"; do
  if [[ ! -d "$ROOT/$module" ]]; then
    step "Go ($module): skipped (not in this checkout)"
    continue
  fi

  step "Go ($module): gofmt"
  check_gofmt "$ROOT/$module"

  step "Go ($module): vet"
  (cd "$ROOT/$module" && GOWORK=off go vet ./...)
done

if [[ -d "$ROOT/relay" ]]; then
  step "Go (relay): tests"
  (cd "$ROOT/relay" && GOWORK=off go test ./...)
fi

step "Web workspace: svelte-check"
(cd "$ROOT" && pnpm check)

step "Web workspace: unit tests"
(cd "$ROOT" && pnpm test)

if [[ "$(uname -s)" == "Darwin" ]]; then
  require swift "install Xcode or the Swift toolchain"
  step "Swift kit: tests"
  (cd "$ROOT/apple-kit" && swift test)

  # The kit is built for iOS by Xcode's build system, since SwiftPM's
  # `swift build` builds for the host only.
  if ios_toolchain_present; then
    step "Swift kit: iOS build"
    (cd "$ROOT/apple-kit" && xcodebuild -quiet -scheme SyncdenKit -destination 'generic/platform=iOS' \
      -derivedDataPath .build/xcode build)
  else
    step "Swift kit: iOS build skipped (needs Xcode)"
  fi

  step "SwiftUI app: build"
  (cd "$ROOT/desktop/macos-app" && swift build)
fi

printf '\nAll checks passed.\n'
