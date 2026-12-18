---
name: e2e-testing
description: Run, debug, and extend tests/e2e.sh, the jmail JMAP end-to-end suite. Use when running protocol tests, debugging a failing e2e assertion, or adding e2e coverage for a JMAP method.
---

# jmail e2e testing

`tests/e2e.sh` is the canonical end-to-end suite: it applies D1 migrations, seeds the local database, starts its own `wrangler dev` server, and asserts JMAP behavior with curl + python3.

## Prerequisites

- `cargo` on `PATH` (wrangler runs `build.command` on every `wrangler dev` start; see the `run-worker` skill).
- Port `8787` free, or set `JMAIL_TEST_PORT` to another port. A manually started dev server on 8787 will collide — stop it first.

## Run

```sh
bash tests/e2e.sh            # default port 8787
JMAIL_TEST_PORT=8899 bash tests/e2e.sh
```

The script:

1. Applies migrations and seeds `tests/seed.sql` against the local D1.
2. Starts `npx --yes wrangler@4 dev --local --ip 127.0.0.1 --port "${JMAIL_TEST_PORT:-8787}"`, logging to `${TMPDIR:-/tmp}/jmail-wrangler.log`.
3. Polls `http://127.0.0.1:${PORT}/` for up to ~5 minutes (150 × 2s).
4. Runs the assertions, then kills the server on exit (trap).

## Debugging a failure

The script uses `set -euo pipefail` and exits on the first failed assertion, printing the expected vs actual HTTP status plus the response body (saved to `/tmp/jmail-response.json`). For server-side errors, read the wrangler log:

```sh
cat "${TMPDIR:-/tmp}/jmail-wrangler.log"
```

If the server never comes up, the script dumps that log before failing — usually a build error or a port conflict.

## Conventions when extending

- Every JMAP call is a POST to `/api` with `Authorization: Bearer a`, `Content-Type: application/json`, and a body of `{"using":[...],"methodCalls":[[...]],"createdIds":null}`.
- Use the `assert_status <expected> <METHOD> <url> [curl args...]` helper, then assert on the JSON body with a `python3 - <<'PY'` heredoc that reads `/tmp/jmail-response.json`.
- Assert `methodResponses[i][0]` equals the method name, and check response shapes field by field.
- Place new assertions near the related existing section (e.g. Email/query filters together).
- Seeded data (from `tests/seed.sql`): accounts `a` (test@example.com, primary) and `b` (alias@example.com); mailboxes `a1` Inbox, `a2` Archive, `b1`; emails `email1`–`email4` across threads `thread1`/`thread2` with keywords `$seen`/`$flagged`. Re-seeding is idempotent (`INSERT OR REPLACE`).
- Auth token `a` hashes to the seeded `accounts.hash`; unauthenticated requests must return 401.
- Keep assertions deterministic — the script resets state each run via the seed file.