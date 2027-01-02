# Working on Stockroom

Stockroom is a self-hosted workshop app for materials and live machine management (Rust backend, React frontend, SQLite,
one binary). Read `README.md` first. The rules below apply to everyone, human or agent.

**Principle:** Stockroom stores the user's own data only (owned spools, machines and their link to a registry model, jobs,
user profiles). Catalogue data (material, printer and accessory specs, community profiles) lives in
[openmakerdb](https://github.com/eduardoribeiro/openmakerdb) and flows one way, into Stockroom.

## Work tracking

Work is tracked in the **STR** project (workspace *Stockroom*, key `STR`, in Windshift). The workspace also covers Stockroom
Scale and integrations; use the epic to tell them apart. A change starts from a ticket: **Story** (a deliverable), **Task** (a
step of a story), **Bug** (needs a parent Epic or Story), with **Epic** for an area of the plan. A Task sits under a Story,
never directly under an Epic.

- Branch from current `main`, named `<type>/STR-<n>-<slug>`, for example `feat/STR-32-registry-accessories`. Never stack a PR
  on another PR's branch.
- Every change goes through a pull request. `main` is protected; nothing is pushed to it.
- The PR is **squash-merged**, and the **PR title is the one Conventional Commit** that lands on `main`:

  ```
  <type>(<scope>): <summary> (STR-<n>)
  ```

  Types: `feat` `fix` `docs` `style` `refactor` `perf` `test` `build` `ci` `chore` `revert`. Suggested scopes: `api`, `ui`,
  `adapters`, `registry`, `db`, `profiles`, `docker`, `deps`. A `!` after the type or scope, or a `BREAKING CHANGE:` line in the
  body, marks a breaking change. The `pr-title` check refuses a title that does not match.
- Ticket state follows the work: *In Progress* when the branch exists, *Done* when the PR is merged.
- A bug or improvement found on the way is filed as its own ticket, not folded silently into the change.
- Hardware-gated tickets (for example the real-printer checks) stay open until a real device has confirmed the behaviour.

## Releases

Releases are automated with **semantic-release** from the squashed commits on `main` (`.releaserc.json`). It tags and publishes
a GitHub release with generated notes; it pushes no commit back to `main`. Each published version becomes a release
(iteration) in Windshift.

| Commit type | Version bump |
|---|---|
| `feat` | minor |
| `fix`, `perf` | patch |
| `feat!` / `BREAKING CHANGE` | major |
| `docs` `ci` `chore` `test` `refactor` `style` `build` | no release |

## Checks before a PR

```sh
(cd frontend && pnpm install && pnpm build)
(cd backend && cargo clippy --all-targets -- -D warnings && cargo test)
```

CI runs the same, plus a Docker image build. Database changes are new files in `backend/migrations/`; never edit one that has
shipped.

## Commit trailer

Agents end commit messages with the co-author line they were given. Do not add secrets, tokens or personal details to commits,
PRs or data.
