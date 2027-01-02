<!-- PR title = the Conventional Commit that lands on main, ending with the ticket: type(scope): summary (STR-n) -->

Ticket: STR-

## What and why

## Checks

- [ ] `pnpm build` (frontend), `cargo clippy -D warnings` and `cargo test` (backend) pass
- [ ] New database change is a new migration, not an edit of a shipped one
- [ ] Catalogue data is read from OpenMakerDB, not stored here
- [ ] Breaking change? Title has `!` or the body has a `BREAKING CHANGE:` line
