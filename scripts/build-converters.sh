#!/usr/bin/env bash
# Build the curl → YAML and Postman → YAML converters (crates/curl-runner-wasm)
# to WebAssembly for the docs site's /tools pages, and copy them in:
#   packages/docs/public/converters/converters.wasm   the module
#   packages/docs/lib/converters/wasm.js (+ .d.ts)     wasm-bindgen's glue
# Both are committed: Vercel builds the site without a Rust toolchain.
# Rerun after changing the converters, then commit the output.
#
# Needs: the wasm32-unknown-unknown target, wasm-bindgen-cli at the version in
# Cargo.lock, and wasm-opt (binaryen) for the size pass (optional).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

want="$(grep -A1 '^name = "wasm-bindgen"$' Cargo.lock | sed -n 's/^version = "\(.*\)"/\1/p')"
have="$(wasm-bindgen --version 2>/dev/null | awk '{print $2}' || true)"
if [ "$have" != "$want" ]; then
  echo "error: need wasm-bindgen $want (have ${have:-none}): cargo install wasm-bindgen-cli --version $want" >&2
  exit 1
fi

cargo build -p curl-runner-wasm --profile wasm --target wasm32-unknown-unknown

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
wasm-bindgen --target web --out-dir "$tmp" --out-name converters \
  target/wasm32-unknown-unknown/wasm/curl_runner_wasm.wasm

if command -v wasm-opt >/dev/null; then
  wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
    --enable-mutable-globals "$tmp/converters_bg.wasm" -o "$tmp/converters_bg.wasm"
else
  echo "warning: wasm-opt not found; the module is larger than it needs to be" >&2
fi

mkdir -p packages/docs/public/converters packages/docs/lib/converters
cp "$tmp/converters_bg.wasm" packages/docs/public/converters/converters.wasm
# The glue's fallback `new URL('converters_bg.wasm', import.meta.url)` makes the
# bundler look for a file next to it. lib/converters always passes the URL.
sed "s|new URL('converters_bg.wasm', import.meta.url)|undefined|" "$tmp/converters.js" \
  > packages/docs/lib/converters/wasm.js
grep -q "import.meta.url" packages/docs/lib/converters/wasm.js && {
  echo "error: wasm-bindgen glue still references import.meta.url" >&2
  exit 1
}
cp "$tmp/converters.d.ts" packages/docs/lib/converters/wasm.d.ts
echo "converters: $(wc -c < packages/docs/public/converters/converters.wasm | tr -d ' ') bytes"
