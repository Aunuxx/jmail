---
name: add-jmap-method
description: Scaffolding guide for adding a new JMAP method handler to the jmail Worker. Use when implementing an RFC 8620/8621 method or extending dispatch in src/routes/api.
---

# Adding a JMAP method

## Dispatch contract

All JMAP traffic hits `POST /api` and is handled in `src/routes/api/mod.rs`. Before dispatch it enforces, in order:

1. Non-POST → 405; missing/non-JSON `Content-Type` → 415.
2. Invalid bearer/API parsing → 401; unknown capability in `using` → 400 `unknownCapability`.
3. Body > 10 MB or > 16 method calls → 400 `requestTooLarge`.
4. Malformed JSON → 400 `notJSON`; request deserialization failure → 400 `notRequest`.
5. No accounts → 401; `can_read`/`can_write` gating produces `accountNotFound`/`accountReadOnly` for mutating methods.

The dispatch `match` pairs `method.object` (from `MethodObjects` in `src/types/requests.rs`: Core, Mailbox, Email, Thread, SearchSnippet, Identity, EmailSubmission, VacationResponse) with `method.type_` (`MethodTypes`: Get, Set, Query, Changes, QueryChanges, Copy, Import, Parse, Echo). Unhandled pairs must fall through to an `unknownMethod` error response, never a panic.

## Steps

1. **Types** (`src/types/`): add argument/response structs with serde; keep JMAP protocol types here, not in route handlers. Preserve JMAP method IDs and result formats in responses.
2. **Handler**: add a module under `src/routes/api/` (e.g. `mailbox.rs`, `email.rs` are the pattern), taking `(&Data, &Api, args)` and returning `worker::Result<...>`. Storage access goes through `src/data/` adapters — use SQL parameter binding, never string interpolation.
3. **Wire dispatch**: add the match arm in `src/routes/api/mod.rs`.
4. **Errors**: return JMAP error shapes (`{"type":"..."}`) rather than raw HTTP errors; use `resolve_back_references` for `resultOf`/`name`/`path` references.
5. **Known gaps**: if a method is only partially implemented, note it in `debug_unimplemented_methods()` and in the README "Current status" section. Never present incomplete behavior as production-ready.
6. **Tests**: add unit tests for the handler logic (see the tests at the bottom of `src/routes/api/mod.rs`) and e2e coverage in `tests/e2e.sh` following the `e2e-testing` skill.
7. **Verify**: `cargo check --target wasm32-unknown-unknown`, `cargo test`, `bash tests/e2e.sh`.

## Response shape

`handle` collects `responses::Responses { method_responses, created_ids, session_state }`; `createdIds` aggregates per-call created maps, and errors are pushed under the `"error"` method name. Match this exactly — clients depend on it.