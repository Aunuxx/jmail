---
name: d1-migration
description: Add or modify jmail D1 schema migrations safely. Use when changing the database schema, adding a migration file, or planning archive-tier data movement.
---

# jmail D1 migrations

## Rules

- Migrations live in `migrations/` as `NNN_name.sql`, numbered sequentially (currently through `008`). Wrangler applies them in filename order.
- **Never edit an existing migration** — deployed databases have already applied it. Add a new numbered file instead.
- If a change affects bindings, update `wrangler.toml` in the same change.
- D1 enforces foreign keys. Dropping a table that other tables reference fails; use the backup/restore pattern instead (see migrations 004, 005, 008): stash child rows into a `_backup` table, `CREATE TABLE x_new` / copy / `DROP` / `RENAME`, then restore.
- Archive-tier moves (D1 → Hyperdrive) must preserve JMAP IDs and R2 blob references; rows must remain recoverable.

## Add a migration

1. Create `migrations/009_<name>.sql` with the next number. Add a comment explaining non-obvious steps (the 008 file is the style reference).
2. Apply locally and verify:
   ```sh
   npx -y wrangler@4 d1 migrations apply jmail-d1 --local
   ```
3. Re-run the test suite against the new schema:
   ```sh
   cargo test && bash tests/e2e.sh
   ```
4. Remote deployment applies migrations through the CI workflows (`.github/workflows/`); do not hand-apply to production unless explicitly asked.

## Inspect the local schema/data

```sh
npx -y wrangler@4 d1 execute jmail-d1 --local --command "SELECT name FROM sqlite_master WHERE type='table'"
npx -y wrangler@4 d1 execute jmail-d1 --local --file some-query.sql
```

Reset all local data (destructive; see the `local-data-debug` skill): delete `.wrangler/state`, then re-apply migrations and re-seed with `tests/seed.sql`.