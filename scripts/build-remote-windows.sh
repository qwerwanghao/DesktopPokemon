#!/usr/bin/env bash
set -euo pipefail

SSH_HOST=""
REF="HEAD"
REPO_DIR="${WINDOWS_REPO_DIR:-}"
SKIP_NPM_CI=0
SKIP_TESTS=0

while (($# > 0)); do
  case "$1" in
    --host)
      SSH_HOST="${2:-}"
      shift
      ;;
    --ref)
      REF="${2:-}"
      shift
      ;;
    --repo-dir)
      REPO_DIR="${2:-}"
      shift
      ;;
    --skip-npm-ci) SKIP_NPM_CI=1 ;;
    --skip-tests) SKIP_TESTS=1 ;;
    -h|--help)
      echo "Usage: ./scripts/build-remote-windows.sh [--host win|win-ts] [--ref HEAD] [--repo-dir PATH] [--skip-npm-ci] [--skip-tests]"
      exit 0
      ;;
    *)
      echo "Unknown option: $1" >&2
      exit 2
      ;;
  esac
  shift
done

LOCAL_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$LOCAL_ROOT"

COMMIT="$(git rev-parse --verify "${REF}^{commit}")"
SHORT_SHA="$(git rev-parse --short "$COMMIT")"

if [[ -z "$SSH_HOST" ]]; then
  if ssh -o BatchMode=yes -o ConnectTimeout=3 win "echo ok" >/dev/null 2>&1; then
    SSH_HOST="win"
  elif ssh -o BatchMode=yes -o ConnectTimeout=5 win-ts "echo ok" >/dev/null 2>&1; then
    SSH_HOST="win-ts"
  else
    echo "Neither LAN alias 'win' nor Tailscale alias 'win-ts' is reachable over SSH." >&2
    exit 1
  fi
fi

echo "Remote Windows host: $SSH_HOST"
echo "Target commit: $SHORT_SHA ($COMMIT)"

REMOTE_PROFILE="$(ssh -o BatchMode=yes "$SSH_HOST" "powershell -NoProfile -Command \"Write-Output \$env:USERPROFILE\"" | tr -d '\r\n')"
REMOTE_TEMP="$(ssh -o BatchMode=yes "$SSH_HOST" "powershell -NoProfile -Command \"Write-Output \$env:TEMP\"" | tr -d '\r\n')"
if [[ -z "$REMOTE_PROFILE" || -z "$REMOTE_TEMP" ]]; then
  echo "Failed to resolve remote USERPROFILE or TEMP on $SSH_HOST." >&2
  exit 1
fi
if [[ -z "$REPO_DIR" ]]; then
  REPO_DIR="${REMOTE_PROFILE}\\workspace\\DesktopPokemon"
fi
REMOTE_TEMP_SCP="${REMOTE_TEMP//\\//}"
echo "Remote repo: $REPO_DIR"

TMP_DIR="$(mktemp -d)"
BUNDLE_REF="refs/dpp-bundle-tmp/${SHORT_SHA}-$$"
cleanup() {
  git update-ref -d "$BUNDLE_REF" >/dev/null 2>&1 || true
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT

BUNDLE_NAME="dpp-sync-${SHORT_SHA}.bundle"
BUNDLE_PATH="$TMP_DIR/$BUNDLE_NAME"
echo "==> Creating git bundle for $SHORT_SHA"
git update-ref "$BUNDLE_REF" "$COMMIT"
git bundle create "$BUNDLE_PATH" "$BUNDLE_REF"
git update-ref -d "$BUNDLE_REF"

DRIVER_PATH="$TMP_DIR/remote-build-driver.ps1"
PS_FLAGS=""
if ((SKIP_NPM_CI == 1)); then PS_FLAGS="$PS_FLAGS -SkipNpmCi"; fi
if ((SKIP_TESTS == 1)); then PS_FLAGS="$PS_FLAGS -SkipTests"; fi

cat > "$DRIVER_PATH" <<EOF
param()
\$ErrorActionPreference = "Stop"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
\$OutputEncoding = [System.Text.Encoding]::UTF8

\$RepoDir = '$REPO_DIR'
\$Bundle = Join-Path \$env:TEMP '$BUNDLE_NAME'
\$BundleRef = '$BUNDLE_REF'
\$Commit = '$COMMIT'

try {
  if (-not (Test-Path \$RepoDir)) {
    throw "Remote repo directory not found: \$RepoDir"
  }
  Set-Location \$RepoDir
  \$dirty = (& git status --porcelain)
  if (\$dirty) {
    throw ("Remote repo is dirty; refusing to overwrite local changes:" + [Environment]::NewLine + (\$dirty -join [Environment]::NewLine))
  }
  & git fetch --quiet \$Bundle \$BundleRef
  if (\$LASTEXITCODE -ne 0) { throw "git fetch from bundle failed: \$LASTEXITCODE" }
  & git checkout --quiet --detach \$Commit
  if (\$LASTEXITCODE -ne 0) { throw "git checkout failed: \$LASTEXITCODE" }
  \$head = (& git rev-parse HEAD).Trim()
  if (\$head -ne \$Commit) {
    throw "HEAD mismatch after checkout: expected \$Commit, got \$head"
  }
} finally {
  Remove-Item -Path \$Bundle -Force -ErrorAction SilentlyContinue
}

& powershell -NoProfile -ExecutionPolicy Bypass -File (Join-Path \$RepoDir "scripts\build-windows.ps1")$PS_FLAGS
exit \$LASTEXITCODE
EOF

echo "==> Uploading bundle and driver to $SSH_HOST"
scp -q "$BUNDLE_PATH" "${SSH_HOST}:${REMOTE_TEMP_SCP}/${BUNDLE_NAME}"
scp -q "$DRIVER_PATH" "${SSH_HOST}:${REMOTE_TEMP_SCP}/dpp-remote-driver-${SHORT_SHA}.ps1"

echo "==> Executing Windows build on $SSH_HOST"
set +e
ssh -o BatchMode=yes "$SSH_HOST" "powershell -NoProfile -ExecutionPolicy Bypass -File \"${REMOTE_TEMP}\\dpp-remote-driver-${SHORT_SHA}.ps1\""
BUILD_EC=$?
set -e
ssh -o BatchMode=yes "$SSH_HOST" "del /q \"${REMOTE_TEMP}\\dpp-remote-driver-${SHORT_SHA}.ps1\" 2>nul" >/dev/null 2>&1 || true

exit "$BUILD_EC"
