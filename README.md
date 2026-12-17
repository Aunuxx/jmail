# JMail

jmail is a Rust implementation of a JMAP (RFC 8620) mail server running on Cloudflare Workers. It is designed to provide low-cost email hosting for personal and custom domains by using managed Cloudflare services instead of dedicated mail-server infrastructure.

## Architecture

- **Cloudflare Workers** runs the JMAP and session HTTP routes.
- **Cloudflare D1** stores accounts, mailboxes, email metadata, state, and JMAP objects.
- **Cloudflare R2** is intended to store email blobs and attachments.
- **Hyperdrive** is the archive tier for older email metadata after D1 approaches its 10 GB free limit.
- **Mail Routing** will receive inbound messages and deliver them into the mail storage pipeline.
- **Email sending** will submit outbound mail through a Cloudflare-compatible mail delivery service.

The project currently provides discovery and API routes, API-key authentication, D1-backed account and state data, and initial Mailbox/Email JMAP method handling. The implementation is under active development and is not yet a complete mail server.

## Project layout

- `src/lib.rs` - Cloudflare Worker fetch entry point.
- `src/routes/` - JMAP discovery and API route handlers.
- `src/auth/` - API authentication.
- `src/data/` - D1 and R2 data access.
- `src/types/` - JMAP request, response, object, and filter types.
- `migrations/` - D1 database migrations.
- `wrangler.toml` - Worker, D1, R2, and build configuration.

## Development

Install Rust with the `wasm32-unknown-unknown` target and Node.js for Wrangler:

```sh
rustup target add wasm32-unknown-unknown
npm install -g wrangler
```

Apply migrations and start the local Worker:

```sh
npx wrangler d1 migrations apply jmail-d1 --local
npx wrangler dev --local
```

Run unit and local route tests:

```sh
cargo test
bash tests/e2e.sh
```

## Deployment

The GitHub Actions workflows build and test pull requests, apply D1 migrations, and deploy pushes to `main`.

Required GitHub Actions secrets:

- `CLOUDFLARE_API_TOKEN`
- `CLOUDFLARE_ACCOUNT_ID`

## Current status

Implemented foundations include JMAP session discovery, account and mailbox queries, email get/query operations, D1 migrations, R2 bindings, and Worker configuration. Inbound mail routing, outbound submission, complete RFC 8620 method coverage, upload/download endpoints, event sources, and production authentication hardening remain work in progress.
