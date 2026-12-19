#!/usr/bin/env bash
set -euo pipefail

PORT="${JMAIL_TEST_PORT:-8787}"
BASE_URL="http://127.0.0.1:${PORT}"
LOG_FILE="${TMPDIR:-/tmp}/jmail-wrangler.log"

# Set JMAIL_PERSIST_TO to run against a scratch .wrangler state directory
# instead of the repository default. The suite assumes an empty database, so
# this is how to get a clean run without wiping a working local mailbox.
PERSIST_TO="${JMAIL_PERSIST_TO:-}"
PERSIST_ARGS=()
if [[ -n "${PERSIST_TO}" ]]; then
    PERSIST_ARGS=(--persist-to "${PERSIST_TO}")
fi

cleanup() {
    if [[ -n "${WRANGLER_PID:-}" ]]; then
        kill "${WRANGLER_PID}" 2>/dev/null || true
        wait "${WRANGLER_PID}" 2>/dev/null || true
    fi
}
trap cleanup EXIT

# ${arr[@]+...} keeps the expansion safe under `set -u` on bash 3.2, where an
# empty array still counts as unset.
npx --yes wrangler@4 d1 migrations apply jmail-d1 --local ${PERSIST_ARGS[@]+"${PERSIST_ARGS[@]}"}
npx --yes wrangler@4 d1 execute jmail-d1 --local --file tests/seed.sql ${PERSIST_ARGS[@]+"${PERSIST_ARGS[@]}"}
JMAIL_PERSIST_TO="${PERSIST_TO}" bash tests/seed-r2.sh
npx --yes wrangler@4 dev --local --ip 127.0.0.1 --port "${PORT}" ${PERSIST_ARGS[@]+"${PERSIST_ARGS[@]}"} >"${LOG_FILE}" 2>&1 &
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
assert "urn:ietf:params:jmap:submission" in data["capabilities"]
assert "urn:ietf:params:jmap:vacationresponse" in data["capabilities"]
assert "maxMailboxesPerEmail" in data["accounts"]["a"]["accountCapabilities"]["urn:ietf:params:jmap:mail"]
assert data["accounts"]["a"]["accountCapabilities"]["urn:ietf:params:jmap:mail"]["emailQuerySortOptions"] == [
    "receivedAt", "size", "sentAt", "from", "to", "subject",
    "hasKeyword", "allInThreadHaveKeyword", "someInThreadHaveKeyword",
]
assert data["accounts"]["a"]["accountCapabilities"]["urn:ietf:params:jmap:submission"]["maxDelayedSend"] == 0
assert "urn:ietf:params:types:core" not in data["capabilities"]
# RFC 8620 7.3: eventSourceUrl is a template the client fills in, not a URL to
# connect to as-is.
event_source = data["eventSourceUrl"]
assert isinstance(event_source, str) and event_source, data
assert event_source.startswith(data["apiUrl"].removesuffix("/api")), data
for placeholder in ("{types}", "{closeafter}", "{ping}"):
    assert placeholder in event_source, data
assert data["apiUrl"].endswith("/api")
PY

# closeafter=state pushes a single StateChange frame and ends the stream, so the
# request terminates instead of hanging open.
assert_status 200 GET "${BASE_URL}/eventsource/?closeafter=state" \
    -H 'Authorization: Bearer a'
assert_status 401 GET "${BASE_URL}/eventsource/?closeafter=state"
EVENT_SOURCE_BODY="$(curl --silent --max-time 30 "${BASE_URL}/eventsource/?types=Email&closeafter=state" \
    -H 'Authorization: Bearer a')"
python3 - "${EVENT_SOURCE_BODY}" <<'PY'
import json
import sys
body = sys.argv[1]
assert "event: state" in body, body
frames = [line[len("data: "):] for line in body.splitlines() if line.startswith("data: ")]
assert frames, body
change = json.loads(frames[0])
assert change["@type"] == "StateChange", change
assert "Email" in change["changed"]["a"], change
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:submission"],"methodCalls":[["EmailSubmission/get",{"accountId":"a"},"es1"],["EmailSubmission/query",{"accountId":"a","calculateTotal":true},"es2"],["EmailSubmission/changes",{"accountId":"a","sinceState":"1"},"es3"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
assert [call[0] for call in calls] == [
    "EmailSubmission/get",
    "EmailSubmission/query",
    "EmailSubmission/changes",
]
assert calls[0][1]["list"] == []
assert calls[1][1]["ids"] == []
assert calls[1][1]["total"] == 0
assert calls[2][1]["created"] == []
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:submission","urn:ietf:params:jmap:vacationresponse"],"methodCalls":[["Identity/get",{"accountId":"a"},"i1"],["VacationResponse/get",{"accountId":"a"},"v1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
assert calls[0][0] == "Identity/get"
assert calls[0][1]["list"][0]["email"] == "test@example.com"
assert calls[0][1]["list"][0]["mayDelete"] is False
assert calls[1][0] == "VacationResponse/get"
assert calls[1][1]["list"][0]["id"] == "singleton"
assert calls[1][1]["list"][0]["isEnabled"] is False
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:submission"],"methodCalls":[["Identity/set",{"accountId":"a","create":{"newAlias":{"email":"test@example.com","name":"Alias"}}},"i2"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
call = data["methodResponses"][0]
assert call[0] == "Identity/set"
assert call[1]["created"]["newAlias"]["email"] == "test@example.com"
assert data["createdIds"]["newAlias"] == call[1]["created"]["newAlias"]["id"]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:vacationresponse"],"methodCalls":[["VacationResponse/set",{"accountId":"a","update":{"singleton":{"isEnabled":true,"subject":"Away"}}},"v2"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
call = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0]
assert call[0] == "VacationResponse/set"
assert call[1]["updated"] == {"singleton": None}
assert call[1]["oldState"] != call[1]["newState"]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Mailbox/query",{"accountId":"a","filter":{"name":"Inbox"},"calculateTotal":true},"mq1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
call = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0]
assert call[0] == "Mailbox/query"
assert call[1]["ids"] == ["a1"]
assert call[1]["total"] == 1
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
npx --yes wrangler@4 d1 execute jmail-d1 --local ${PERSIST_ARGS[@]+"${PERSIST_ARGS[@]}"} \
    --command "UPDATE emails SET blobId = '${JMAIL_BLOB_ID}' WHERE id = 'email1'"
npx --yes wrangler@4 d1 execute jmail-d1 --local ${PERSIST_ARGS[@]+"${PERSIST_ARGS[@]}"} \
    --command "UPDATE email_body_parts SET blobId = '${JMAIL_BLOB_ID}' WHERE partId = 'part1'"
npx --yes wrangler@4 d1 execute jmail-d1 --local ${PERSIST_ARGS[@]+"${PERSIST_ARGS[@]}"} \
    --command "UPDATE state SET email = email + 1 WHERE id = 'ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb'"
npx --yes wrangler@4 d1 execute jmail-d1 --local ${PERSIST_ARGS[@]+"${PERSIST_ARGS[@]}"} \
    --command "INSERT INTO jmap_changes (apiHash, accountId, objectType, state, objectId, changeType, updatedProperties) SELECT id, 'a', 'email', email, 'email1', 'updated', '[\"blobId\"]' FROM state WHERE id = 'ca978112ca1bbdcafac231b39a23dc4da786eff8147c4e72b9807785afee48bb'"
assert_status 200 GET "${BASE_URL}/download/a/${JMAIL_BLOB_ID}/hello.txt?accept=text%2Fplain" \
    -H 'Authorization: Bearer a'
test "$(cat /tmp/jmail-response.json)" = "hello core blob"

assert_status 406 GET "${BASE_URL}/download/a/${JMAIL_BLOB_ID}/hello.txt?accept=image%2Fpng" \
    -H 'Authorization: Bearer a'

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/changes",{"accountId":"a","sinceState":"1"},"e-changes-blob"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["updated"] == ["email1"]
assert result["updatedProperties"] == ["blobId"]
assert result["newState"] == "2"
PY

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

# Split across two requests: the session advertises maxCallsInRequest of 16.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/query",{"accountId":"a","filter":{"hasKeyword":"$seen"},"calculateTotal":true},"keyword"],["Email/query",{"accountId":"a","filter":{"notKeyword":"$seen"}},"not-keyword"],["Email/query",{"accountId":"a","filter":{"operator":"OR","conditions":[{"inMailbox":"a1"},{"inMailbox":"b1"}]}},"account-scope"],["Email/query",{"accountId":"a","filter":{"inMailboxOtherThan":["a1"]}},"other-than"],["Email/query",{"accountId":"a","filter":{"body":"needle"}},"body"],["Email/query",{"accountId":"a","filter":{"maxSize":260}},"max-size"],["Email/query",{"accountId":"a","sort":[{"property":"receivedAt","isAscending":true},{"property":"size","isAscending":false}]},"sort"],["Email/query",{"accountId":"a","collapseThreads":true,"limit":1,"calculateTotal":true},"collapse"],["Email/query",{"accountId":"a","position":-1,"calculateTotal":true},"negative-position"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path

calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
by_id = {call[2]: call[1] for call in calls}
assert by_id["keyword"]["ids"] == ["email2"]
assert by_id["keyword"]["total"] == 1
assert by_id["not-keyword"]["ids"] == ["email1", "email3"]
assert by_id["account-scope"]["ids"] == ["email1"]
assert by_id["other-than"]["ids"] == ["email2", "email3"]
assert by_id["body"]["ids"] == ["email3"]
assert by_id["max-size"]["ids"] == ["email1"]
assert by_id["sort"]["ids"] == ["email3", "email1", "email2"]
assert by_id["collapse"]["ids"] == ["email2"]
assert by_id["collapse"]["total"] == 2
assert by_id["negative-position"]["position"] == 2
assert by_id["negative-position"]["ids"] == ["email3"]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/query",{"accountId":"a","anchor":"email3","anchorOffset":-1,"limit":2},"anchor"],["Email/query",{"accountId":"a","anchor":"missing"},"missing-anchor"],["Email/query",{"accountId":"a","filter":{"header":["x-test"]}},"header-filter"],["Email/query",{"accountId":"a","filter":{"header":["x-test","other-value"]}},"header-filter-value"],["Email/query",{"accountId":"a","sort":[{"property":"from","isAscending":true}]},"from-sort"],["Email/query",{"accountId":"a","sort":[{"property":"subject","isAscending":true}]},"subject-sort"],["Email/query",{"accountId":"a","sort":[{"property":"hasKeyword","keyword":"$flagged"}]},"keyword-sort"],["Email/query",{"accountId":"a","filter":{"unknownFilter":true}},"unknown-filter"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path

calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
by_id = {call[2]: call[1] for call in calls}
assert by_id["anchor"]["position"] == 1
assert by_id["anchor"]["ids"] == ["email1", "email3"]
assert by_id["missing-anchor"]["type"] == "anchorNotFound"
assert by_id["header-filter"]["ids"] == ["email2", "email3"]
assert by_id["header-filter-value"]["ids"] == ["email3"]
assert by_id["from-sort"]["ids"] == ["email2", "email1", "email3"]
# Base subjects (RFC 5256): "Second thread", "Test message", "Thread newer"
assert by_id["subject-sort"]["ids"] == ["email3", "email1", "email2"]
assert by_id["keyword-sort"]["ids"] == ["email1", "email2", "email3"]
assert by_id["unknown-filter"]["type"] == "unsupportedFilter"
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/query",{"accountId":"a","limit":"invalid"},"invalid-limit"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path

call = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0]
assert call[1]["type"] == "invalidArguments"
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/query",{"accountId":"a","unexpected":true},"unknown-argument"],["Email/query",{"accountId":"a","sort":[{"property":"size","unexpected":true}]},"unknown-comparator-argument"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path

calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
assert all(call[1]["type"] == "invalidArguments" for call in calls)
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/query",{"accountId":"a","filter":{"operator":"AND","conditions":[{"inMailbox":"a2"},{"operator":"NOT","conditions":[{"hasKeyword":"$seen"}]}]}},"nested-not"],["Email/query",{"accountId":"a","filter":{"someInThreadHaveKeyword":"$seen"}},"some-thread"],["Email/query",{"accountId":"a","filter":{"allInThreadHaveKeyword":"$seen"}},"all-thread"],["Email/query",{"accountId":"a","filter":{"noneInThreadHaveKeyword":"$seen"}},"none-thread"],["Email/query",{"accountId":"a","filter":{"hasAttachment":true}},"attachment"],["Email/query",{"accountId":"a","filter":{"before":"2026-01-03T00:00:00Z"}},"before"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path

calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
by_id = {call[2]: call[1] for call in calls}
assert by_id["nested-not"]["ids"] == ["email3"]
assert by_id["some-thread"]["ids"] == ["email2", "email1"]
assert by_id["all-thread"]["ids"] == []
assert by_id["none-thread"]["ids"] == ["email3"]
assert by_id["attachment"]["ids"] == ["email3"]
assert by_id["before"]["ids"] == ["email1", "email3"]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/query",{"accountId":"a","filter":{"body":"part1"}},"body-metadata"],["Email/query",{"accountId":"a","filter":{"text":"needle"}},"text-body"],["Email/query",{"accountId":"a","filter":{"from":"Alice"}},"from-value"],["Email/query",{"accountId":"a","filter":{"from":"name"}},"from-metadata"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path

calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
by_id = {call[2]: call[1] for call in calls}
assert by_id["body-metadata"]["ids"] == []
assert by_id["text-body"]["ids"] == ["email3"]
assert by_id["from-value"]["ids"] == ["email2"]
assert by_id["from-metadata"]["ids"] == []
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/query",{"accountId":"a","filter":{"operator":"AND","conditions":[]}},"empty-and"],["Email/query",{"accountId":"a","filter":{"operator":"OR","conditions":[]}},"empty-or"],["Email/query",{"accountId":"a","filter":{"operator":"NOT","conditions":[]}},"empty-not"],["Email/query",{"accountId":"a","filter":{"operator":"NOT","conditions":[{"inMailbox":"a1"},{"inMailbox":"a2"}]}},"multiple-not"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path

calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
by_id = {call[2]: call[1] for call in calls}
assert by_id["empty-and"]["ids"] == ["email2", "email1", "email3"]
assert by_id["empty-or"]["ids"] == []
assert by_id["empty-not"]["ids"] == ["email2", "email1", "email3"]
assert by_id["multiple-not"]["ids"] == []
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
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Thread/get",{"accountId":"a","ids":["thread1"]},"t1"],["SearchSnippet/get",{"accountId":"a","emailIds":["email1"]},"s1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
assert calls[0][0] == "Thread/get"
assert calls[0][1]["list"][0]["emailIds"] == ["email1", "email2"]
assert calls[1][0] == "SearchSnippet/get"
# Without a filter there are no search terms, so nothing matches (RFC 8621 §5).
assert calls[1][1]["list"][0]["subject"] is None
assert calls[1][1]["list"][0]["preview"] is None
assert calls[1][1]["notFound"] is None
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Mailbox/changes",{"accountId":"a","sinceState":"1"},"m2"],["Thread/changes",{"accountId":"a","sinceState":"1"},"t2"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
assert calls[0][0] == "Mailbox/changes"
assert calls[0][1]["created"] == []
assert calls[0][1]["newState"] == "1"
assert calls[1][0] == "Thread/changes"
assert calls[1][1]["destroyed"] == []
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Mailbox/set",{"accountId":"a","create":{"clientBox":{"name":"Client Box","isSubscribed":true}}},"mbs1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
response = json.loads(Path("/tmp/jmail-response.json").read_text())
result = response["methodResponses"][0][1]
assert result["created"]["clientBox"]["name"] == "Client Box"
Path("/tmp/jmail-created-mailbox").write_text(result["created"]["clientBox"]["id"])
PY

MAILBOX_ID="$(cat /tmp/jmail-created-mailbox)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Mailbox/set\",{\"accountId\":\"a\",\"update\":{\"${MAILBOX_ID}\":{\"name\":\"Client Box Renamed\",\"isSubscribed\":false}}},\"mbs2\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["updated"]
assert result["newState"] != result["oldState"]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{"accountId":"a","update":{"email1":{"keywords":{"$seen":true,"$flagged":true}}}},"eset1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
# RFC 8620 3.4: "updated" maps id -> Foo object or null.  Nothing changed
# outside the patch, so the value must be null (not a list of properties).
assert result["updated"]["email1"] is None
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/get",{"accountId":"a","ids":["email1"]},"eset-get"],["Mailbox/get",{"accountId":"a","ids":["a1"]},"mb-set-get"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
email = calls[0][1]["list"][0]
mailbox = calls[1][1]["list"][0]
assert email["keywords"]["$seen"] is True
assert email["keywords"]["$flagged"] is True
assert email["mailboxIds"] == {"a1": True}
assert mailbox["unreadEmails"] == 0
PY

# Single-property keyword removal. Runs after the get above, which still needs
# $seen present.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{"accountId":"a","update":{"email1":{"keywords/$seen":null}}},"eset-kwnull"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert "email1" in result["updated"], result
assert result["updated"]["email1"] is None, result
assert not result["notUpdated"], result
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/get",{"accountId":"a","ids":["email1"]},"eset-kwnull-get"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
email = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["list"][0]
assert email["keywords"] == {"$flagged": True}, email["keywords"]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Mailbox/set\",{\"accountId\":\"a\",\"destroy\":[\"${MAILBOX_ID}\"]},\"mbs3\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["destroyed"]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{"accountId":"a","destroy":["email1"]},"eset2"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["destroyed"] == ["email1"]
PY

# ============================================================================
# RFC 8621 additions: header properties, Email/set create, Email/import,
# Email/parse, Email/copy, Mailbox/set onDestroyRemoveEmails, queryChanges,
# and SearchSnippet filtering.
# ============================================================================

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/get",{"accountId":"a","ids":["email2"],"properties":["id","header:x-test","header:From:asAddresses","header:Date:asDate","header:X-Test:all","header:nope"]},"hdr1"],["Email/get",{"accountId":"a","ids":["email2"],"properties":["header:Subject:asAddresses"]},"hdr2"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
email = calls[0][1]["list"][0]
# Response keys keep the capitalization used in the request.
assert email["header:x-test"] == "header-value"
assert email["header:From:asAddresses"] == [{"name": "Alice", "email": "alice@example.com"}]
assert email["header:Date:asDate"] == "2026-01-03T00:00:00Z"
assert email["header:X-Test:all"] == ["header-value"]
assert email["header:nope"] is None
# A forbidden parsed form rejects the whole method call.
assert calls[1][1]["type"] == "invalidArguments"
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{"accountId":"a","create":{"created1":{"mailboxIds":{"a1":true},"keywords":{"$flagged":true},"subject":"Created mail","from":[{"name":"Test","email":"test@example.com"}],"to":[{"email":"friend@example.com"}],"header:X-Created":"created-yes","textBody":[{"partId":"t1","type":"text/plain"}],"bodyValues":{"t1":{"value":"Hello created world","isEncodingProblem":false,"isTruncated":false}}}}},"create1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
result = data["methodResponses"][0][1]
created = result["created"]["created1"]
assert created["id"] and created["blobId"] and created["threadId"]
assert created["size"] > 0
# createdIds is keyed by the creation id, not the method call id.
assert data["createdIds"]["created1"] == created["id"]
Path("/tmp/jmail-created-email").write_text(created["id"])
Path("/tmp/jmail-created-blob").write_text(created["blobId"])
PY

CREATED_ID="$(cat /tmp/jmail-created-email)"
CREATED_BLOB="$(cat /tmp/jmail-created-blob)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/get\",{\"accountId\":\"a\",\"ids\":[\"${CREATED_ID}\"],\"properties\":[\"id\",\"subject\",\"from\",\"to\",\"keywords\",\"mailboxIds\",\"messageId\",\"sentAt\",\"preview\",\"textBody\",\"bodyValues\",\"header:x-created\"],\"fetchTextBodyValues\":true},\"create-get\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
email = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["list"][0]
created_id = Path("/tmp/jmail-created-email").read_text()
assert email["subject"] == "Created mail"
assert email["from"] == [{"name": "Test", "email": "test@example.com"}]
assert email["to"] == [{"name": None, "email": "friend@example.com"}]
assert email["keywords"] == {"$flagged": True}
assert email["mailboxIds"] == {"a1": True}
# Message-ID and Date are generated when absent.
assert email["messageId"] == [f"{created_id}@example.com"]
assert email["sentAt"] is not None
assert email["preview"] == "Hello created world"
assert email["textBody"][0]["partId"] == "1"
# The builder terminates text bodies with CRLF, which parses back as one LF.
assert email["bodyValues"]["1"]["value"] == "Hello created world\n"
assert email["header:x-created"] == "created-yes"
PY

# A create that names no mailboxIds lands in a default mailbox. Clients building
# a message to send routinely omit the property, and a hard rejection there
# surfaces as an opaque invalidProperties error.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{"accountId":"a","create":{"noBox":{"subject":"No mailboxIds"},"emptyBox":{"mailboxIds":{},"subject":"Empty mailboxIds"},"nullBox":{"mailboxIds":null,"subject":"Null mailboxIds"}}},"default-box-create"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["notCreated"] == {}, result
assert result["created"].keys() == {"noBox", "emptyBox", "nullBox"}, result
ids = [email["id"] for email in result["created"].values()]
Path("/tmp/jmail-default-box-ids").write_text(json.dumps(ids))
PY

DEFAULT_BOX_IDS="$(python3 -c 'import json; print(json.dumps(json.load(open("/tmp/jmail-default-box-ids"))))')"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/get\",{\"accountId\":\"a\",\"ids\":${DEFAULT_BOX_IDS},\"properties\":[\"id\",\"mailboxIds\"]},\"default-box-get\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
# The seeded account leaves role unset, so the default is the first mailbox.
for email in result["list"]:
    assert email["mailboxIds"] == {"a1": True}, email
assert len(result["list"]) == 3
PY

# Mailbox ids the server does not know are still a client error rather than a
# silent default, so an empty map is the only shape that falls back.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{"accountId":"a","create":{"unknownBox":{"mailboxIds":{"nope":true},"subject":"Unknown mailbox"},"stringBox":{"mailboxIds":{"a1":"yes"},"subject":"Non-boolean mailbox"}}},"default-box-invalid"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["created"] == {}, result
assert set(result["notCreated"]) == {"unknownBox", "stringBox"}, result
for entry in result["notCreated"].values():
    assert entry["type"] == "invalidProperties", entry
    assert entry["properties"] == ["mailboxIds"], entry
PY

# A draft created without a from property gets the account address, because
# delivery requires the message From header to match the envelope sender.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{"accountId":"a","create":{"created2":{"mailboxIds":{"a1":true},"subject":"Default sender","to":[{"email":"friend@example.com"}],"textBody":[{"partId":"t2","type":"text/plain"}],"bodyValues":{"t2":{"value":"No from header","isEncodingProblem":false,"isTruncated":false}}}}},"create2"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
Path("/tmp/jmail-default-sender-email").write_text(
    data["methodResponses"][0][1]["created"]["created2"]["id"]
)
PY

DEFAULT_SENDER_ID="$(cat /tmp/jmail-default-sender-email)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/get\",{\"accountId\":\"a\",\"ids\":[\"${DEFAULT_SENDER_ID}\"],\"properties\":[\"id\",\"from\",\"to\"]},\"default-sender-get\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
email = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["list"][0]
assert email["from"] == [{"name": None, "email": "test@example.com"}]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\",\"urn:ietf:params:jmap:submission\"],\"methodCalls\":[[\"EmailSubmission/set\",{\"accountId\":\"a\",\"create\":{\"sub1\":{\"identityId\":\"default-a\",\"emailId\":\"${DEFAULT_SENDER_ID}\"}}},\"sub1\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
submission = result["created"]["sub1"]
assert submission["id"]
assert submission["identityId"] == "default-a"
assert submission["undoStatus"] == "final"
assert submission["envelope"]["mailFrom"] == {"email": "test@example.com"}
assert submission["envelope"]["rcptTo"] == [{"email": "friend@example.com"}]
assert result["notCreated"] == {}
PY

# Mail whose From header names someone else cannot be delivered under the
# identity address. email1 is already destroyed by the Email/set destroy test,
# so this builds its own draft rather than reusing a seeded message.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail","urn:ietf:params:jmap:submission"],"methodCalls":[["Email/set",{"accountId":"a","create":{"spoofed":{"mailboxIds":{"a1":true},"subject":"Spoofed sender","from":[{"email":"bob@example.com"}],"to":[{"email":"friend@example.com"}],"textBody":[{"partId":"t3","type":"text/plain"}],"bodyValues":{"t3":{"value":"Not my address","isEncodingProblem":false,"isTruncated":false}}}}},"spoofed-create"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
Path("/tmp/jmail-spoofed-email").write_text(
    data["methodResponses"][0][1]["created"]["spoofed"]["id"]
)
PY

SPOOFED_ID="$(cat /tmp/jmail-spoofed-email)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:submission\"],\"methodCalls\":[[\"EmailSubmission/set\",{\"accountId\":\"a\",\"create\":{\"sub2\":{\"identityId\":\"default-a\",\"emailId\":\"${SPOOFED_ID}\"}}},\"sub2\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["created"] == {}
assert result["notCreated"]["sub2"]["type"] == "sendFailed"
PY

printf 'From: bob@example.com\r\nTo: test@example.com\r\nSubject: Imported\r\nDate: Wed, 17 Dec 2025 10:00:00 +0000\r\nReceived: from mail.example.com by jmail for <test@example.com>; Thu, 16 Oct 2025 08:00:00 +0000\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nImported body\r\n' >/tmp/jmail-import.eml
assert_status 201 POST "${BASE_URL}/upload/a" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: message/rfc822' \
    --data-binary @/tmp/jmail-import.eml
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
assert data["accountId"] == "a"
Path("/tmp/jmail-import-blob").write_text(data["blobId"])
PY

IMPORT_BLOB="$(cat /tmp/jmail-import-blob)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/import\",{\"accountId\":\"a\",\"emails\":{\"import1\":{\"blobId\":\"${IMPORT_BLOB}\",\"mailboxIds\":{\"a2\":true},\"keywords\":{\"\$flagged\":true}},\"import2\":{\"blobId\":\"${IMPORT_BLOB}\",\"mailboxIds\":{\"a2\":true}}}},\"import-call\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
imported = result["created"]["import1"]
# Import keeps the original blob id.
assert imported["blobId"] == Path("/tmp/jmail-import-blob").read_text()
assert imported["id"] and imported["threadId"] and imported["size"] > 0
# Re-importing the same blob reports alreadyExists.
assert result["notCreated"]["import2"]["type"] == "alreadyExists"
assert result["notCreated"]["import2"]["existingId"] == imported["id"]
Path("/tmp/jmail-imported-email").write_text(imported["id"])
PY

IMPORTED_ID="$(cat /tmp/jmail-imported-email)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/get\",{\"accountId\":\"a\",\"ids\":[\"${IMPORTED_ID}\"],\"properties\":[\"id\",\"subject\",\"from\",\"mailboxIds\",\"keywords\",\"receivedAt\"]},\"import-get\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
email = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["list"][0]
assert email["subject"] == "Imported"
assert email["from"] == [{"name": None, "email": "bob@example.com"}]
assert email["mailboxIds"] == {"a2": True}
assert email["keywords"] == {"$flagged": True}
# receivedAt defaults to the most recent Received header date.
assert email["receivedAt"] == "2025-10-16T08:00:00Z"
PY

printf 'this is not a message at all\r\n\r\nno headers here\r\n' >/tmp/jmail-garbage.eml
assert_status 201 POST "${BASE_URL}/upload/a" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: text/plain' \
    --data-binary @/tmp/jmail-garbage.eml
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
Path("/tmp/jmail-garbage-blob").write_text(data["blobId"])
PY

GARBAGE_BLOB="$(cat /tmp/jmail-garbage-blob)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/parse\",{\"accountId\":\"a\",\"blobIds\":[\"${IMPORT_BLOB}\",\"missingblob\"],\"properties\":[\"id\",\"subject\",\"from\",\"mailboxIds\",\"keywords\",\"header:Subject\"]},\"parse1\"],[\"Email/parse\",{\"accountId\":\"a\",\"blobIds\":[\"${GARBAGE_BLOB}\"]},\"parse2\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
import_blob = Path("/tmp/jmail-import-blob").read_text()
garbage_blob = Path("/tmp/jmail-garbage-blob").read_text()
parsed = calls[0][1]["parsed"][import_blob]
# Parsed emails have no id, mailboxIds, keywords, or receivedAt.
assert parsed["id"] is None
assert parsed["mailboxIds"] is None
assert parsed["keywords"] is None
assert parsed["subject"] == "Imported"
assert parsed["from"] == [{"name": None, "email": "bob@example.com"}]
assert parsed["header:Subject"] == "Imported"
assert calls[0][1]["notFound"] == ["missingblob"]
assert calls[0][1]["notParsable"] is None
assert calls[1][1]["parsed"] is None
assert calls[1][1]["notParsable"] == [garbage_blob]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/copy\",{\"fromAccountId\":\"a\",\"accountId\":\"b\",\"create\":{\"copy1\":{\"id\":\"${CREATED_ID}\",\"mailboxIds\":{\"b1\":true}}}},\"copy1\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
call = data["methodResponses"][0]
assert call[0] == "Email/copy"
result = call[1]
assert result["fromAccountId"] == "a"
assert result["accountId"] == "b"
copied = result["created"]["copy1"]
assert copied["id"] and copied["threadId"] and copied["size"] > 0
# The copy gets its own blob in the destination account.
assert copied["blobId"] != Path("/tmp/jmail-created-blob").read_text()
Path("/tmp/jmail-copied-email").write_text(copied["id"])
PY

COPIED_ID="$(cat /tmp/jmail-copied-email)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/get\",{\"accountId\":\"b\",\"ids\":[\"${COPIED_ID}\"],\"properties\":[\"id\",\"subject\",\"mailboxIds\"]},\"copy-get\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
email = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["list"][0]
assert email["subject"] == "Created mail"
assert email["mailboxIds"] == {"b1": True}
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{"accountId":"a","create":{"copySrc":{"mailboxIds":{"a1":true},"subject":"Copy source"}}},"create-src"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
Path("/tmp/jmail-copy-src").write_text(result["created"]["copySrc"]["id"])
PY

COPY_SRC_ID="$(cat /tmp/jmail-copy-src)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/copy\",{\"fromAccountId\":\"a\",\"accountId\":\"b\",\"onSuccessDestroyOriginal\":true,\"create\":{\"copy2\":{\"id\":\"${COPY_SRC_ID}\"}}},\"copy2\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
copy_src = Path("/tmp/jmail-copy-src").read_text()
# onSuccessDestroyOriginal produces a second Email/set response with the
# same call id.
assert [call[0] for call in calls] == ["Email/copy", "Email/set"]
assert calls[0][2] == "copy2" and calls[1][2] == "copy2"
assert calls[0][1]["created"]["copy2"]["id"]
assert calls[1][1]["accountId"] == "a"
assert calls[1][1]["destroyed"] == [copy_src]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/get\",{\"accountId\":\"a\",\"ids\":[\"${COPY_SRC_ID}\"],\"properties\":[\"id\"]},\"copy-src-get\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["list"] == []
assert len(result["notFound"]) == 1
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Mailbox/set",{"accountId":"a","create":{"temp1":{"name":"Temp Box"}}},"odre-mb1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
Path("/tmp/jmail-temp1").write_text(result["created"]["temp1"]["id"])
PY

TEMP1_ID="$(cat /tmp/jmail-temp1)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/set\",{\"accountId\":\"a\",\"update\":{\"email2\":{\"mailboxIds\":{\"a2\":true,\"${TEMP1_ID}\":true}}}},\"odre-move1\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert "email2" in result["updated"] and result["updated"]["email2"] is None, result["updated"]
PY

# Destroying a mailbox with emails is blocked without onDestroyRemoveEmails.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Mailbox/set\",{\"accountId\":\"a\",\"destroy\":[\"${TEMP1_ID}\"]},\"odre-destroy1\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["destroyed"] == []
temp1 = Path("/tmp/jmail-temp1").read_text()
assert result["notDestroyed"][temp1]["type"] == "mailboxHasEmail"
PY

# With onDestroyRemoveEmails the emails are removed from the mailbox;
# email2 stays in a2, so it is not destroyed.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Mailbox/set\",{\"accountId\":\"a\",\"onDestroyRemoveEmails\":true,\"destroy\":[\"${TEMP1_ID}\"]},\"odre-destroy2\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["destroyed"] == [Path("/tmp/jmail-temp1").read_text()]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/get",{"accountId":"a","ids":["email2"],"properties":["id","mailboxIds"]},"odre-get1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
email = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["list"][0]
assert email["mailboxIds"] == {"a2": True}
PY

# RFC 8620 3.4 and 5.3: an object-valued patch merges into the stored object,
# so naming one mailbox leaves the others alone.  Clients that move a draft out
# of Drafts send exactly this shape and must not lose their other mailboxes.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{"accountId":"a","update":{"email2":{"mailboxIds":{"a1":true}}}},"merge-add"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["updated"]["email2"] is None, result["updated"]
assert result["notUpdated"] == {}, result["notUpdated"]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/get",{"accountId":"a","ids":["email2"],"properties":["id","mailboxIds"]},"merge-get1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
email = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["list"][0]
assert email["mailboxIds"] == {"a1": True, "a2": True}, email["mailboxIds"]
PY

# A patch that would leave the Email with no Mailbox is rejected whole, because
# an Email is only reachable through its mailboxes.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{"accountId":"a","update":{"email2":{"mailboxIds":{"a1":null,"a2":null}}}},"merge-empty"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["updated"] == {}, result["updated"]
assert result["notUpdated"]["email2"] == {
    "type": "invalidProperties",
    "properties": ["mailboxIds"],
}, result["notUpdated"]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/get",{"accountId":"a","ids":["email2"],"properties":["id","mailboxIds"]},"merge-get2"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
email = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["list"][0]
# The rejected patch changed nothing, so both memberships survived.
assert email["mailboxIds"] == {"a1": True, "a2": True}, email["mailboxIds"]
PY

# null removes a single membership; a2, which the patch does not name, stays.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{"accountId":"a","update":{"email2":{"mailboxIds":{"a1":null}}}},"merge-remove"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["updated"]["email2"] is None, result["updated"]
assert result["notUpdated"] == {}, result["notUpdated"]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/get",{"accountId":"a","ids":["email2"],"properties":["id","mailboxIds"]},"merge-get3"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
email = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["list"][0]
assert email["mailboxIds"] == {"a2": True}, email["mailboxIds"]
PY

# Unknown ids in one patch report the property once, not once per id.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{"accountId":"a","update":{"email2":{"mailboxIds":{"nope":null,"alsoNope":true}}}},"merge-dup"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["notUpdated"]["email2"]["properties"] == ["mailboxIds"], result["notUpdated"]
PY

# Emails only in the destroyed mailbox are destroyed with it.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Mailbox/set",{"accountId":"a","create":{"temp2":{"name":"Temp Box 2"}}},"odre-mb2"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
Path("/tmp/jmail-temp2").write_text(result["created"]["temp2"]["id"])
PY

TEMP2_ID="$(cat /tmp/jmail-temp2)"
# mailboxIds patches merge, so moving email3 out of a2 has to say so explicitly.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/set\",{\"accountId\":\"a\",\"update\":{\"email3\":{\"mailboxIds\":{\"a2\":false,\"${TEMP2_ID}\":true}}}},\"odre-move2\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert "email3" in result["updated"] and result["updated"]["email3"] is None, result["updated"]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Mailbox/set\",{\"accountId\":\"a\",\"onDestroyRemoveEmails\":true,\"destroy\":[\"${TEMP2_ID}\"]},\"odre-destroy3\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["destroyed"] == [Path("/tmp/jmail-temp2").read_text()]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/get",{"accountId":"a","ids":["email3"],"properties":["id"]},"odre-get2"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["list"] == []
assert len(result["notFound"]) == 1
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/query",{"accountId":"a","filter":{"inMailbox":"a2"}},"qc-query"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
call = data["methodResponses"][0]
assert call[0] == "Email/query"
assert call[1]["canCalculateChanges"] is True
imported = Path("/tmp/jmail-imported-email").read_text()
# receivedAt DESC: email2 (2026-01-03), then the imported email (2025-10-16).
assert call[1]["ids"] == ["email2", imported]
Path("/tmp/jmail-qc-state").write_text(call[1]["queryState"])
PY

# Two changes to the query: email2 leaves a2, and a new QC email joins a2.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/set",{"accountId":"a","update":{"email2":{"mailboxIds":{"a2":false,"a1":true}}},"create":{"qc1":{"mailboxIds":{"a1":true},"subject":"QC mail","receivedAt":"2026-01-02T00:00:00Z"}}},"qc-change1"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
data = json.loads(Path("/tmp/jmail-response.json").read_text())
result = data["methodResponses"][0][1]
assert "email2" in result["updated"] and result["updated"]["email2"] is None, result["updated"]
Path("/tmp/jmail-qc-email").write_text(result["created"]["qc1"]["id"])
PY

QC_ID="$(cat /tmp/jmail-qc-email)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/set\",{\"accountId\":\"a\",\"update\":{\"${QC_ID}\":{\"mailboxIds\":{\"a1\":true,\"a2\":true}}}},\"qc-change2\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
qc_id = Path("/tmp/jmail-qc-email").read_text()
assert qc_id in result["updated"] and result["updated"][qc_id] is None, result["updated"]
PY

QC_STATE="$(cat /tmp/jmail-qc-state)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/queryChanges\",{\"accountId\":\"a\",\"sinceQueryState\":\"${QC_STATE}\",\"filter\":{\"inMailbox\":\"a2\"},\"maxChanges\":1},\"qc-too-many\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
call = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0]
assert call[1]["type"] == "tooManyChanges"
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/queryChanges\",{\"accountId\":\"a\",\"sinceQueryState\":\"${QC_STATE}\",\"filter\":{\"inMailbox\":\"a2\"}},\"qc-diff\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
call = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0]
assert call[0] == "Email/queryChanges"
result = call[1]
assert result["oldQueryState"] == Path("/tmp/jmail-qc-state").read_text()
assert result["removed"] == ["email2"]
# The new a2 results, receivedAt DESC: the QC email (2026-01-02), then the
# imported email (2025-10-16).
assert result["added"] == [{"id": Path("/tmp/jmail-qc-email").read_text(), "index": 0}]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/queryChanges",{"accountId":"a","sinceQueryState":"999999999"},"qc-unknown-state"],["Email/queryChanges",{"accountId":"a"},"qc-no-state"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
assert calls[0][1]["type"] == "cannotCalculateChanges"
assert calls[1][1]["type"] == "invalidArguments"
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Mailbox/query",{"accountId":"a"},"mqc-query"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
call = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0]
assert call[0] == "Mailbox/query"
assert call[1]["canCalculateChanges"] is True
# Sorted by name ascending: Archive (a2), Inbox (a1).
assert call[1]["ids"] == ["a2", "a1"]
Path("/tmp/jmail-mqc-state").write_text(call[1]["queryState"])
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Mailbox/set",{"accountId":"a","create":{"qcBox":{"name":"QC Box"}}},"mqc-create"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
Path("/tmp/jmail-qc-box").write_text(result["created"]["qcBox"]["id"])
PY

MQC_STATE="$(cat /tmp/jmail-mqc-state)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Mailbox/queryChanges\",{\"accountId\":\"a\",\"sinceQueryState\":\"${MQC_STATE}\"},\"mqc-diff\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
qc_box = Path("/tmp/jmail-qc-box").read_text()
assert result["removed"] == []
# "Archive" < "Inbox" < "QC Box" sorted by name ascending.
assert result["added"] == [{"id": qc_box, "index": 2}]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:submission"],"methodCalls":[["EmailSubmission/query",{"accountId":"a"},"esqc-query"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
call = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0]
assert call[0] == "EmailSubmission/query"
assert call[1]["canCalculateChanges"] is True
Path("/tmp/jmail-esqc-state").write_text(call[1]["queryState"])
PY

ESQC_STATE="$(cat /tmp/jmail-esqc-state)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:submission\"],\"methodCalls\":[[\"EmailSubmission/queryChanges\",{\"accountId\":\"a\",\"sinceQueryState\":\"${ESQC_STATE}\"},\"esqc-diff\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["oldQueryState"] == Path("/tmp/jmail-esqc-state").read_text()
assert result["removed"] == []
assert result["added"] == []
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"SearchSnippet/get\",{\"accountId\":\"a\",\"filter\":{\"text\":\"imported\"},\"emailIds\":[\"email2\",\"${IMPORTED_ID}\"]},\"ss1\"],[\"SearchSnippet/get\",{\"accountId\":\"a\",\"filter\":{\"unknown\":true},\"emailIds\":[\"email2\"]},\"ss2\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
imported = Path("/tmp/jmail-imported-email").read_text()
snippets = {item["emailId"]: item for item in calls[0][1]["list"]}
# email2 does not match the filter term.
assert snippets["email2"]["subject"] is None
assert snippets["email2"]["preview"] is None
# The imported email matches in subject and body; matches are wrapped in
# <mark> tags and matched case-insensitively.
assert snippets[imported]["subject"] == "<mark>Imported</mark>"
assert snippets[imported]["preview"] == "<mark>Imported</mark> body"
assert calls[1][1]["type"] == "unsupportedFilter"
PY

# ---------------------------------------------------------------------------
# Inbound mail. Miniflare exposes the `email` event handler at
# /cdn-cgi/local/email with `from`/`to` query parameters and the raw RFC 5322
# message in the body; a Message-ID header is required or the trigger answers
# 400. These messages exercise the recipient lookup, inbox delivery, and reply
# threading.
# ---------------------------------------------------------------------------

deliver_inbound() {
    local from="$1"
    local to="$2"
    local message_file="$3"
    curl --silent --output /tmp/jmail-inbound.json --write-out '%{http_code}' \
        --request POST \
        "${BASE_URL}/cdn-cgi/local/email?from=${from}&to=${to}" \
        --data-binary "@${message_file}"
}

assert_delivered() {
    local status
    status="$(deliver_inbound "$1" "$2" "$3")"
    if [[ "${status}" != "200" ]]; then
        echo "Expected HTTP 200 from the local email trigger, got ${status}" >&2
        cat /tmp/jmail-inbound.json >&2
        exit 1
    fi
}

# Inbound mail goes to the account's "inbox"-rolled mailbox. The seeded
# mailboxes carry no roll, and earlier sections created others, so create one
# here and assert delivery against the id it reports.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Mailbox/set",{"accountId":"a","create":{"inboundBox":{"name":"Inbound probe","role":"inbox"}}},"inb-mb"]],"createdIds":null}'
INB_MAILBOX="$(python3 -c 'import json,pathlib;print(json.loads(pathlib.Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["created"]["inboundBox"]["id"])')"
export INB_MAILBOX

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/query\",{\"accountId\":\"a\",\"filter\":{\"inMailbox\":\"${INB_MAILBOX}\"}},\"inb-state\"]],\"createdIds\":null}"
INB_STATE="$(python3 -c 'import json,pathlib;print(json.loads(pathlib.Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["queryState"])')"

cat >/tmp/jmail-inbound-routed.eml <<'EOF'
From: Sender One <sender@example.com>
To: test@example.com
Subject: Routed delivery probe
Date: Fri, 20 Dec 2026 10:00:00 +0000
Message-ID: <inbound-routed@example.com>

Routed delivery probe body text
EOF

# A message for a known account address lands in that account's inbox.
assert_delivered sender@example.com test@example.com /tmp/jmail-inbound-routed.eml
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/query\",{\"accountId\":\"a\",\"filter\":{\"inMailbox\":\"${INB_MAILBOX}\",\"text\":\"Routed delivery probe\"}},\"inb-q\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
call = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0]
assert call[0] == "Email/query", call
assert len(call[1]["ids"]) == 1, call
Path("/tmp/jmail-inbound-email").write_text(call[1]["ids"][0])
PY

INBOUND_ID="$(cat /tmp/jmail-inbound-email)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/get\",{\"accountId\":\"a\",\"ids\":[\"${INBOUND_ID}\"],\"properties\":[\"threadId\",\"mailboxIds\",\"subject\",\"from\",\"to\",\"messageId\",\"size\",\"sentAt\",\"receivedAt\",\"preview\"]},\"inb-get\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
import os
import re
from pathlib import Path
email = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["list"][0]
assert email["subject"] == "Routed delivery probe", email
assert email["from"] == [{"name": "Sender One", "email": "sender@example.com"}], email
assert email["to"] == [{"name": None, "email": "test@example.com"}], email
assert email["messageId"] == ["inbound-routed@example.com"], email
assert email["mailboxIds"] == {os.environ["INB_MAILBOX"]: True}, email
assert email["preview"] == "Routed delivery probe body text", email
assert email["sentAt"] == "2026-12-20T10:00:00Z", email
assert re.fullmatch(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z", email["receivedAt"]), email
raw = Path("/tmp/jmail-inbound-routed.eml").read_bytes()
assert email["size"] == len(raw), (email["size"], len(raw))
Path("/tmp/jmail-inbound-thread").write_text(email["threadId"])
PY

cat >/tmp/jmail-inbound-reply.eml <<'EOF'
From: Sender One <sender@example.com>
To: test@example.com
Subject: Re: Thread newer
Date: Fri, 20 Dec 2026 10:05:00 +0000
Message-ID: <inbound-reply@example.com>
In-Reply-To: <message2@example.com>
References: <message2@example.com>

Reply body for the seeded thread
EOF

# A reply whose In-Reply-To names a stored message joins that message's thread
# instead of starting a new one. It references email2 rather than email1
# because the Email/set destroy test above already removed email1.
assert_delivered sender@example.com test@example.com /tmp/jmail-inbound-reply.eml
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Email/query",{"accountId":"a","filter":{"text":"Reply body for the seeded thread"}},"inb-reply-q"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
call = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0]
assert call[0] == "Email/query", call
assert len(call[1]["ids"]) == 1, call
Path("/tmp/jmail-inbound-reply-email").write_text(call[1]["ids"][0])
PY

INBOUND_REPLY_ID="$(cat /tmp/jmail-inbound-reply-email)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/get\",{\"accountId\":\"a\",\"ids\":[\"${INBOUND_REPLY_ID}\"],\"properties\":[\"threadId\",\"inReplyTo\",\"references\",\"mailboxIds\"]},\"inb-reply-get\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
import os
from pathlib import Path
email = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["list"][0]
assert email["inReplyTo"] == ["message2@example.com"], email
assert email["references"] == ["message2@example.com"], email
assert email["mailboxIds"] == {os.environ["INB_MAILBOX"]: True}, email
# thread1 holds the seeded email2, whose Message-ID is message2@example.com.
assert email["threadId"] == "thread1", email
PY

cat >/tmp/jmail-inbound-catchall.eml <<'EOF'
From: Stranger <stranger@example.net>
To: nobody@not-an-account.test
Subject: Catch-all delivery probe
Date: Fri, 20 Dec 2026 10:10:00 +0000
Message-ID: <inbound-catchall@example.com>

Catch-all delivery probe body text
EOF

# An address no account owns is still accepted, into the primary account's
# inbox, rather than rejected at the SMTP boundary.
assert_delivered stranger@example.net nobody@not-an-account.test /tmp/jmail-inbound-catchall.eml
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/query\",{\"accountId\":\"a\",\"filter\":{\"inMailbox\":\"${INB_MAILBOX}\",\"text\":\"Catch-all delivery probe\"}},\"inb-catchall-q\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
call = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0]
assert call[0] == "Email/query", call
assert len(call[1]["ids"]) == 1, call
Path("/tmp/jmail-inbound-catchall-email").write_text(call[1]["ids"][0])
PY

INBOUND_CATCHALL_ID="$(cat /tmp/jmail-inbound-catchall-email)"
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/get\",{\"accountId\":\"a\",\"ids\":[\"${INBOUND_CATCHALL_ID}\"],\"properties\":[\"to\",\"messageId\",\"mailboxIds\",\"threadId\"]},\"inb-catchall-get\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
import os
from pathlib import Path
email = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["list"][0]
assert email["to"] == [{"name": None, "email": "nobody@not-an-account.test"}], email
assert email["messageId"] == ["inbound-catchall@example.com"], email
assert email["mailboxIds"] == {os.environ["INB_MAILBOX"]: True}, email
# No stored message shares its Message-ID, so it gets a fresh thread.
assert email["threadId"] not in ("thread1", "thread2"), email
assert email["threadId"] != Path("/tmp/jmail-inbound-thread").read_text(), email
PY

# Every inbound delivery shows up in Inbox state tracking, which is what drives
# clients that poll Email/queryChanges.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/queryChanges\",{\"accountId\":\"a\",\"filter\":{\"inMailbox\":\"${INB_MAILBOX}\"},\"sinceQueryState\":\"${INB_STATE}\"},\"inb-changes\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["removed"] == [], result
expected = {
    Path("/tmp/jmail-inbound-email").read_text(),
    Path("/tmp/jmail-inbound-reply-email").read_text(),
    Path("/tmp/jmail-inbound-catchall-email").read_text(),
}
assert {entry["id"] for entry in result["added"]} == expected, result
PY

rm -f /tmp/jmail-inbound-routed.eml /tmp/jmail-inbound-reply.eml /tmp/jmail-inbound-catchall.eml

# ---------------------------------------------------------------------------
# Sending a draft.  EmailSubmission/set hands the message to the delivery
# binding and only then moves the Email out of Drafts, which is what stops a
# client from carrying on showing a sent message as a draft.  The seeded
# mailboxes carry no roll, so this creates the two rolls it needs; it runs last
# because Mailbox/query asserts the seeded mailbox set above.
# ---------------------------------------------------------------------------

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Mailbox/set",{"accountId":"a","create":{"draftProbe":{"name":"Draft probe","role":"drafts"},"sentProbe":{"name":"Sent probe","role":"sent"}}},"send-mb"]],"createdIds":null}'
python3 - <<'PY'
import json
from pathlib import Path
created = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["created"]
assert created["draftProbe"]["role"] == "drafts", created
assert created["sentProbe"]["role"] == "sent", created
Path("/tmp/jmail-send-drafts").write_text(created["draftProbe"]["id"])
Path("/tmp/jmail-send-sent").write_text(created["sentProbe"]["id"])
PY

DRAFTS_BOX="$(cat /tmp/jmail-send-drafts)"
SENT_BOX="$(cat /tmp/jmail-send-sent)"
export DRAFTS_BOX SENT_BOX

# The states a client holds before the send: it polls Email/changes and
# Mailbox/changes from these.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Mailbox/get\",{\"accountId\":\"a\",\"ids\":[\"${DRAFTS_BOX}\",\"${SENT_BOX}\"],\"properties\":[\"id\",\"totalEmails\"]},\"send-mb-state\"]],\"createdIds\":null}"
MAILBOX_STATE="$(python3 -c 'import json,pathlib;print(json.loads(pathlib.Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]["state"])')"

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/set\",{\"accountId\":\"a\",\"create\":{\"sendDraft\":{\"mailboxIds\":{\"${DRAFTS_BOX}\":true},\"subject\":\"Send probe\",\"to\":[{\"email\":\"friend@example.com\"}],\"textBody\":[{\"partId\":\"t9\",\"type\":\"text/plain\"}],\"bodyValues\":{\"t9\":{\"value\":\"Sending now\",\"isEncodingProblem\":false,\"isTruncated\":false}}}}},\"send-create\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["notCreated"] == {}, result["notCreated"]
Path("/tmp/jmail-send-email").write_text(result["created"]["sendDraft"]["id"])
Path("/tmp/jmail-send-email-state").write_text(result["oldState"])
PY

SEND_EMAIL_ID="$(cat /tmp/jmail-send-email)"
SEND_EMAIL_STATE="$(cat /tmp/jmail-send-email-state)"

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\",\"urn:ietf:params:jmap:submission\"],\"methodCalls\":[[\"EmailSubmission/set\",{\"accountId\":\"a\",\"create\":{\"sendSub\":{\"identityId\":\"default-a\",\"emailId\":\"${SEND_EMAIL_ID}\"}}},\"send-sub\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
from pathlib import Path
result = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"][0][1]
assert result["notCreated"] == {}, result["notCreated"]
assert result["created"]["sendSub"]["undoStatus"] == "final", result["created"]
assert result["created"]["sendSub"]["envelope"]["rcptTo"] == [{"email": "friend@example.com"}]
PY

assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/get\",{\"accountId\":\"a\",\"ids\":[\"${SEND_EMAIL_ID}\"],\"properties\":[\"id\",\"mailboxIds\"]},\"send-get\"],[\"Mailbox/get\",{\"accountId\":\"a\",\"ids\":[\"${DRAFTS_BOX}\",\"${SENT_BOX}\"],\"properties\":[\"id\",\"totalEmails\"]},\"send-counts\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
import os
from pathlib import Path
calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
email = calls[0][1]["list"][0]
drafts = os.environ["DRAFTS_BOX"]
sent = os.environ["SENT_BOX"]
# The Email left Drafts for Sent rather than staying behind as a draft.
assert email["mailboxIds"] == {sent: True}, email["mailboxIds"]
totals = {mailbox["id"]: mailbox["totalEmails"] for mailbox in calls[1][1]["list"]}
assert totals[drafts] == 0, totals
assert totals[sent] == 1, totals
PY

# A client polling from the states it held sees the new draft and the counters
# that moved.  The Email reports as created: merge_change keeps the first kind,
# so the move does not also list it as updated.
assert_status 200 POST "${BASE_URL}/api" \
    -H 'Authorization: Bearer a' \
    -H 'Content-Type: application/json' \
    --data "{\"using\":[\"urn:ietf:params:jmap:mail\"],\"methodCalls\":[[\"Email/changes\",{\"accountId\":\"a\",\"sinceState\":\"${SEND_EMAIL_STATE}\",\"maxChanges\":100},\"send-email-changes\"],[\"Mailbox/changes\",{\"accountId\":\"a\",\"sinceState\":\"${MAILBOX_STATE}\",\"maxChanges\":100},\"send-mb-changes\"]],\"createdIds\":null}"
python3 - <<'PY'
import json
import os
from pathlib import Path
calls = json.loads(Path("/tmp/jmail-response.json").read_text())["methodResponses"]
send_email = Path("/tmp/jmail-send-email").read_text()
drafts = os.environ["DRAFTS_BOX"]
sent = os.environ["SENT_BOX"]

email_changes = calls[0][1]
assert email_changes["oldState"] == Path("/tmp/jmail-send-email-state").read_text()
assert send_email in email_changes["created"], email_changes
assert send_email not in email_changes["updated"], email_changes
assert email_changes["hasMoreChanges"] is False, email_changes

mailbox_changes = calls[1][1]
assert set(mailbox_changes["updated"]) >= {drafts, sent}, mailbox_changes
assert mailbox_changes["updatedProperties"] == [
    "totalEmails",
    "totalThreads",
    "unreadEmails",
    "unreadThreads",
], mailbox_changes
PY
