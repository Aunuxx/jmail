#!/usr/bin/env bash
# Seed the local R2 bucket with the blobs referenced by tests/seed.sql.
# Keys follow src/data/r2.rs blob_key(): "<accountId>/<blobId>". blob4 lives in
# account b's mailbox (b1), so it is stored under b/.
#
# Each blob is a full RFC 5322 message: EmailSubmission/set forwards the stored
# blob verbatim to the MAILER binding, which rejects messages without a
# Message-ID. Bodies are sized so blob3's message is larger than blob1's (the
# Email/query sort test relies on that) and blob1's is the smallest (the
# maxSize filter test relies on that). Exact byte lengths are printed so the
# tests/seed.sql size columns and bodyStructure sizes stay in sync.
set -euo pipefail
cd "$(dirname "$0")/.."

BUCKET="${R2_BUCKET:-jmail-bucket}"
WRANGLER="${WRANGLER:-npx --yes wrangler@4}"

# Mirrors tests/e2e.sh: point R2 at a scratch state directory so a test run
# does not touch the repository default.
PERSIST_TO="${JMAIL_PERSIST_TO:-}"
PERSIST_ARGS=()
if [[ -n "${PERSIST_TO}" ]]; then
    PERSIST_ARGS=(--persist-to "${PERSIST_TO}")
fi

# write_message <file> <from> <to> <subject> <date> <message-id> <body>
write_message() {
    local file=$1 from=$2 to=$3 subject=$4 date=$5 message_id=$6 body=$7
    {
        printf 'From: %s\r\n' "$from"
        printf 'To: %s\r\n' "$to"
        printf 'Subject: %s\r\n' "$subject"
        printf 'Date: %s\r\n' "$date"
        printf 'Message-ID: %s\r\n' "$message_id"
        printf 'MIME-Version: 1.0\r\n'
        printf 'Content-Type: text/plain; charset=utf-8\r\n'
        printf 'Content-Transfer-Encoding: 7bit\r\n'
        printf '\r\n'
        printf '%s\r\n' "$body"
    } >"$file"
}

# seed_blob <key> <from> <to> <subject> <date> <message-id> <body>
seed_blob() {
    local key=$1
    shift
    local tmp
    tmp="$(mktemp)"
    write_message "$tmp" "$@"
    $WRANGLER r2 object put "${BUCKET}/${key}" --file "$tmp" \
        --content-type 'message/rfc822' --local ${PERSIST_ARGS[@]+"${PERSIST_ARGS[@]}"} >/dev/null
    local size
    size="$(wc -c <"$tmp" | tr -d '[:space:]')"
    rm -f "$tmp"
    echo "seeded ${BUCKET}/${key} size=${size}"
}

seed_blob a/blob1 'Bob <bob@example.com>' 'test@example.com' 'Test message' \
    'Thu, 01 Jan 2026 00:00:00 +0000' '<message1@example.com>' \
    'Hello.'
seed_blob a/blob2 'Alice <alice@example.com>' 'test@example.com' 'Thread newer' \
    'Sat, 03 Jan 2026 00:00:00 +0000' '<message2@example.com>' \
    'Thread newer body text for the archive mailbox.'
seed_blob a/blob3 'Carol <carol@example.com>' 'test@example.com' 'Second thread' \
    'Thu, 01 Jan 2026 00:00:00 +0000' '<message3@example.com>' \
    'This message carries the needle body used by the search filter tests.'
seed_blob b/blob4 'Dave <dave@example.com>' 'alias@example.com' 'Other account message' \
    'Thu, 04 Jan 2026 00:00:00 +0000' '<message4@example.com>' \
    'Other account message body for the e2e tests.'