#!/usr/bin/env bash
# Verify that VERSION stays in lockstep across manifests, containers, configs, docs, and docs site.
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

check_all_image_tags() {
  local file="$1"
  local expected_min="$2"
  local label="$3"
  local matches bad
  matches="$(grep -cE "octopai:${VER}([^0-9A-Za-z._-]|$)" "$file" || true)"
  if [ "$matches" -lt "$expected_min" ]; then
    echo "MISMATCH ($label): $file has $matches 'octopai:$VER' tag(s), expected at least $expected_min" >&2
    fail=1
  fi
  bad="$(grep -nE 'octopai:[0-9]+\.[0-9]+\.[0-9]+' "$file" | grep -vE "octopai:${VER}([^0-9A-Za-z._-]|$)" || true)"
  if [ -n "$bad" ]; then
    echo "MISMATCH ($label): stale octopai:<version> tag in $file:" >&2
    echo "$bad" >&2
    fail=1
  fi
}

check_contains Cargo.toml "version = \"$VER\"" "workspace package version"
for crate in octopai-crypto octopai-codec octopai-bft octopai-ledger octopai-memory octopai-sandbox octopai-fabric octopai-link; do
  check_contains Cargo.toml "$crate = { path = \"crates/$crate\", version = \"$VER\" }" "workspace dep $crate"
done

check_contains web/package.json "\"version\": \"$VER\"" "web/package.json version"
check_contains web/package.json "OctopAI v$VER " "web/package.json description"

check_contains Containerfile "# OctopAI v$VER " "Containerfile header"
check_all_image_tags Containerfile 2 "Containerfile image tags"

check_contains compose.yaml "# OctopAI v$VER " "compose.yaml header"
check_all_image_tags compose.yaml 2 "compose.yaml image tags"

check_contains deploy/kubernetes.yaml "app.kubernetes.io/version: \"$VER\"" "k8s version label"
check_all_image_tags deploy/kubernetes.yaml 1 "k8s image tags"

check_contains Makefile "OctopAI v$VER" "Makefile header"
check_contains config/local_mesh.toml "# OctopAI v$VER " "local_mesh.toml header"
check_contains config/production.toml "# OctopAI v$VER " "production.toml header"
check_contains .env.example "# OctopAI v$VER " ".env.example header"

check_contains README.md "Version-v$VER-" "README badge"
check_contains CHANGELOG.md "**Version:** \`$VER\`" "CHANGELOG header"
check_contains CHANGELOG.md "## [$VER]" "CHANGELOG section"

for doc in \
  docs/API_REFERENCE.md \
  docs/ARCHITECTURE.md \
  docs/DEVELOPER_GUIDE.md \
  docs/ECONOMICS.md \
  docs/INSTALLATION.md \
  docs/PROTOCOLS.md \
  docs/USER_GUIDE.md; do
  check_contains "$doc" "**Version:** \`$VER\`" "$doc header"
done

check_contains docs/site/index.html "OctopAI v$VER" "docs/site/index.html"
check_contains docs/site/data.js "OctopAI v$VER" "docs/site/data.js header"
check_contains docs/site/app.js "OctopAI v$VER" "docs/site/app.js header"
check_contains docs/site/styles.css "OctopAI v$VER" "docs/site/styles.css header"

if [ "$fail" -ne 0 ]; then
  echo "Version lockstep check FAILED for VERSION=$VER" >&2
  exit 1
fi

echo "Version lockstep OK: $VER"
