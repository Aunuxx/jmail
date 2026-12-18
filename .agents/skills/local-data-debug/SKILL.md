---
name: local-data-debug
description: Inspect and reset local D1/R2 state for the jmail Worker. Use when debugging stale local data, checking seeded rows, or resetting .wrangler/state after schema changes.
---

# Local D1/R2 state

With `--local`, wrangler keeps all state under `.wrangler/state/v3/`:

```
.wrangler/state/v3/
├── d1/          # D1: miniflare-D1DatabaseObject/<hash>.sqlite (+ metadata.sqlite)
├── r2/          # R2 blobs
├── cache/ kv/ flagship/ observability/
```

## Inspect

Query the local database (read-only use is safe):

```sh
npx -y wrangler@4 d1 execute jmail-d1 --local --command "SELECT id, email, is_primary FROM accounts"
npx -y wrangler@4 d1 execute jmail-d1 --local --file query.sql
npx -y wrangler@4 d1 execute jmail-d1 --local --command "SELECT * FROM emails LIMIT 5"
```

Key tables: `accounts`, `mailboxes`, `emails`, `email_mailbox`, `state`, `identities`, `jmap_changes`, `jmap_query_snapshots`. Seeded fixtures are in `tests/seed.sql` (accounts `a`/`b`, mailboxes `a1`/`a2`/`b1`, emails `email1`–`email4`).

List R2 blobs directly if needed:

```sh
npx -y wrangler@4 r2 object list --local
```

The R2 binding is `jmail_bucket` (bucket `jmail-bucket`, `remote = false`); D1 binding is `jmail_d1`.

## Reset

Resetting is destructive but cheap locally — it only wipes `.wrangler/state`:

```sh
rm -rf .wrangler/state
npx -y wrangler@4 d1 migrations apply jmail-d1 --local
npx -y wrangler@4 d1 execute jmail-d1 --local --file tests/seed.sql
```

Use a reset when the schema changed, seeded data looks stale, or `wrangler dev` behaves oddly after migration edits. After resetting, re-run `bash tests/e2e.sh` to confirm the worker and data are healthy (the e2e script applies migrations and seeds itself, so simply running it also restores a known-good state).

## Notes

- Never run `wrangler d1 execute` against a remote database without explicit user approval — local debugging should always pass `--local`.
- The seed file uses `INSERT OR REPLACE`, so re-seeding is idempotent without a full reset.