# JMail

jmail is a Rust implementation of a JMAP (RFC 8620) mail server running on Cloudflare Workers. It is designed to provide low-cost email hosting for personal and custom domains by using managed Cloudflare services instead of dedicated mail-server infrastructure.

## Architecture

- **Cloudflare Workers** runs the JMAP and session HTTP routes.
- **Cloudflare D1** stores accounts, mailboxes, email metadata, state, and JMAP objects.
- **Cloudflare R2** is intended to store email blobs and attachments.
- **Hyperdrive** is the archive tier for older email metadata after D1 approaches its 10 GB free limit.
- **Email Routing** delivers inbound messages to the Worker's `email` handler, which stores them through the same pipeline as `Email/set` creation.
- **Email sending** uses a Cloudflare Workers Send Email binding for outbound submission.

The project is under active development and is not yet a complete mail server or a complete RFC 8621 implementation.

## Project layout

- `src/lib.rs` - Cloudflare Worker fetch entry point.
- `src/routes/` - JMAP discovery and API route handlers.
- `src/auth/` - API authentication.
- `src/data/` - D1 and R2 data access.
- `src/types/` - JMAP request, response, object, and filter types.
- `src/mime/` - Hand-rolled MIME parser, builder, and header decoder.
- `src/inbound.rs` - Inbound message handling for the `email` event.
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

## Inbound mail

The Worker exposes an `email` handler (`src/inbound.rs`) alongside its HTTP routes. It
accepts a message up to 25 MiB, resolves the recipient from `Delivered-To`, `X-Rcpt-To`,
`To`, or `Cc`, and stores the raw message as an R2 blob plus an `Email` row in the
matching account's `inbox` mailbox. A reply is attached to the existing Thread when its
`In-Reply-To` or `References` names a stored Message-ID, and mail for an address no
account owns is accepted into the primary (catch-all) account rather than rejected.
Automatic VacationResponse handling is not wired to this path yet.

To receive real mail, onboard the domain in the Cloudflare dashboard (Email Routing adds
the required MX, SPF, and DKIM records) and create a routing rule whose action is *Send to
a Worker* targeting `jmail`. No `wrangler.toml` binding is needed for inbound mail.

Locally, Miniflare exposes the handler at `POST /cdn-cgi/local/email?from=…&to=…` with the
raw RFC 5322 message in the body; a `Message-ID` header is required. `tests/e2e.sh` drives
that endpoint to cover recipient lookup, inbox delivery, and reply threading.

## Deployment

The GitHub Actions workflows build and test pull requests, apply D1 migrations, and deploy pushes to `main`.

Required GitHub Actions secrets:

- `CLOUDFLARE_API_TOKEN`
- `CLOUDFLARE_ACCOUNT_ID`

## Current status

Implemented RFC 8621 method handlers currently include Mailbox/get/set/query/changes/queryChanges, Email/get/set/query/copy/import/parse/changes/queryChanges, Thread/get/changes, SearchSnippet/get, Identity/get/set/changes, VacationResponse/get/set, and EmailSubmission/get/set/query/changes/queryChanges. Mailbox/set blocks deletion of non-empty/system mailboxes. Email/set supports creation, update, and destruction of messages. Email/copy duplicates messages into other mailboxes, Email/import ingests raw RFC 8288 messages with blob storage, and Email/parse extracts structured message data without persisting it. A hand-rolled MIME parser (`src/mime`) parses inbound messages, persists body parts and attachments as R2 blobs, and decodes headers and encoded words. EmailSubmission requires the `MAILER` Send Email binding and an existing Email/blob; outbound delivery and its failure handling still need broader validation.

`Email/query` currently supports account-scoped mailbox, received-date, size, keyword, attachment, address, subject, text, and body filters, including nested logical operators and thread-keyword conditions. It supports `receivedAt`, `size`, and `sentAt` sorting, deterministic tie-breaking, `collapseThreads`, anchors, negative positions, and optional totals. Header filters and collation/string sorts return `unsupportedFilter` or `unsupportedSort` rather than being silently ignored.

Inbound mail is handled by the `email` event: messages are parsed with the same MIME parser, stored in R2, and delivered into the account's `inbox` mailbox with reply threading. Rejections, forwarding, and auto-replies are not implemented.

Remaining gaps: event sources are not implemented (the session response reports `eventSourceUrl: null`), and automatic VacationResponse handling depends on inbound integrations that do not exist yet. Archive-tier migration logic and production authentication hardening are also work in progress. `Email/queryChanges` does not yet implement the `upToId` optimization.
