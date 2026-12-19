---
name: xin-cli
description: Drive a running jmail Worker with the `xin` JMAP CLI (github.com/onevcat/xin) to inspect, search, and triage the local mailbox. Use when the user asks to use xin, or wants mailbox/search/triage from the command line instead of raw curl.
---

# Drive jmail with the xin CLI

`xin` (信) is an agent-first JMAP CLI. Default output is stable JSON (the agent contract); `--plain` is human-only and explicitly not a stability contract, so pipe to `jq`. It is Fastmail-first but speaks plain JMAP, so it points at any origin.

Everything below was run against a live local Worker with `tests/seed.sql` loaded (xin 0.1.4, 19 Dec 2026).

## Prerequisites

- Install: `brew install onevcat/tap/xin`.
- Build and run the Worker (see the `run-worker` skill). `cargo` may not be on `PATH`, and a dev server must be a *background* task — `nohup … &` inside a foreground shell dies with it:
  ```sh
  PATH="$HOME/.cargo/bin:$PATH" npx -y wrangler@4 build
  npx -y wrangler@4 dev --local --port 8790   # background; tee to .scratch/jmail-dev-8790.log
  npx -y wrangler@4 d1 execute jmail-d1 --local --file tests/seed.sql
  ```
- Wiring — env vars alone are enough, no config file is required:
  ```sh
  export XIN_BASE_URL=http://127.0.0.1:8790   # an origin; xin appends /.well-known/jmap
  export XIN_TOKEN=a                          # seeded account token; see tests/seed.sql
  xin --no-input mailboxes list
  ```
  If you do need a config file, set `XIN_CONFIG_PATH` to a path **inside the repo** (e.g. `.scratch/jmail-xin-config.json`) rather than the `~/.config` default. Precedence is CLI `--account` → env → config file. Bearer (`XIN_TOKEN`/`XIN_TOKEN_FILE`) and Basic (`XIN_BASIC_USER`/`XIN_BASIC_PASS[_FILE]`) are mutually exclusive.
  Keep all scratch output under `.scratch/`; nothing outside the repo is writable without a prompt.

## Verified commands

Pass against jmail:

```sh
xin mailboxes list
xin labels list
xin identities list
xin search "in:inbox" --max 20
xin search "in:inbox seen:false" --max 20 --collapse-threads false
xin messages search "in:inbox" --max 50
xin get E35 --format metadata
xin get E35 --format full --max-body-bytes 4096
xin thread get thread1
xin history --since 1 --hydrate
xin watch --once --interval-ms 2000
xin inbox next
xin read E35          # keywords/$seen patch
xin unread E35
xin trash E35         # needs a role=trash mailbox (see below)
xin archive E37       # move a1 -> a2 in one patch
xin drafts list       # needs a role=drafts mailbox (see below)
xin send --to a@example.com --subject hi --text body
xin reply <emailId>
xin batch delete <ids> --dry-run
xin batch modify <ids> --add '$seen' --add-mailbox a2
```

Not available by design:

- `xin url` — Fastmail-only, returns `xinNotImplemented`.
- `xin attachment …` — the method works, but no seeded email has attachments (`parts` is empty for all five), so there is nothing to download.
- `xin messages search 'in:anywhere'` — `xinUsageError: unknown mailbox: anywhere`; jmail has no "everywhere" pseudo-mailbox. Name a real mailbox or omit `in:`.

Flag gotchas (each cost a round trip):

- `batch` has only `modify` and `delete`.
- `batch modify` accepts `--add`, `--remove`, `--add-mailbox`. There is **no** `--unread`.
- `send` takes `--to`/`--subject`/`--text`; the body flag is `--text`, not `--text-plain`, and there is **no** `--from` — pick an identity with `--identity`.
- `send` creates the message in the `role=drafts` mailbox explicitly, then submits it. It never relies on the server defaulting `mailboxIds`, so a `send` alone does not exercise that default.
- Message-list rows expose **`emailId`**, not `id`.
- Read `xin <cmd> --help` before guessing a flag; a wrong flag is `xinUsageError`, not a server problem.

## jmail-specific caveats

- Mailbox resolution is id → role → exact name → case-insensitive name. `tests/seed.sql` sets `roll` NULL for everything except Inbox, so `in:inbox`/`in:archive` resolve **by name** ("Inbox", "Archive"). Renaming a seeded mailbox silently breaks those queries; use ids (`--filter-json '{"inMailbox":"a1"}'`) when it matters.
- **No Drafts or Trash mailbox is seeded**, so `trash`, `reply`, and `drafts list` fail with `xinConfigError: trash/drafts mailbox not found`. That is seed data, not a server bug. Create them at runtime instead of editing `tests/seed.sql`:
  ```sh
  curl -s -H 'Authorization: Bearer a' -H 'Content-Type: application/json' \
    --data '{"using":["urn:ietf:params:jmap:mail"],"methodCalls":[["Mailbox/set",{"accountId":"a","creation":{"M73":{"name":"Trash","role":"trash"},"M74":{"name":"Drafts","role":"drafts"}}},"m1"]],"createdIds":null}' \
    http://127.0.0.1:8790/api >/dev/null
  ```
  These ids live only in your local D1; re-run after `.wrangler/state` is wiped.
- `Email/query` filters are an allowlist (`email_filter_has_unknown_property` in `src/types/requests.rs`); anything else is `unsupportedFilter`. xin's sugar (`in:`, `from:`, `to:`, `cc:`, `bcc:`, `subject:`, `text:`, `seen:`, `flagged:`, `has:attachment`, `after:`, `before:`, `-term`, `or:(a | b)`) maps onto it. Quote multi-term queries.
- `xin search --sort` only accepts `received-at`. jmail rejects `collation` and requires a non-empty `keyword` for `hasKeyword`-family sorts.
- No `Blob/*` JMAP methods are implemented — only the `/upload/` and `/download/` HTTP routes — so `xin get --format raw` is unverified.
- `Email/submission` is not dispatched; use `EmailSubmission/*`. The `urn:ietf:params:jmap:submission` capability only appears when the `MAILER` send_email binding resolves.
- `xin watch` polls `Email/changes` (which jmail implements) rather than relying on EventSource push, even though jmail now serves `/eventsource/`.
- xin's parser enforces RFC 8620 §3.4 strictly: a `/set` response's `updated` map must hold a Foo object **or `null`**, never a list of changed property names. A list gives `Parse error: data did not match any variant of untagged enum SingleMethodResponse`. If xin rejects a response that looks fine, check `updated` first.

## Debugging

- Branch on `error.kind`: `xinUsageError` (bad flags — note `--dry-run` is rejected by `labels`/`drafts` create/rename/delete/modify and `config init`/`set-default`), `xinConfigError` (missing or conflicting credentials, missing role mailbox), `httpError` (transport or session), `jmapRequestError` (bad request shape), `jmapMethodError` (server rejected the method).
- `error.jmap` carries the raw JMAP error payload (`type`, `description`, `method`, `details`) — the fastest way to see what jmail actually returned.
- Server side: `tail .scratch/jmail-dev-8790.log`.
- Wire-level inspection: `python3 tests/jmail-proxy.py 8791 8790 .scratch/jmail-proxy.log` relays to the Worker and logs every request/response body, rewriting the session document's absolute URLs back to the proxy so POSTs are captured too. Then point `XIN_BASE_URL` at `:8791`.
- To see how xin reacts to an arbitrary response body, use `python3 tests/jmail-probe.py`. Both scripts take ports/paths as argv and derive the repo root from `__file__`.
- For authoritative protocol behavior use `bash tests/e2e.sh` (see the `e2e-testing` skill); xin is a convenience client, not the spec.