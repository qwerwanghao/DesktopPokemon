#!/usr/bin/env bash
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"

SKIP_NPM_CI=0
DOMAIN_ONLY=0

while (($# > 0)); do
  case "$1" in
    --skip-npm-ci) SKIP_NPM_CI=1 ;;
    --domain-only) DOMAIN_ONLY=1 ;;
    -h|--help)
      echo "Usage: ./scripts/build-linux.sh [--skip-npm-ci] [--domain-only]"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 2
      ;;
  esac
  shift
done

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

for cmd in rustc cargo node npm; do
  if ! command -v "$cmd" >/dev/null 2>&1; then
    echo "Missing required tool: $cmd" >&2
    exit 1
  fi
done

if command -v sccache >/dev/null 2>&1; then
  export RUSTC_WRAPPER="${RUSTC_WRAPPER:-sccache}"
  export SCCACHE_CACHE_SIZE="${SCCACHE_CACHE_SIZE:-20G}"
  export CARGO_INCREMENTAL=0
  echo "Using sccache: $(sccache --version) (cache size: $SCCACHE_CACHE_SIZE)"
fi

if ((DOMAIN_ONLY == 0)); then
  if ! command -v pkg-config >/dev/null 2>&1 || ! pkg-config --exists webkit2gtk-4.1 gtk+-3.0; then
    echo "Missing GTK 3 / WebKitGTK 4.1 dev libraries. Install them or pass --domain-only." >&2
    exit 1
  fi
fi

TOTAL_START=$SECONDS
run_step() {
  local label="$1"
  shift
  local start=$SECONDS
  echo ""
  echo "==> $label"
  "$@"
  echo "    [ok] $label ($((SECONDS - start))s)"
}

echo "Linux build node: $(hostname)"
echo "Commit: $(git rev-parse --short HEAD 2>/dev/null || echo 'unknown')"
echo "Tools: $(rustc --version) | $(node --version) | npm $(npm --version)"

run_step "cargo fmt --all -- --check" cargo fmt --all -- --check

# pet-agent/tests/release.rs uses the lockfile's Tauri CLI even in domain-only mode.
if ((SKIP_NPM_CI == 0)); then
  run_step "npm ci" npm ci
elif [[ ! -x node_modules/.bin/tauri ]]; then
  echo "Missing node_modules/.bin/tauri. Run npm ci or omit --skip-npm-ci." >&2
  exit 1
fi

if ((DOMAIN_ONLY == 1)); then
  run_step "cargo clippy --all-targets -- -D warnings" cargo clippy --all-targets -- -D warnings
  run_step "cargo test" cargo test
else
  run_step "cargo clippy --workspace --all-targets -- -D warnings" cargo clippy --workspace --all-targets -- -D warnings
  run_step "cargo test --workspace" cargo test --workspace
fi

run_step "cargo check -p pet-core --features sidecar-ext" cargo check -p pet-core --features sidecar-ext
run_step "cargo metadata check" bash -c 'cargo metadata --no-deps --format-version 1 > /dev/null'
run_step "check-crate-dag.mjs" node scripts/check-crate-dag.mjs

run_step "npm run typecheck" npm run typecheck
run_step "npm test" npm test
run_step "npm run build" npm run build

echo ""
echo "Linux verification completed in $((SECONDS - TOTAL_START))s."
if command -v sccache >/dev/null 2>&1; then
  sccache --show-stats | head -n 16 || true
fi
