#!/usr/bin/env bash
# Shared release asset and installability truth. Callers may source this file;
# it must not mutate shell options or global state.

release_normalize_version() {
  local version="${1#v}"
  [[ "$version" =~ ^[0-9]+[.][0-9]+[.][0-9]+([-.+][0-9A-Za-z.-]+)?$ ]] || return 1
  printf 'v%s\n' "$version"
}

# The public 8.1.0 installer still installed only the CLI. This contract
# describes the installer shipped at the selected tag, not today's script.
# The shell installer also copies the server on Windows under Git Bash.
release_unix_server_install_status() {
  local tag
  tag="$(release_normalize_version "$1")" || return 1
  [[ "$tag" =~ ^v([0-9]+)\.([0-9]+)\.([0-9]+) ]] || return 1
  local major=$((10#${BASH_REMATCH[1]})) minor=$((10#${BASH_REMATCH[2]})) patch=$((10#${BASH_REMATCH[3]}))
  if (( major > 8 || (major == 8 && (minor > 1 || (minor == 1 && patch > 0))) )); then
    printf '%s\n' installer
  else
    printf '%s\n' manual_step
  fi
}

release_installability_matrix() {
  local tag server_status
  tag="$(release_normalize_version "$1")" || return 1
  server_status="$(release_unix_server_install_status "$tag")" || return 1

  printf '%s\t%s\t%s\t%s\n' \
    assay x86_64-unknown-linux-gnu installer "assay-${tag}-x86_64-unknown-linux-gnu.tar.gz" \
    assay aarch64-unknown-linux-gnu installer "assay-${tag}-aarch64-unknown-linux-gnu.tar.gz" \
    assay x86_64-apple-darwin installer "assay-${tag}-x86_64-apple-darwin.tar.gz" \
    assay aarch64-apple-darwin installer "assay-${tag}-aarch64-apple-darwin.tar.gz" \
    assay x86_64-pc-windows-msvc installer "assay-${tag}-x86_64-pc-windows-msvc.zip" \
    assay-mcp-server x86_64-unknown-linux-gnu "$server_status" "assay-${tag}-x86_64-unknown-linux-gnu.tar.gz" \
    assay-mcp-server aarch64-unknown-linux-gnu "$server_status" "assay-${tag}-aarch64-unknown-linux-gnu.tar.gz" \
    assay-mcp-server x86_64-apple-darwin "$server_status" "assay-${tag}-x86_64-apple-darwin.tar.gz" \
    assay-mcp-server aarch64-apple-darwin "$server_status" "assay-${tag}-aarch64-apple-darwin.tar.gz" \
    assay-mcp-server x86_64-pc-windows-msvc "$server_status" "assay-${tag}-x86_64-pc-windows-msvc.zip"
}

release_checksum_targets() {
  local tag
  tag="$(release_normalize_version "$1")" || return 1

  release_installability_matrix "$tag" | while IFS=$'\t' read -r product _target status asset; do
    if [[ "$product" == assay && "$status" != unsupported ]]; then
      printf '%s\n' "$asset"
    fi
  done
  printf '%s\n' \
    "assay-mcp-server-${tag}-x86_64-unknown-linux-gnu.tar.gz" \
    "assay-mcp-server-${tag}-aarch64-unknown-linux-gnu.tar.gz" \
    "assay-mcp-server-${tag}-linux.mcpb" \
    "assay-${tag}-sbom-cyclonedx.tar.gz" \
    "assay-${tag}-release-provenance.json" \
    "assay-${tag}-release-proof-kit.tar.gz"
}

release_plain_assets() {
  printf '%s\n' server.json
}

release_manifest_assets() {
  local tag
  tag="$(release_normalize_version "$1")" || return 1
  printf '%s\n' \
    checksums.txt \
    checksums.txt.sigstore.json \
    "assay-${tag}-build-provenance.sigstore.json"
}

release_expected_assets() {
  local asset
  while IFS= read -r asset; do
    printf '%s\n%s.sha256\n' "$asset" "$asset"
  done < <(release_checksum_targets "$1")
  release_plain_assets
  release_manifest_assets "$1"
}

release_installability_markdown() {
  local product target status asset
  printf '%s\n' \
    '| Component | Target | Install status | Release asset |' \
    '| --- | --- | --- | --- |'
  while IFS=$'\t' read -r product target status asset; do
    # shellcheck disable=SC2016
    printf '| `%s` | `%s` | `%s` | `%s` |\n' "$product" "$target" "$status" "$asset"
  done < <(release_installability_matrix "$1")
}
