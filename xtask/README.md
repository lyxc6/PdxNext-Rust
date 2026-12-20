# xtask

Developer tasks for PdxNext-Rust. Run them as `cargo xtask <command>` from the
repository root (`.cargo/config.toml` maps the alias to this crate).

All cargo work goes through **one build lock**, **one target directory** and
**`-j 2`**, because several agents share this checkout. Never run a second cargo
next to a running `dev`/`watch`.

| Command | What it does |
| --- | --- |
| `dev` | Build, publish a versioned preview, start it, then watch and restart on change. |
| `watch` | Build and republish on change without starting the app. |
| `build` | Debug build under the shared lock. |
| `run` | Build, publish and start the preview once. |
| `rollback` | Point the preview at the previous good build. |
| `clean` | List stale builds in the registered preview directory (dry run). |
| `clean --apply` | Remove them, keeping running, rollback current/previous and pending previews. |
| `test` | `cargo test` under the shared lock. |
| `package` | Delegated to the installer workstream (`src/package.rs`). |
| `release` | `cargo build --release` under the shared lock. |

Options: `--apply`, `--data-root <path>`, `--release`, `--debounce <secs>`
(default 30), `--jobs <n>` (default 2), and `-- <app args>` passed to the app.

## Preview layout

Everything lives under `local-artifacts/` (git-ignored, never real user data):

- `preview/pdxnext-rust-preview-<stamp>.exe` - versioned preview builds.
- `preview/preview-state.json` - `current`, `previous`, `pending`, `history`.
- `dev-data/` - the isolated data root the preview runs against.
- `xtask/build.lock` - the OS file lock shared by every build.

Each build is copied to a new file instead of overwriting the running one, so a
rebuild can replace a live preview. A build becomes `current` only after it
starts; a build that fails to launch is rolled back to the previous good one.

## Cleanup policy

`cargo xtask clean` is a read-only dry run. `cargo xtask clean --apply` takes the
same OS lock as xtask-launched cargo work, so removal waits for an active xtask
build and prevents a new one from overlapping; the dry run does not acquire the
lock and never creates or removes a file. Direct cargo commands that bypass
xtask do not take this lock. The policy is isolated in
`xtask/src/clean/policy.rs`, with process probing, locking and console output in
`xtask/src/clean.rs`.

Candidates are limited to exact `pdxnext-rust-preview-YYYYMMDD-HHMMSS[-N].exe`
files directly under the one registered `local-artifacts/preview/` directory.
No cargo cache or `target` directory is a candidate. The preview state's
`current` and `previous` (the rollback pair) plus `pending` are protected, as is
any preview detected as running; running previews are re-checked immediately
before each removal. If the state file is lost, the newest two previews by
timestamp and collision counter still survive. `history` is only an audit trail,
so historical entries are not pinned forever. A malformed live state name or an
unverifiable process table refuses the whole run. clean never runs git, never
checks status, and has no reset/stash/checkout code path.

Source snapshots, backups, the isolated dev-data root, application data roots,
cargo caches, `target` trees and user data are never candidates. Removal rejects
a path outside the exact whitelist, traversal components, replacements or
links/reparse points, and a parent or candidate that resolves outside the one
registered preview directory. A junction at `local-artifacts/preview/` or at a
candidate path therefore fails closed instead of leaving the preview tree.
`src/` snapshots are project rollback artifacts, not cleanup targets. Dry-run
and apply share the same plan and removal predicate; if a preview becomes
current, previous, pending or running before removal, it is skipped and the
skip is reported.

Regression coverage lives in `xtask/src/clean/tests.rs`. It creates uniquely
named synthetic repositories under `local-artifacts/test-tmp/`, removes them on
drop, and never touches the real `local-artifacts/preview/`, `dev-data/` or an
application data root. Run it from the repository root under
the single build lock (`cargo test -j 2 --locked --manifest-path xtask/Cargo.toml`).

## Watching

`notify` reports changes under `src/`, `tests/` and `xtask/src/`. A build starts
only after the tree has been quiet for `--debounce` seconds (30 by default), and
changes that arrive during a build collapse into one follow-up build.
