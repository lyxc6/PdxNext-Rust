# PdxNext-Rust fixtures

These directories mirror the shape of a Hearts of Iron IV user folder:

- `small/dlc_load.json` — valid config with `enabled_mods`, an unrelated
  `disabled_dlc` key, a nested `future_setting` object whose array order must
  be preserved, and an enabled entry (`mod/unknown_extra.mod`) that has no
  descriptor in `mod/`. That unknown entry must survive every write.
- `small/mod/*.mod` — three readable descriptors: a Steam Workshop-style
  `ugc_*.mod`, a local mod with a quoted name, and a descriptor with a Chinese
  display name. `my_mod.mod` starts disabled; the other two start enabled.
- `malformed/mod/bad_quote.mod` — intentionally broken descriptor (an
  unterminated string). Loading `malformed/` must still return the good row and
  keep the bad row visible with `problem = Some(..)` and a filename fallback.

## Large 1,000-mod fixture

The large fixture is generated deterministically so it does not have to be
committed as 1,000 files:

```powershell
pwsh -NoProfile -File .\scripts\gen_large_fixture.ps1
```

This creates `fixtures/large/` with 1,000 descriptors (`ugc_9000000001.mod`
through `ugc_9000001000.mod`), 100 enabled mods, one unregistered entry, and
unrelated config keys. Use `-Count`, `-OutputDir`, or `-Force` to override the
defaults. The generated directory is excluded from Git by `.gitignore`.

## Test-owned directories

Every integration test creates a fresh user directory under the OS temp
directory (and removes it on drop). Tests never write into `fixtures/small` or
`fixtures/malformed`; they copy fixture bytes into temp before writing.
