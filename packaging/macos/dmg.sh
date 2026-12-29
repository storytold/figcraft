# shellcheck shell=bash
# Shared by package.sh and verify.sh after packaging/env.sh has been sourced.

create_dmg() {
  local stage="$1" image="$2"
  # makehybrid -hfs synthesizes FinderInfo on resources (even plain .txt files), invalidating
  # strict bundle verification. create preserves the signed app's metadata. It attaches a
  # temporary device internally: retry transient "Resource busy" failures on release runners.
  retry hdiutil create -ov -fs HFS+ -volname FigCraft -srcfolder "$stage" \
    -format UDZO -imagekey zlib-level=9 "$image"
}

# Assert that a Mach-O binary contains the exact architecture set for $2 (universal|aarch64|x86_64).
assert_macho_archs() {
  local bin="$1" arch="$2" want_archs have_archs
  case "$arch" in
    universal) want_archs="arm64 x86_64" ;;
    aarch64)   want_archs="arm64" ;;
    x86_64)    want_archs="x86_64" ;;
    *)
      echo "error: unsupported macOS arch for lipo check: $arch" >&2
      return 1
      ;;
  esac
  have_archs="$(lipo -archs "$bin" | tr ' ' '\n' | awk 'NF' | sort | paste -sd ' ' -)"
  if [[ "$have_archs" != "$want_archs" ]]; then
    echo "error: $(basename "$bin") architectures mismatch (want: $want_archs, has: $have_archs)" >&2
    return 1
  fi
}

# Smoke-test a built binary with --version when the host can execute $2 (natively or via Rosetta).
smoke_version() {
  local bin="$1" arch="${2:-${ARCH:-universal}}" host_arch
  host_arch="$(uname -m)"
  if [[ "$arch" = universal || ( "$arch" = aarch64 && "$host_arch" = arm64 ) || ( "$arch" = x86_64 && "$host_arch" = x86_64 ) ]]; then
    "$bin" --version
  elif [[ "$arch" = x86_64 ]] && arch -x86_64 /usr/bin/true 2>/dev/null; then
    arch -x86_64 "$bin" --version
  else
    warn "macOS: skipped $(basename "$bin") --version (cannot execute $arch binary on $host_arch host without Rosetta)"
  fi
}

# Check the finished, read-only image and a normal installation copy, without repairing either.
# Integrity is mandatory for ad-hoc builds too; notarization is checked only when requested.
verify_dmg_app() (
  set -euo pipefail
  image="$1"
  notarized="${2:-0}"
  arch="${3:-${ARCH:-}}"
  check_work="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/figcraft-dmg-check.XXXXXX")"
  mounted=0
  # Invoked by the EXIT trap, including failures under errexit. ShellCheck 0.9 calls the
  # nested callback unreachable (SC2317); 0.11 calls it unused (SC2329).
  # shellcheck disable=SC2317,SC2329
  cleanup_dmg_check() {
    local check_exit=$?
    trap - EXIT
    if [[ "$mounted" = 1 ]]; then
      if ! retry hdiutil detach "$check_work/mounted"; then
        echo "error: could not detach $check_work/mounted; leaving its directory intact" >&2
        exit 1
      fi
    fi
    rm -rf "$check_work"
    exit "$check_exit"
  }
  trap cleanup_dmg_check EXIT
  mkdir -p "$check_work/mounted" "$check_work/copied"
  hdiutil attach -readonly -nobrowse -noautoopen -mountpoint "$check_work/mounted" "$image"
  mounted=1

  check_app() {
    local app="$1"
    # Require the app directory itself, not a link to a signed app outside the image.
    if [[ -L "$app" || ! -d "$app" ]]; then
      echo "error: DMG has no FigCraft.app: $app" >&2
      return 1
    fi
    codesign --verify --deep --strict --verbose=2 "$app"
    if [[ -n "$arch" ]]; then
      assert_macho_archs "$app/Contents/MacOS/FigCraft" "$arch"
    fi
    if [[ "$notarized" = 1 ]]; then
      retry xcrun stapler validate "$app"
      retry spctl --assess --type execute -vvv "$app"
    fi
    # The ArtCraft Launcher registers FigCraft for agents only through the CLI beside the app.
    if [[ "${HAS_CLI:-0}" = 1 ]]; then
      local cli="$app/Contents/MacOS/figcraft-cli"
      if [[ -L "$cli" || ! -f "$cli" || ! -x "$cli" ]]; then
        echo "error: FigCraft.app has no executable Contents/MacOS/figcraft-cli: $app" >&2
        return 1
      fi
      if [[ -n "$arch" ]]; then
        assert_macho_archs "$cli" "$arch"
      fi
      smoke_version "$cli" "$arch"
    fi
  }

  check_app "$check_work/mounted/FigCraft.app"
  ditto "$check_work/mounted/FigCraft.app" "$check_work/copied/FigCraft.app"
  check_app "$check_work/copied/FigCraft.app"
)
