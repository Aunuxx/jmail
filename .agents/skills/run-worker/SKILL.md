---
name: run-worker
description: Run the jmail Cloudflare Worker locally with `npx -y wrangler@4 dev --local`. Use when the user asks to run, start, or test the worker locally, or mentions wrangler dev.
---

# Run the jmail Worker locally

## Prerequisites

- Rust with the `wasm32-unknown-unknown` target (wrangler builds the Worker via `build.command` in `wrangler.toml`):
  ```sh
  rustup target add wasm32-unknown-unknown
  ```
- `cargo` must be on `PATH` when wrangler runs: it executes `build.command` from `wrangler.toml` on every `wrangler dev` startup, even when `build/` is already up to date. Non-interactive shells may not include `~/.cargo/bin`, which fails with `cargo: command not found`; fix with:
  ```sh
  export PATH="$HOME/.cargo/bin:$PATH"
  ```
- wrangler is fetched on demand via `npx -y wrangler@4` (pinned to match `tests/e2e.sh`); no local install needed.

## Steps

Run from the repository root.

1. Apply D1 migrations to the local database so the worker has its schema:
   ```sh
   npx -y wrangler@4 d1 migrations apply jmail-d1 --local
   ```
2. Start the dev server:
   ```sh
   npx -y wrangler@4 dev --local
   ```

The worker is served at http://localhost:8787 by default.

## Smoke test

JMAP endpoints require an `Authorization: Bearer <token>` header; unauthenticated requests get 401. After seeding (`npx -y wrangler@4 d1 execute jmail-d1 --local --file tests/seed.sql`), token `a` works:

```sh
curl -s -H 'Authorization: Bearer a' http://localhost:8787/.well-known/jmap
```

For full protocol coverage, run `bash tests/e2e.sh`: it applies migrations, seeds `tests/seed.sql`, starts its own dev server, and asserts JMAP method behavior. It binds port 8787 by default, so stop the manual dev server first or set `JMAIL_TEST_PORT`.

## Notes

- Bindings (from `wrangler.toml`): D1 `jmail_d1` (database `jmail-d1`), R2 `jmail_bucket` (bucket `jmail-bucket`, `remote = false`), send_email `MAILER`. With `--local`, D1/R2 state lives under `.wrangler/` (gitignored); delete `.wrangler/state` to reset local data.
- The worker entry point is `build/index.js`, produced by the build command `cargo install -q "worker-build@^0.8" && worker-build --release`. Wrangler runs this command when `wrangler dev` starts, so the first start (or after `cargo clean`) can take a while.
- Outbound `MAILER` (send_email) and remote resources are not exercised by `wrangler dev --local`; expect limited behavior for mail delivery.