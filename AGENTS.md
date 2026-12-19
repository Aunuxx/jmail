# Agent Guide

Do not create pull requests or issues. Instead, send the user a ready-to-fill link so they can create it after review.
Build the pull request link as `https://github.com/{owner}/{repo}/compare/{base}...{head}?expand=1&title={url-encoded-title}&body={url-encoded-body}`. `{base}` is the target branch (usually `main`) and `{head}` is the AI branch to merge; `expand=1` opens the PR creation form, and the `title` and `body` query parameters pre-fill it. URL-encode `title` and `body` (newlines in the body become `%0A`).
For issues, use `https://github.com/{owner}/{repo}/issues/new?title={url-encoded-title}&body={url-encoded-body}`.
You can only push to branches specifically for AI and prefixed with `ai/` or `{ai_name}/`, where `{ai_name}` is the AI agent name.
Examples include `copilot/core`, `copilot/code`, `claude/core`, and `codex/core`.
Prompt to create any branches.
Refuse to continue until an allowed AI branch is in use.
You cannot review or merge any pull requests.
A human must review PRs and issues.

## Project purpose

jmail is a Rust Cloudflare Workers application implementing JMAP (RFC 8620) as a low-cost mail server for personal domains. It uses D1 for hot/current mail metadata and state, R2 for message bodies/blobs, Workers for the JMAP API, Mail Routing for inbound delivery, and Cloudflare mail delivery for outbound messages. Hyperdrive provides the archive tier for older mail metadata as D1 approaches its 10 GB free limit. Archive migrations must preserve JMAP IDs, blob references, and recoverability.

This is an early implementation. Preserve the distinction between implemented behavior and planned functionality; do not document or present incomplete features as production-ready.

## Repository structure

- `src/lib.rs`: Worker fetch entry point.
- `src/routes/`: HTTP routing, JMAP session discovery, and JMAP method dispatch.
- `src/auth/`: request authentication.
- `src/data/`: D1 and R2 adapters.
- `src/types/`: JMAP and internal serialized types.
- `migrations/`: ordered D1 schema migrations.
- `wrangler.toml`: Worker bindings and build command.
- `.github/workflows/`: pull-request testing and deployment.

## Working conventions

- Use Rust 2024 edition patterns and the Cloudflare `worker` crate APIs.
- Use `serde` and `serde_json` for JSON data structures.
- Keep JMAP protocol types in `src/types/` and storage implementation in `src/data/`.
- Route authentication and request parsing should remain separate from storage operations.
- Add D1 schema changes as numbered migrations; do not edit earlier migrations for deployed databases.
- Preserve JMAP method IDs and result formats in method responses.
- Use SQL parameter binding rather than string interpolation. Do not place secrets or API keys in source or configuration.
- Keep HTTP, mailbox, email, blob, routing, and outbound-submission concerns separated.
- Keep D1 for hot/current metadata and move older email metadata to the Hyperdrive-backed database as the archive tier. Preserve JMAP IDs and R2 blob references during tier migration.

## Build and local validation

The Worker target is `wasm32-unknown-unknown`.

```sh
rustup target add wasm32-unknown-unknown
cargo check --target wasm32-unknown-unknown
npx wrangler d1 migrations apply jmail-d1 --local
npx wrangler dev --local
cargo test
bash tests/e2e.sh
```

The pull-request workflow applies migrations locally and verifies that the Worker starts and responds successfully.

When changing bindings or migrations, update `wrangler.toml` and the relevant migration files together.

## Implementation priorities

1. Complete and correct JMAP session discovery and core method dispatch.
2. Strengthen authentication and account authorization.
3. Implement R2 blob upload/download and email-body storage.
4. Integrate inbound Mail Routing and outbound mail submission.
5. Add remaining JMAP mail methods, state-change handling, and event sources.
6. Add focused tests and local smoke coverage for protocol and storage behavior.

## Documentation

Update `README.md` when setup, architecture, bindings, or the project's supported status changes. Update this file when repository conventions or the implementation workflow changes.
