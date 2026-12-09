#!/usr/bin/env bash
# Sets up a local curl-runner server for the studio sync e2e harness
# (crates/curl-runner-studio/src/ui/sync/e2e.rs) and prints the env to run it.
#
#   DATABASE_URL=postgres://user:pw@localhost:5432/postgres PGPASSWORD=pw \
#   PG_EXEC='psql -h localhost -p 5432 -U user' \
#   scripts/e2e-sync/setup.sh > e2e.env
#   scripts/e2e-sync/run.sh e2e.env          # all scenarios (or a name filter as 2nd arg)
#   kill "$(cat "${TMPDIR:-/tmp}/e2e-sync-server.pid")"
#
# PG_EXEC is a psql command that can reach the server (a `docker exec ... psql`
# works too); the script appends `-d <db> -tAc <sql>`.
#
# It creates a fresh database, starts the server binary on $PORT with mail
# pointed at a dead SMTP port (so sign-in codes and invites stay readable in
# `outbox_emails`), signs two users in through the real email-code flow, makes
# a team owned by A, invites B and has B accept. The server's pid goes to
# $E2E_PID_FILE (kill it when done).
set -euo pipefail
cd "$(dirname "$0")/../.."
: "${DATABASE_URL:?}"
: "${PG_EXEC:?}"
PORT="${PORT:-18080}"
DB="e2e_sync_$(date +%s)"
API="http://127.0.0.1:$PORT"
OUT="${TMPDIR:-/tmp}"
LOG="${E2E_LOG:-$OUT/e2e-sync-server.log}"
BASE_URL="${DATABASE_URL%/*}"
q() { $PG_EXEC -d "$DB" -tAc "$1"; }

$PG_EXEC -d postgres -qc "CREATE DATABASE $DB" >&2
cargo build -q -p curl-runner-server >&2
BIN="${CARGO_TARGET_DIR:-target}/debug/curl-runner-server"
DATABASE_URL="$BASE_URL/$DB" SECRET_KEY=e2e-secret-key-e2e-secret-key-0123 SIGNUP=open \
  DEFAULT_PLAN=team PORT="$PORT" SMTP_HOST=127.0.0.1 SMTP_PORT=1 \
  PUBLIC_API_URL="$API" "$BIN" >"$LOG" 2>&1 &
echo "$!" >"${E2E_PID_FILE:-$OUT/e2e-sync-server.pid}"
for _ in $(seq 60); do curl -fs "$API/v1/info" >/dev/null && break; sleep 0.5; done

json() { local body="$1"; shift; curl -fsS -H 'content-type: application/json' "$@" -d "$body"; }
signin() {
  json "{\"email\":\"$1\",\"client\":\"web\"}" "$API/v1/auth/email/start" >/dev/null
  local code=""
  for _ in $(seq 20); do
    code=$(q "SELECT substring(text_body from 'sign-in code is ([0-9]{6})') FROM outbox_emails WHERE to_addr='$1' ORDER BY created_at DESC LIMIT 1")
    [ -n "$code" ] && break
    sleep 0.3
  done
  json "{\"email\":\"$1\",\"code\":\"$code\"}" "$API/v1/auth/email/verify" | jq -r .session
}
A=$(signin alice@e2e.test)
B=$(signin bob@e2e.test)
json '{"slug":"e2e-team","name":"E2E Team"}' -H "authorization: Bearer $A" "$API/v1/teams" >/dev/null
json '{"email":"bob@e2e.test","role":"member"}' -H "authorization: Bearer $A" "$API/v1/teams/e2e-team/invites" >/dev/null
TOK=""
for _ in $(seq 20); do
  TOK=$(q "SELECT substring(text_body from '(cri_[A-Za-z0-9_-]+)') FROM outbox_emails WHERE to_addr='bob@e2e.test' AND text_body LIKE '%cri_%' LIMIT 1")
  [ -n "$TOK" ] && break
  sleep 0.3
done
curl -fsS -X POST -H "authorization: Bearer $B" "$API/v1/invites/$TOK/accept" >/dev/null
cat <<ENV
E2E_SYNC_SERVER=$API
E2E_SYNC_TEAM=e2e-team
E2E_SYNC_SESSION_A=$A
E2E_SYNC_SESSION_B=$B
E2E_SYNC_DB=$DB
ENV
