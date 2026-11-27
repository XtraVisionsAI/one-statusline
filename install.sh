#!/bin/sh
# one-statusline installer for macOS and Linux.
#
#   curl -fsSL https://raw.githubusercontent.com/XtraVisionsAI/one-statusline/main/install.sh | sh
#
# Downloads the prebuilt binary for this platform from GitHub Releases, verifies
# its SHA-256 checksum, then runs `one-statusline install`, which copies it to
# ~/.claude/one-statusline/ and points statusLine in ~/.claude/settings.json at it.
#
# Arguments are passed to `one-statusline install`, e.g. to replace an existing
# status line:
#
#   curl -fsSL .../install.sh | sh -s -- --force
#
# Environment:
#   ONE_STATUSLINE_VERSION       version to install, e.g. 0.2.0 (default: latest release)
#   ONE_STATUSLINE_DOWNLOAD_URL  base URL of the release downloads, for mirrors
#                                (default: https://github.com/XtraVisionsAI/one-statusline/releases).
#                                A mirror must serve <base>/latest/download/<file> and
#                                <base>/download/v<version>/<file>.

# Everything runs inside main, so a partially downloaded script does nothing.
set -eu

say() {
    printf 'one-statusline: %s\n' "$*" >&2
}

err() {
    say "error: $*"
    exit 1
}

detect_target() {
    os=$(uname -s)
    arch=$(uname -m)
    case "$arch" in
        x86_64 | amd64) arch=x86_64 ;;
        arm64 | aarch64) arch=aarch64 ;;
        *) err "unsupported architecture: $arch" ;;
    esac
    case "$os" in
        Darwin)
            # In a Rosetta shell on Apple Silicon, uname reports x86_64; use the native build.
            if [ "$arch" = x86_64 ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
                arch=aarch64
            fi
            echo "$arch-apple-darwin"
            ;;
        Linux)
            echo "$arch-unknown-linux-musl"
            ;;
        *)
            err "unsupported OS: $os. On Windows, install with: cargo install --git https://github.com/XtraVisionsAI/one-statusline && one-statusline install"
            ;;
    esac
}

download() {
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL --retry 2 -o "$2" "$1"
    elif command -v wget >/dev/null 2>&1; then
        wget -q -O "$2" "$1"
    else
        err "curl or wget is required"
    fi
}

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | cut -d ' ' -f 1
    else
        err "sha256sum or shasum is required to verify the download"
    fi
}

main() {
    base=${ONE_STATUSLINE_DOWNLOAD_URL:-https://github.com/XtraVisionsAI/one-statusline/releases}
    base=${base%/}
    version=${ONE_STATUSLINE_VERSION:-}
    version=${version#v}

    target=$(detect_target)
    asset="one-statusline-$target.tar.gz"
    if [ -n "$version" ]; then
        url="$base/download/v$version"
    else
        url="$base/latest/download"
    fi

    tmp=$(mktemp -d 2>/dev/null || mktemp -d -t one-statusline)
    trap 'rm -rf "$tmp"' EXIT

    say "downloading $asset${version:+ (v$version)}"
    download "$url/$asset" "$tmp/$asset" || err "download failed: $url/$asset"
    download "$url/SHA256SUMS" "$tmp/SHA256SUMS" || err "download failed: $url/SHA256SUMS"

    expected=$(awk -v f="$asset" '$2 == f || $2 == "*" f { print $1 }' "$tmp/SHA256SUMS")
    [ -n "$expected" ] || err "$asset is not listed in SHA256SUMS"
    actual=$(sha256 "$tmp/$asset")
    [ "$expected" = "$actual" ] || err "checksum mismatch for $asset (expected $expected, got $actual)"
    say "checksum verified"

    tar -xzf "$tmp/$asset" -C "$tmp"
    "$tmp/one-statusline" install "$@"
}

main "$@"
