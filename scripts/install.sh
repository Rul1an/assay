#!/bin/sh
#
# Assay Installer
# https://getassay.dev
#
# Usage:
#   curl -fsSL https://getassay.dev/install.sh | sh
#   curl -fsSL https://getassay.dev/install.sh | ASSAY_VERSION=1.3.0 sh
#
# Canonical explicit input is X.Y.Z (no leading v). ASSAY_VERSION=1.3.0 and
# ASSAY_VERSION=v1.3.0 both install the v1.3.0 release tag and archive.
# `latest` is unchanged. Any other value is rejected before network access.
#

set -e

# --- Configuration ---
GITHUB_REPO="Rul1an/assay"
INVOCATION_DIR=$(pwd)

INSTALL_DIR="${ASSAY_INSTALL_DIR:-$HOME/.local/bin}"
case "$INSTALL_DIR" in
    /*) ;;
    *) INSTALL_DIR="$INVOCATION_DIR/$INSTALL_DIR" ;;
esac
TMP_ROOT="${TMPDIR:-/tmp}"
case "$TMP_ROOT" in
    /*) ;;
    *) TMP_ROOT="$INVOCATION_DIR/$TMP_ROOT" ;;
esac
# Unset defaults to latest. An explicitly empty value is malformed and must
# not be rewritten to latest (that would hit the network).
if [ -z "${ASSAY_VERSION+x}" ]; then
    VERSION="latest"
else
    VERSION="$ASSAY_VERSION"
fi

# Provenance verification is opt-in because it requires authenticated GitHub CLI
# access (an authenticated session or GH_TOKEN) and the attestation service. Any explicitly set value other
# than 1 is malformed; it must not silently become checksum-only mode.
if [ -z "${ASSAY_REQUIRE_PROVENANCE+x}" ]; then
    REQUIRE_PROVENANCE=0
elif [ "$ASSAY_REQUIRE_PROVENANCE" = "1" ]; then
    REQUIRE_PROVENANCE=1
else
    printf '%s\n' "ASSAY_REQUIRE_PROVENANCE must be unset or exactly 1" >&2
    exit 1
fi

# Optional path to cosign. Unset means "cosign" on PATH. An explicitly empty
# value is malformed and must not silently skip signed-manifest verification.
if [ -z "${ASSAY_COSIGN+x}" ]; then
    COSIGN=cosign
elif [ -n "$ASSAY_COSIGN" ]; then
    COSIGN="$ASSAY_COSIGN"
else
    printf '%s\n' "ASSAY_COSIGN must be unset or a non-empty path" >&2
    exit 1
fi

# --- Colors ---
RED='\033[0;31m'
GREEN='\033[0;32m'
BLUE='\033[0;34m'
YELLOW='\033[1;33m'
BOLD='\033[1m'
NC='\033[0m'

# --- Helpers ---
log_info() { printf "${BLUE}${BOLD}[INFO]${NC} %s\n" "$1"; }
log_success() { printf "${GREEN}${BOLD}[OK]${NC} %s\n" "$1"; }
log_warn() { printf "${YELLOW}${BOLD}[WARN]${NC} %s\n" "$1"; }
log_error() { printf "${RED}${BOLD}[ERROR]${NC} %s\n" "$1"; exit 1; }

# One predicate for "this is a published stable software tag". Total /
# fail-closed for empty, whitespace, slash, and `..` so line-oriented
# grep cannot accept a multiline extraction. Explicit and latest both
# use this function; normalize does not repeat the reject rule.
is_stable_release_tag() {
    case "$1" in
        ""|*[[:space:]]*|*/*|*..*)
            return 1
            ;;
    esac
    printf '%s\n' "$1" | grep -Eq '^v[0-9]+[.][0-9]+[.][0-9]+$'
}

# latest is preserved. Exactly one optional leading v is accepted; the
# result is the vX.Y.Z tag/archive form, or a failure before any download.
normalize_install_version() {
    if [ "$1" = "latest" ]; then
        printf '%s\n' "latest"
        return 0
    fi
    _candidate="$1"
    case "$_candidate" in
        v*) ;;
        *) _candidate="v${_candidate}" ;;
    esac
    if ! is_stable_release_tag "$_candidate"; then
        return 1
    fi
    printf '%s\n' "$_candidate"
}

# Last stable tag that does not publish checksums.txt. Later tags require
# that manifest when cosign is present. One function so refuse-versus-
# continue cannot drift from this threshold. Unreadable tags fail closed.
signed_checksum_manifest_is_required() {
    _tag="$1"
    if ! is_stable_release_tag "$_tag"; then
        return 0
    fi
    _ver=${_tag#v}
    _maj=${_ver%%.*}
    _rest=${_ver#*.}
    _min=${_rest%%.*}
    _pat=${_rest#*.}
    if [ "$_maj" -gt 6 ]; then
        return 0
    fi
    if [ "$_maj" -lt 6 ]; then
        return 1
    fi
    if [ "$_min" -gt 6 ]; then
        return 0
    fi
    if [ "$_min" -lt 6 ]; then
        return 1
    fi
    [ "$_pat" -gt 1 ]
}

# First stable tag whose CLI archive packs assay-mcp-server beside assay. One
# function so require-versus-skip cannot drift from this threshold. Unreadable
# tags fail closed: the server is then required.
server_binary_is_packed() {
    _tag="$1"
    if ! is_stable_release_tag "$_tag"; then
        return 0
    fi
    _ver=${_tag#v}
    _maj=${_ver%%.*}
    _rest=${_ver#*.}
    _min=${_rest%%.*}
    if [ "$_maj" -gt 6 ]; then
        return 0
    fi
    if [ "$_maj" -lt 6 ]; then
        return 1
    fi
    [ "$_min" -ge 9 ]
}

compute_sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        log_error "sha256sum or shasum is required but not found."
    fi
}

# Release downloads retry what is transient and nothing else. Transient means an HTTP 408,
# 429 or 5xx status, or no complete response because the connection failed, timed out or was
# cut (curl exit 6, 7, 18, 28, 35, 52, 55 or 56). Every other 4xx is an answer: a missing asset
# stays missing. A body over its cap is not retried, and a checksum or signature failure is not
# a download failure at all.
DOWNLOAD_ATTEMPTS=4

download_failure_is_transient() {
    case "$1" in
        408|429|5[0-9][0-9]) return 0 ;;
        4[0-9][0-9]) return 1 ;;
    esac
    case "$2" in
        6|7|18|28|35|52|55|56) return 0 ;;
    esac
    return 1
}

# Every release download goes through here. -f keeps an error body off disk, and -w reports the
# status even when curl fails: an error page larger than --max-filesize makes curl exit 63
# before -f can report the 503 behind it. The status is judged before the body is trusted.
# Returns 0 with the body at $2, or 1 with nothing at $2 and DOWNLOAD_FAILURE describing the
# last attempt.
fetch_release_asset() {
    _fetch_url="$1"
    _fetch_path="$2"
    _fetch_limit="${3:-}"
    _fetch_attempt=1
    _fetch_delay=2
    while :; do
        rm -f "$_fetch_path"
        _fetch_exit=0
        if [ -n "$_fetch_limit" ]; then
            _fetch_status=$(curl -fsSL --max-filesize "$_fetch_limit" -w "%{http_code}" -o "$_fetch_path" "$_fetch_url") || _fetch_exit=$?
        else
            _fetch_status=$(curl -fsSL -w "%{http_code}" -o "$_fetch_path" "$_fetch_url") || _fetch_exit=$?
        fi
        case "$_fetch_status" in
            [0-9][0-9][0-9]) ;;
            *) _fetch_status=000 ;;
        esac
        if [ "$_fetch_exit" -eq 0 ] && [ "$_fetch_status" = "200" ]; then
            if [ ! -f "$_fetch_path" ]; then
                : > "$_fetch_path"
            fi
            if [ -z "$_fetch_limit" ]; then
                return 0
            fi
            # curl before 8.4 applies --max-filesize only to a declared length, so a body sent
            # without one is measured here before anything reads it.
            _fetch_bytes=$(wc -c < "$_fetch_path" | tr -d '[:space:]')
            if [ "$_fetch_bytes" -le "$_fetch_limit" ]; then
                return 0
            fi
            rm -f "$_fetch_path"
            DOWNLOAD_FAILURE="HTTP 200, response over the ${_fetch_limit}-byte limit (attempt $_fetch_attempt of $DOWNLOAD_ATTEMPTS)"
            return 1
        fi
        rm -f "$_fetch_path"
        # %{http_code} is the last status curl received; when the request a redirect led to
        # gets no answer, that is the redirect's own.
        if [ "$_fetch_status" = "000" ]; then
            DOWNLOAD_FAILURE="no HTTP response"
        elif [ "$_fetch_exit" -ne 0 ] && [ "${_fetch_status#3}" != "$_fetch_status" ]; then
            DOWNLOAD_FAILURE="no HTTP response after an HTTP $_fetch_status redirect"
        else
            DOWNLOAD_FAILURE="HTTP $_fetch_status"
        fi
        if [ "$_fetch_exit" -ne 0 ]; then
            DOWNLOAD_FAILURE="$DOWNLOAD_FAILURE, curl exit $_fetch_exit"
        fi
        if [ "$_fetch_exit" -eq 63 ]; then
            DOWNLOAD_FAILURE="$DOWNLOAD_FAILURE, response over the ${_fetch_limit}-byte limit"
        fi
        if [ "$_fetch_attempt" -ge "$DOWNLOAD_ATTEMPTS" ] || ! download_failure_is_transient "$_fetch_status" "$_fetch_exit"; then
            DOWNLOAD_FAILURE="$DOWNLOAD_FAILURE (attempt $_fetch_attempt of $DOWNLOAD_ATTEMPTS)"
            return 1
        fi
        log_warn "Download attempt $_fetch_attempt of $DOWNLOAD_ATTEMPTS failed: $DOWNLOAD_FAILURE. Retrying in ${_fetch_delay}s. URL: $_fetch_url"
        sleep "$_fetch_delay"
        _fetch_attempt=$((_fetch_attempt + 1))
        _fetch_delay=$((_fetch_delay * 2))
    done
}

download_file() {
    fetch_release_asset "$@" || log_error "Download failed: $DOWNLOAD_FAILURE. URL: $1"
}

cosign_is_present() {
    _cosign_path=$(command -v "$COSIGN") || return 1
    [ -f "$_cosign_path" ] && [ -x "$_cosign_path" ]
}

# GitVersion: vX.Y.Z from `cosign version`. Unparsable output is unsafe
# (GHSA-fx35-mq7g-6g98). Accept 3.1.3+ and 2.6.5–2.x.
cosign_version_is_fixed() {
    _ver_line=$("$COSIGN" version 2>/dev/null | awk '
        $1 == "GitVersion:" {
            v = $2
            sub(/^v/, "", v)
            if (v ~ /^[0-9]+\.[0-9]+\.[0-9]+$/) print v
            exit
        }
    ') || return 1
    [ -n "$_ver_line" ] || return 1
    _major=${_ver_line%%.*}
    _rest=${_ver_line#*.}
    _minor=${_rest%%.*}
    _patch=${_rest#*.}
    case "$_major" in *[!0-9]*) return 1 ;; esac
    case "$_minor" in *[!0-9]*) return 1 ;; esac
    case "$_patch" in *[!0-9]*) return 1 ;; esac
    if [ "$_major" -gt 3 ]; then
        return 0
    fi
    if [ "$_major" -eq 3 ]; then
        if [ "$_minor" -gt 1 ]; then
            return 0
        fi
        if [ "$_minor" -eq 1 ] && [ "$_patch" -ge 3 ]; then
            return 0
        fi
        return 1
    fi
    if [ "$_major" -eq 2 ]; then
        if [ "$_minor" -gt 6 ]; then
            return 0
        fi
        if [ "$_minor" -eq 6 ] && [ "$_patch" -ge 5 ]; then
            return 0
        fi
        return 1
    fi
    return 1
}

download_optional() {
    fetch_release_asset "$@"
}

lookup_manifest_sha256() {
    _manifest_path="$1"
    _asset_name="$2"
    _suffix="  $_asset_name"
    while IFS= read -r _manifest_line || [ -n "$_manifest_line" ]; do
        case "$_manifest_line" in
            *"$_suffix")
                _manifest_sha256=${_manifest_line%"$_suffix"}
                if [ "${#_manifest_sha256}" -ne 64 ]; then
                    return 1
                fi
                case "$_manifest_sha256" in
                    *[!0-9a-f]*) return 1 ;;
                esac
                printf '%s\n' "$_manifest_sha256"
                return 0
                ;;
        esac
    done < "$_manifest_path"
    return 1
}

verify_signed_checksum_manifest() {
    _archive_path="$1"
    _archive_name="$2"
    _manifest_url="$3"
    _bundle_url="$4"
    _manifest_path="$5"
    _bundle_path="$6"

    _manifest_required=0
    if signed_checksum_manifest_is_required "$VERSION"; then
        _manifest_required=1
    fi

    if ! download_optional "$_manifest_url" "$_manifest_path" 65536; then
        if [ "$_manifest_required" -eq 1 ]; then
            log_error "signed checksum verification refused: checksums.txt could not be fetched for $VERSION ($DOWNLOAD_FAILURE)."
        fi
        log_warn "verification=signed_manifest_unavailable reason=checksums.txt_not_published"
        return 0
    fi
    if ! cosign_version_is_fixed; then
        log_error "signed checksum verification refused: cosign is older than v3.1.3 (v2.6.5 on the 2.x line), or its version could not be parsed (GHSA-fx35-mq7g-6g98)."
    fi
    download_file "$_bundle_url" "$_bundle_path" 1048576
    _identity="https://github.com/$GITHUB_REPO/.github/workflows/release.yml@refs/tags/$VERSION"
    if ! "$COSIGN" verify-blob \
        --bundle "$_bundle_path" \
        --certificate-identity "$_identity" \
        --certificate-oidc-issuer "https://token.actions.githubusercontent.com" \
        "$_manifest_path"; then
        log_error "signed checksum manifest verification failed."
    fi
    _manifest_sha256=$(lookup_manifest_sha256 "$_manifest_path" "$_archive_name") || \
        log_error "signed checksums.txt does not name $_archive_name."
    _actual_sha256=$(compute_sha256 "$_archive_path")
    if [ "$_actual_sha256" != "$_manifest_sha256" ]; then
        log_error "Archive checksum mismatch for $_archive_name against signed checksums.txt."
    fi
    log_success "verification=signed_manifest_verified asset=$_archive_name identity=$_identity"
}

verify_archive_checksum() {
    _archive_path="$1"
    _sidecar_path="$2"
    _archive_name="$3"

    _expected_record_bytes=$((64 + 2 + ${#_archive_name} + 1))
    _sidecar_bytes=$(wc -c < "$_sidecar_path" | tr -d '[:space:]')
    if [ "$_sidecar_bytes" != "$_expected_record_bytes" ]; then
        log_error "Checksum sidecar must contain exactly one newline-terminated record."
    fi
    _line_count=$(wc -l < "$_sidecar_path" | tr -d '[:space:]')
    if [ "$_line_count" != "1" ]; then
        log_error "Checksum sidecar must contain exactly one newline-terminated record."
    fi
    if ! IFS= read -r _checksum_line < "$_sidecar_path"; then
        log_error "Checksum sidecar is empty."
    fi
    _record_bytes=$(printf '%s\n' "$_checksum_line" | wc -c | tr -d '[:space:]')
    if [ "$_sidecar_bytes" != "$_record_bytes" ]; then
        log_error "Checksum sidecar must contain exactly one newline-terminated record."
    fi

    _checksum_suffix="  $_archive_name"
    case "$_checksum_line" in
        *"$_checksum_suffix")
            _expected_sha256=${_checksum_line%"$_checksum_suffix"}
            ;;
        *)
            log_error "Checksum sidecar does not name the selected archive."
            ;;
    esac
    if [ "${#_expected_sha256}" -ne 64 ]; then
        log_error "Checksum sidecar does not contain a 64-character SHA-256 digest."
    fi
    case "$_expected_sha256" in
        *[!0-9a-f]*)
            log_error "Checksum sidecar SHA-256 must be lowercase hexadecimal."
            ;;
    esac

    _actual_sha256=$(compute_sha256 "$_archive_path")
    if [ "$_actual_sha256" != "$_expected_sha256" ]; then
        log_error "Archive checksum mismatch for $_archive_name."
    fi
    log_success "verification=checksum_verified asset=$_archive_name sha256=$_actual_sha256"
}

resolve_release_commit() {
    if ! _tag_object=$(gh api "repos/$GITHUB_REPO/git/ref/tags/$VERSION" --jq '.object.type + " " + .object.sha'); then
        log_error "Failed to resolve the release tag object for provenance verification."
    fi

    _peel_count=0
    while :; do
        _old_ifs=$IFS
        IFS=' '
        # The gh query emits exactly two whitespace-free fields.
        # shellcheck disable=SC2086
        set -- $_tag_object
        IFS=$_old_ifs
        if [ "$#" -ne 2 ]; then
            log_error "Release tag lookup returned an unexpected shape."
        fi
        _object_type="$1"
        _object_sha="$2"

        if [ "${#_object_sha}" -ne 40 ]; then
            log_error "Release tag lookup returned an invalid object digest."
        fi
        case "$_object_sha" in
            *[!0-9a-f]*)
                log_error "Release tag lookup returned an invalid object digest."
                ;;
        esac

        if [ "$_object_type" = "commit" ]; then
            printf '%s\n' "$_object_sha"
            return 0
        fi
        if [ "$_object_type" != "tag" ] || [ "$_peel_count" -ge 4 ]; then
            log_error "Release tag did not resolve to a bounded commit object."
        fi
        if ! _tag_object=$(gh api "repos/$GITHUB_REPO/git/tags/$_object_sha" --jq '.object.type + " " + .object.sha'); then
            log_error "Failed to peel the release tag for provenance verification."
        fi
        _peel_count=$((_peel_count + 1))
    done
}

verify_archive_provenance() {
    _archive_path="$1"
    _source_digest=$(resolve_release_commit)
    if ! gh attestation verify "$_archive_path" \
        --repo "$GITHUB_REPO" \
        --signer-workflow "$GITHUB_REPO/.github/workflows/release.yml" \
        --cert-oidc-issuer "https://token.actions.githubusercontent.com" \
        --predicate-type "https://slsa.dev/provenance/v1" \
        --source-digest "$_source_digest" \
        --deny-self-hosted-runners >/dev/null; then
        log_error "Release provenance verification failed."
    fi
    log_success "verification=provenance_verified asset=$ARCHIVE_NAME source_digest=$_source_digest"
}

# --- Main ---
main() {
    printf "%b✨ Assay Installer%b\n" "${BOLD}" "${NC}"
    printf "\n"

    # An explicit verifier is a request, not permission to skip verification.
    # Check before resolving "latest" or downloading any release assets.
    if [ "${ASSAY_COSIGN+x}" = x ] && ! cosign_is_present; then
        log_error "ASSAY_COSIGN must name an available executable file: $COSIGN"
    fi

    # 1. Detect OS & Arch
    OS="$(uname -s | tr '[:upper:]' '[:lower:]')"
    ARCH="$(uname -m)"

    case "$OS" in
        linux)
            TARGET_OS="unknown-linux-gnu"
            ;;
        darwin)
            TARGET_OS="apple-darwin"
            ;;
        mingw*|msys*)
            OS="windows"
            TARGET_OS="pc-windows-msvc"
            ;;
        *)
            log_error "Unsupported OS: $OS"
            ;;
    esac

    case "$ARCH" in
        x86_64|amd64)
            TARGET_ARCH="x86_64"
            ;;
        arm64|aarch64)
            TARGET_ARCH="aarch64"
            ;;
        *)
            log_error "Unsupported architecture: $ARCH"
            ;;
    esac

    TARGET="${TARGET_ARCH}-${TARGET_OS}"
    log_info "Detected platform: $OS/$ARCH ($TARGET)"

    # 2. Resolve Version
    VERSION="$(normalize_install_version "$VERSION")" || log_error "ASSAY_VERSION must be latest or a stable X.Y.Z (optional leading v)"

    if [ "$VERSION" = "latest" ]; then
        log_info "Resolving latest version..."
        # Fetch latest release tag from GitHub API
        RELEASE_JSON=$(curl -fsSL "https://api.github.com/repos/$GITHUB_REPO/releases/latest")
        if [ -z "$RELEASE_JSON" ]; then
             log_error "Failed to contact GitHub API."
        fi
        VERSION=$(echo "$RELEASE_JSON" | grep '"tag_name":' | sed -E 's/.*"([^"]+)".*/\1/')
        if [ -z "$VERSION" ]; then
            log_error "Failed to resolve latest version."
        fi
        if ! is_stable_release_tag "$VERSION"; then
            log_error "latest Assay release is not a stable software tag: $VERSION"
        fi
    fi

    log_info "Target version: $VERSION"

    if [ "$REQUIRE_PROVENANCE" -eq 1 ] && ! command -v gh >/dev/null 2>&1; then
        log_error "gh is required when ASSAY_REQUIRE_PROVENANCE=1."
    fi

    # 3. Construct Download URLs from the selected asset once.
    if [ "$OS" = "windows" ]; then
        ARCHIVE_NAME="assay-${VERSION}-${TARGET}.zip"
    else
        ARCHIVE_NAME="assay-${VERSION}-${TARGET}.tar.gz"
    fi

    DOWNLOAD_URL="https://github.com/$GITHUB_REPO/releases/download/$VERSION/$ARCHIVE_NAME"
    CHECKSUM_URL="${DOWNLOAD_URL}.sha256"

    # 4. Download
    TMP_DIR=$(mktemp -d "${TMP_ROOT%/}/assay-install.XXXXXX")
    INSTALL_CANDIDATE=""
    SERVER_CANDIDATE=""
    cleanup_install() {
        rm -rf "$TMP_DIR"
        if [ -n "$INSTALL_CANDIDATE" ]; then
            rm -f "$INSTALL_CANDIDATE"
        fi
        if [ -n "$SERVER_CANDIDATE" ]; then
            rm -f "$SERVER_CANDIDATE"
        fi
    }
    trap cleanup_install EXIT
    trap 'exit 129' HUP
    trap 'exit 130' INT
    trap 'exit 143' TERM

    log_info "Downloading from $DOWNLOAD_URL ..."
    if command -v curl >/dev/null 2>&1; then
        download_file "$DOWNLOAD_URL" "$TMP_DIR/$ARCHIVE_NAME"
        CHECKSUM_MAX_BYTES=$((64 + 2 + ${#ARCHIVE_NAME} + 1))
        download_file "$CHECKSUM_URL" "$TMP_DIR/${ARCHIVE_NAME}.sha256" "$CHECKSUM_MAX_BYTES"
    else
        log_error "curl is required but not found."
    fi

    if cosign_is_present; then
        verify_signed_checksum_manifest \
            "$TMP_DIR/$ARCHIVE_NAME" \
            "$ARCHIVE_NAME" \
            "https://github.com/$GITHUB_REPO/releases/download/$VERSION/checksums.txt" \
            "https://github.com/$GITHUB_REPO/releases/download/$VERSION/checksums.txt.sigstore.json" \
            "$TMP_DIR/checksums.txt" \
            "$TMP_DIR/checksums.txt.sigstore.json"
    else
        log_warn "verification=signed_manifest_skipped reason=cosign_not_installed"
    fi

    verify_archive_checksum \
        "$TMP_DIR/$ARCHIVE_NAME" \
        "$TMP_DIR/${ARCHIVE_NAME}.sha256" \
        "$ARCHIVE_NAME"

    if [ "$REQUIRE_PROVENANCE" -eq 1 ]; then
        verify_archive_provenance "$TMP_DIR/$ARCHIVE_NAME"
    else
        log_info "verification=provenance_not_requested"
    fi

    # 5. Extract
    cd "$TMP_DIR"
    log_info "Extracting ..."
    EXTRACTED_DIR="assay-${VERSION}-${TARGET}"

    if [ "$OS" = "windows" ]; then
        # Every supported Windows ships Windows PowerShell; unzip is not part of Git for
        # Windows everywhere (GitHub's windows-2025 image dropped it in December 2026).
        # Only the .exe names are looked up, so a Linux or macOS pwsh is never mistaken
        # for the Windows one. Expand-Archive refuses to overwrite, like tar's -k below.
        if command -v powershell.exe >/dev/null 2>&1; then
            POWERSHELL=powershell.exe
        elif command -v pwsh.exe >/dev/null 2>&1; then
            POWERSHELL=pwsh.exe
        else
            log_error "PowerShell is required to extract the Windows archive (powershell.exe or pwsh.exe on PATH)."
        fi
        ASSAY_ARCHIVE="$ARCHIVE_NAME" "$POWERSHELL" -NoLogo -NoProfile -NonInteractive -Command \
            '$ErrorActionPreference = "Stop"; Expand-Archive -LiteralPath $env:ASSAY_ARCHIVE -DestinationPath .' \
            || log_error "PowerShell could not extract $ARCHIVE_NAME."
    else
        tar xzkf "$ARCHIVE_NAME"
    fi

    # 6. Install
    if [ ! -d "$INSTALL_DIR" ]; then
        mkdir -p "$INSTALL_DIR"
    fi

    if [ "$OS" = "windows" ]; then
        BINARY_NAME="assay.exe"
        SERVER_NAME="assay-mcp-server.exe"
    else
        BINARY_NAME="assay"
        SERVER_NAME="assay-mcp-server"
    fi

    if [ -f "$EXTRACTED_DIR/$BINARY_NAME" ]; then
         EXTRACTED_BINARY="$EXTRACTED_DIR/$BINARY_NAME"
    elif [ -f "$BINARY_NAME" ]; then
         EXTRACTED_BINARY="$BINARY_NAME"
    else
         log_error "Could not find $BINARY_NAME after extraction"
    fi

    # Archives from v6.9.0 pack the MCP server beside assay. A required server
    # that is missing refuses the install before either binary is activated.
    EXTRACTED_SERVER=""
    if [ -f "$EXTRACTED_DIR/$SERVER_NAME" ]; then
         EXTRACTED_SERVER="$EXTRACTED_DIR/$SERVER_NAME"
    elif [ -f "$SERVER_NAME" ]; then
         EXTRACTED_SERVER="$SERVER_NAME"
    elif server_binary_is_packed "$VERSION"; then
         log_error "Could not find $SERVER_NAME after extraction; $VERSION archives pack it beside $BINARY_NAME"
    fi

    # Prepare every candidate first, so a failure here activates nothing.
    INSTALL_CANDIDATE=$(mktemp "$INSTALL_DIR/.$BINARY_NAME.install.XXXXXX")
    cp "$EXTRACTED_BINARY" "$INSTALL_CANDIDATE"
    if [ "$OS" != "windows" ]; then
        chmod 755 "$INSTALL_CANDIDATE"
    fi
    if [ -n "$EXTRACTED_SERVER" ]; then
        SERVER_CANDIDATE=$(mktemp "$INSTALL_DIR/.$SERVER_NAME.install.XXXXXX")
        cp "$EXTRACTED_SERVER" "$SERVER_CANDIDATE"
        if [ "$OS" != "windows" ]; then
            chmod 755 "$SERVER_CANDIDATE"
        fi
    fi

    mv -f "$INSTALL_CANDIDATE" "$INSTALL_DIR/$BINARY_NAME"
    INSTALL_CANDIDATE=""
    if [ -n "$SERVER_CANDIDATE" ]; then
        mv -f "$SERVER_CANDIDATE" "$INSTALL_DIR/$SERVER_NAME"
        SERVER_CANDIDATE=""
    fi

    printf "\n"
    log_success "Assay installed to: $INSTALL_DIR/$BINARY_NAME"
    if [ -n "$EXTRACTED_SERVER" ]; then
        log_success "assay-mcp-server installed to: $INSTALL_DIR/$SERVER_NAME"
    else
        log_info "assay-mcp-server not installed: $VERSION archives do not pack it (packed from v6.9.0)"
    fi

    # 7. Path Check (POSIX compliant)
    case ":$PATH:" in
        *":$INSTALL_DIR:"*) ;;
        *)
            printf "\n"
            log_warn "Your path is missing $INSTALL_DIR"
            printf "   Add this to your shell config (~/.zshrc, ~/.bashrc):\n"
            printf "   %bexport PATH=\"\$PATH:%s\"%b\n" "${BOLD}" "$INSTALL_DIR" "${NC}"
            printf "\n"
            ;;
    esac

    printf "Run %bassay --help%b to get started.\n" "${BOLD}" "${NC}"
}

main "$@"
