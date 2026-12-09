#!/bin/sh
# Decides which CI jobs a change needs. Reads changed paths (one per line) on
# stdin and prints GitHub Actions outputs:
#   rust=true|false   Rust sources, manifests or the Tests workflow changed
#   docs=true|false   the docs site changed (its feature examples need the CLI)
#   js=true|false     anything Lint and Check covers changed
#   rust-os=<json>    OSes that run the Rust job
#   stub-os=<json>    OSes whose required "Rust (<os>)" check is reported as skipped
# With --all (pushes to main, manual runs) everything runs and stdin is ignored.
set -eu

all='["ubuntu-latest","macos-latest","windows-latest"]'

if [ "${1:-}" = "--all" ]; then
  printf 'rust=true\ndocs=true\njs=true\nrust-os=%s\nstub-os=[]\n' "$all"
  exit 0
fi

rust=false
docs=false
js=false
while IFS= read -r path || [ -n "$path" ]; do
  case "$path" in
    '') continue ;;
    crates/* | Cargo.toml | Cargo.lock | rust-toolchain* | .cargo/* | .github/workflows/tests.yml | scripts/ci-changes.sh | scripts/build-converters.sh)
      rust=true ;;
  esac
  case "$path" in
    packages/docs/*) docs=true ;;
  esac
  case "$path" in
    crates/* | Cargo.toml | Cargo.lock | .changeset/*) ;;
    *) js=true ;;
  esac
done

if [ "$rust" = true ]; then
  run="$all"
  stub='[]'
elif [ "$docs" = true ]; then
  run='["ubuntu-latest"]'
  stub='["macos-latest","windows-latest"]'
else
  run='[]'
  stub="$all"
fi

printf 'rust=%s\ndocs=%s\njs=%s\nrust-os=%s\nstub-os=%s\n' "$rust" "$docs" "$js" "$run" "$stub"
