#!/usr/bin/env bash
# Runs the studio sync e2e scenarios against the server `setup.sh` started.
#   scripts/e2e-sync/run.sh e2e.env [test filter]
# One test thread: the server rate-limits syncs per user (120 a minute).
set -euo pipefail
cd "$(dirname "$0")/../.."
set -a
# shellcheck disable=SC1090
. "$1"
set +a
exec cargo test -p curl-runner-studio "ui::sync::e2e${2:+::$2}" -- --ignored --test-threads=1 --nocapture
