#!/usr/bin/env bash
set -euo pipefail

PORT="${JMAIL_TEST_PORT:-8787}"
BASE_URL="http://127.0.0.1:${PORT}"
LOG_FILE="${TMPDIR:-/tmp}/jmail-wrangler.log"

cleanup() {
    if [[ -n "${WRANGLER_PID:-}" ]]; then
        kill "${WRANGLER_PID}" 2>/dev/null || true
        wait "${WRANGLER_PID}" 2>/dev/null || true
    fi
}
trap cleanup EXIT

npx --yes wrangler@4 d1 migrations apply jmail-d1 --local
npx --yes wrangler@4 d1 execute jmail-d1 --local --file tests/seed.sql
npx --yes wrangler@4 dev --local --ip 127.0.0.1 --port "${PORT}" >"${LOG_FILE}" 2>&1 &
WRANGLER_PID=$!

for attempt in $(seq 1 150); do
    if curl --fail --silent "${BASE_URL}/" >/dev/null; then
        break
    fi
    if [[ "${attempt}" == "150" ]]; then
        cat "${LOG_FILE}"
        exit 1
    fi
    sleep 2
done

assert_status() {
    local expected="$1"
    local method="$2"
    local url="$3"
    shift 3
    local actual
    actual="$(curl --silent --output /tmp/jmail-response.json --write-out '%{http_code}' --request "${method}" "$@" "${url}")"
    if [[ "${actual}" != "${expected}" ]]; then
        echo "Expected HTTP ${expected}, got ${actual} from ${method} ${url}" >&2
        cat /tmp/jmail-response.json >&2
        exit 1
    fi
}

assert_status 200 GET "${BASE_URL}/"
assert_status 401 GET "${BASE_URL}/.well-known/jmap"
assert_status 404 GET "${BASE_URL}/not-a-route"

assert_status 200 GET "${BASE_URL}/.well-known/jmap" \
    -H 'Authorization: Bearer a'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
assert data["username"] == "test@example.com"
assert data["primaryAccounts"]["urn:ietf:params:jmap:mail"] == "a"
assert "urn:ietf:params:jmap:core" in data["capabilities"]
assert "urn:ietf:params:jmap:mail" in data["capabilities"]
assert "urn:ietf:params:types:core" not in data["capabilities"]
assert data["eventSourceUrl"] is None
assert data["apiUrl"].endswith("/api")
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:core","urn:ietf:params:jmap:mail"],"methodCalls":[["Core/echo",{"hello":"world"},"c1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
call = data["methodResponses"][0]
assert call[0] == "Core/echo"
assert call[1] == {"hello": "world"}
assert call[2] == "c1"
assert data["sessionState"] == "1"
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Mailbox/get",{"accountId":"a","ids":["a1"]},"m1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
call = data["methodResponses"][0]
assert call[0] == "Mailbox/get"
assert call[1]["accountId"] == "a"
assert call[1]["list"][0]["id"] == "a1"
assert call[1]["notFound"] == []
PY

assert_status 400 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
assert data["type"] == "notJSON"
PY

assert_status 400 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":"urn:ietf:params:jmap:core"}'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
assert data["type"] == "notRequest"
PY

assert_status 201 POST "${BASE_URL}/upload/a" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: text/plain' \
    --data-binary 'hello core blob'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
assert data["accountId"] == "a"
assert data["type"] == "text/plain"
assert data["size"] == len(b"hello core blob")
Path("/tmp/jmail-blob-id").write_text(data["blobId"])
PY

JMAIL_BLOB_ID="$(cat /tmp/jmail-blob-id)"
assert_status 200 GET "${BASE_URL}/download/a/${JMAIL_BLOB_ID}/hello.txt?accept=text%2Fplain" \
    -H 'Authorization: Bearer a'
test "$(cat /tmp/jmail-response.json)" = "hello core blob"

assert_status 406 GET "${BASE_URL}/download/a/${JMAIL_BLOB_ID}/hello.txt?accept=image%2Fpng" \
    -H 'Authorization: Bearer a'

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/query",{"accountId":"a","filter":{"inMailbox":"a1"},"position":0,"limit":25,"calculateTotal":true,"collapseThreads":false},"q1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
call = data["methodResponses"][0]
assert call[0] == "Email/query"
assert call[1]["ids"] == ["email1"]
assert call[1]["total"] == 1
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/get",{"accountId":"a","ids":["email1"]},"e1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
call = data["methodResponses"][0]
assert call[0] == "Email/get"
assert call[1]["list"][0]["id"] == "email1"
assert call[1]["notFound"] == []
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Mailbox/changes",{"accountId":"a","sinceState":"0"},"m2"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
call = data["methodResponses"][0]
assert call[0] == "Mailbox/changes"
assert call[1]["type"] == "unknownMethod"
PY
