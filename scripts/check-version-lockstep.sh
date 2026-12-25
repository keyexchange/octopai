#!/usr/bin/env bash
# Verify that VERSION stays in lockstep across manifests, containers, docs, and scripts.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

VER="$(tr -d '[:space:]' < VERSION)"
if ! [[ "$VER" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "ERROR: VERSION '$VER' is not valid SemVer MAJOR.MINOR.PATCH" >&2
  exit 1
fi

fail=0
check_contains() {
  local file="$1"
  local pattern="$2"
  local label="$3"
  if ! grep -Fq -- "$pattern" "$file"; then
    echo "MISMATCH ($label): $file does not contain '$pattern'" >&2
    fail=1
  fi
}

check_contains Cargo.toml "version = \"$VER\"" "workspace package version"
for crate in octopai-crypto octopai-codec octopai-bft octopai-ledger octopai-memory octopai-sandbox octopai-fabric octopai-link; do
  check_contains Cargo.toml "$crate = { path = \"crates/$crate\", version = \"$VER\" }" "workspace dep $crate"
done

check_contains web/package.json "\"version\": \"$VER\"" "web/package.json version"
check_contains web/package.json "OctopAI v$VER " "web/package.json description"
check_contains Containerfile "octopai:$VER" "Containerfile tag"
check_contains compose.yaml "image: octopai:$VER" "compose.yaml image"
check_contains deploy/kubernetes.yaml "app.kubernetes.io/version: \"$VER\"" "k8s version label"
check_contains deploy/kubernetes.yaml "image: octopai:$VER" "k8s image"
check_contains Makefile "OctopAI v$VER" "Makefile header"
check_contains README.md "Version-v$VER-" "README badge"
check_contains CHANGELOG.md "**Version:** \`$VER\`" "CHANGELOG header"
check_contains CHANGELOG.md "## [$VER]" "CHANGELOG section"
check_contains docs/site/data.js "OctopAI v$VER" "docs/site/data.js header"

if [ "$fail" -ne 0 ]; then
  echo "Version lockstep check FAILED for VERSION=$VER" >&2
  exit 1
fi

echo "Version lockstep OK: $VER"
