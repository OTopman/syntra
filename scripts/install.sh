#!/bin/sh
set -eu

# Syntra v1.0+ SHA-256 verified POSIX installer for macOS and Linux (x86_64 & arm64).
# Compatible with POSIX /bin/sh (dash), bash, and zsh.
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/OTopman/syntra/main/scripts/install.sh | sh
#   SYNTRA_VERSION=v1.0.0 SYNTRA_INSTALL_DIR="$HOME/.syntra" ./scripts/install.sh

REPO="${SYNTRA_REPO:-OTopman/syntra}"
VERSION="${SYNTRA_VERSION:-v1.0.0}"
INSTALL_DIR="${SYNTRA_INSTALL_DIR:-$HOME/.syntra}"

if ! printf '%s\n' "$REPO" | awk '
  /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/ && index($0, "..") == 0 { ok = 1 }
  END { exit(ok ? 0 : 1) }
'; then
  echo "Invalid SYNTRA_REPO '$REPO' (expected owner/repo)" >&2
  exit 1
fi

if ! printf '%s\n' "$VERSION" | awk '
  /^v[0-9]+\.[0-9]+\.[0-9]+([-.][A-Za-z0-9.]+)?$/ && index($0, "..") == 0 { ok = 1 }
  END { exit(ok ? 0 : 1) }
'; then
  echo "Invalid SYNTRA_VERSION '$VERSION' (expected vMAJOR.MINOR.PATCH)" >&2
  exit 1
fi

OS="$(uname -s)"
ARCH="$(uname -m)"

case "$OS" in
  Darwin) OS_TAG="macos" ;;
  Linux)  OS_TAG="linux" ;;
  *)
    echo "Unsupported OS: $OS (use scripts/install.ps1 on Windows)" >&2
    exit 1
    ;;
esac

case "$ARCH" in
  x86_64|amd64)  ARCH_TAG="x86_64" ;;
  arm64|aarch64) ARCH_TAG="arm64" ;;
  *)
    echo "Unsupported architecture: $ARCH" >&2
    exit 1
    ;;
esac

ARCHIVE="syntra-${VERSION}-${OS_TAG}-${ARCH_TAG}.tar.gz"
BASE_URL="https://github.com/${REPO}/releases/download/${VERSION}"
TMP_DIR="$(mktemp -d)"
cleanup() {
  rc=$?
  trap - EXIT INT TERM
  rm -rf "$TMP_DIR"
  exit "$rc"
}
trap cleanup EXIT
trap 'rm -rf "$TMP_DIR"; exit 130' INT
trap 'rm -rf "$TMP_DIR"; exit 143' TERM

echo "Downloading ${ARCHIVE} and SHA256SUMS.txt from ${REPO} (${VERSION})..."
curl -fsSL "${BASE_URL}/${ARCHIVE}" -o "${TMP_DIR}/${ARCHIVE}"
curl -fsSL "${BASE_URL}/SHA256SUMS.txt" -o "${TMP_DIR}/SHA256SUMS.txt"

echo "Verifying SHA-256 checksum..."
EXPECTED="$(awk -v target="$ARCHIVE" '
  {
    name = $2
    sub(/^\*/, "", name)
    if (name == target) {
      print tolower($1)
      exit
    }
  }
' "${TMP_DIR}/SHA256SUMS.txt")"

if [ -z "$EXPECTED" ]; then
  echo "Checksum entry for ${ARCHIVE} not found in SHA256SUMS.txt" >&2
  exit 1
fi

if command -v sha256sum >/dev/null 2>&1; then
  ACTUAL="$(sha256sum "${TMP_DIR}/${ARCHIVE}" | awk '{print tolower($1)}')"
elif command -v shasum >/dev/null 2>&1; then
  ACTUAL="$(shasum -a 256 "${TMP_DIR}/${ARCHIVE}" | awk '{print tolower($1)}')"
else
  echo "Neither sha256sum nor shasum found; refusing unverified install." >&2
  exit 1
fi

if [ "$ACTUAL" != "$EXPECTED" ]; then
  echo "SHA-256 mismatch for ${ARCHIVE}!" >&2
  echo "  expected: ${EXPECTED}" >&2
  echo "  actual:   ${ACTUAL}" >&2
  exit 1
fi

# Reject tar archives with symlinks, hardlinks, device nodes, absolute paths, or '..' traversal before extracting.
if tar -tvzf "${TMP_DIR}/${ARCHIVE}" | awk '
  /^[lhbcps]/ { found = 1 }
  END { exit(found ? 0 : 1) }
'; then
  echo "Archive ${ARCHIVE} contains symlink, hardlink, or special file entries; refusing to extract." >&2
  exit 1
fi
if tar -tzf "${TMP_DIR}/${ARCHIVE}" | awk '
  /^\// || /(^|\/)\.\.(\/|$)/ { found = 1 }
  END { exit(found ? 0 : 1) }
'; then
  echo "Archive ${ARCHIVE} contains unsafe path entries; refusing to extract." >&2
  exit 1
fi

mkdir -p "${INSTALL_DIR}/bin" "${INSTALL_DIR}/share/syntra/stdlib" "${INSTALL_DIR}/docs"
tar -xzf "${TMP_DIR}/${ARCHIVE}" -C "${TMP_DIR}"
STAGE_DIR="${TMP_DIR}/syntra-${VERSION}-${OS_TAG}-${ARCH_TAG}"

# Atomic binary replacement avoids ETXTBSY when upgrading an active installation.
install_bin_atomic() {
  src="$1"
  dst="$2"
  tmp_dst="${dst}.new.$$"
  cp "$src" "$tmp_dst"
  chmod 0755 "$tmp_dst"
  mv -f "$tmp_dst" "$dst"
}

install_bin_atomic "${STAGE_DIR}/bin/syn" "${INSTALL_DIR}/bin/syn"
if [ -f "${STAGE_DIR}/bin/syntra-sandbox-supervisor" ]; then
  install_bin_atomic "${STAGE_DIR}/bin/syntra-sandbox-supervisor" "${INSTALL_DIR}/bin/syntra-sandbox-supervisor"
fi
cp "${STAGE_DIR}/share/syntra/stdlib/"*.syn "${INSTALL_DIR}/share/syntra/stdlib/"
if [ -d "${STAGE_DIR}/docs" ]; then
  cp "${STAGE_DIR}/docs/"* "${INSTALL_DIR}/docs/" 2>/dev/null || true
fi
for lic in LICENSE-MIT LICENSE-APACHE NOTICE; do
  if [ -f "${STAGE_DIR}/${lic}" ]; then
    cp "${STAGE_DIR}/${lic}" "${INSTALL_DIR}/${lic}"
  fi
done

echo ""
echo "Installed Syntra ${VERSION} to ${INSTALL_DIR}"
"${INSTALL_DIR}/bin/syn" --version
echo ""
echo "Add Syntra to your PATH:"
echo "  export PATH=\"${INSTALL_DIR}/bin:\$PATH\""
