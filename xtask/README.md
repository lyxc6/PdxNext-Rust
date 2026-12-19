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
| `clean` | List stale preview builds and cargo caches (dry run). |
| `clean --apply` | Remove them, keeping the running, current and previous previews. |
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

## Watching

`notify` reports changes under `src/`, `tests/` and `xtask/src/`. A build starts
only after the tree has been quiet for `--debounce` seconds (30 by default), and
changes that arrive during a build collapse into one follow-up build.