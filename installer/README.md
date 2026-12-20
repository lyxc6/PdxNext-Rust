# PdxNext Setup

The shipped Windows installer is Inno Setup: `installer/inno/PdxNext.iss`,
compiled by `cargo xtask package` (`xtask/src/package.rs`) together with the
portable ZIP and `dist\installer\update.json`. It produces
`dist\installer\PdxNext-Setup-<version>.exe`.

- Runs as the invoking user (`PrivilegesRequired=lowest`): no UAC by default.
  `/ALLUSERS` is only accepted on the command line and only works from an
  already elevated shell; the installer never elevates silently.
- Default directory `%LOCALAPPDATA%\Programs\PdxNext-Rust`. A custom parent
  directory gets an independent `PdxNext-Rust` child folder; an existing
  PdxNext-Rust install (or a folder already named PdxNext-Rust) is upgraded in
  place.
- A stable `AppId` keeps upgrades and the uninstall entry together. The
  directory page stays visible during upgrades and is prefilled with the
  previous directory (`UsePreviousAppDir=yes`), so an installation can also be
  moved.
- Uninstall removes only this AppId's files, shortcuts and entry; user data
  (`data\` in the install directory, or `%LOCALAPPDATA%\PdxNext-Data` for a
  per-machine install) is kept.
- The old WinUI product (`PdxNext`, `PdxLauncher.App.exe`, its own AppId) is
  detected and refused as a target; it is never overwritten or uninstalled.
- Updates run Setup silently as the current user (`/VERYSILENT
  /SUPPRESSMSGBOXES /NORESTART /CURRENTUSER /DIR=...`). Per-machine installs
  are not updated automatically because that would require elevation.

Static, compile-only validation (never launches Setup):

```powershell
pwsh -NoProfile -File scripts\test-inno-static.ps1 -ShowPreprocessed
```

It compiles the script into `local-artifacts\`, reads the embedded UAC manifest
(`asInvoker`) and checks the upgrade/uninstall isolation invariants.

## Legacy self-contained setup

The previous Rust setup under `installer/` is kept as a legacy fallback and is
not built by the default packaging flow. `scripts/build-installer.ps1` builds
it from `target\release\pdxnext-rust.exe`:

- Default per-user install: `%LOCALAPPDATA%\Programs\PdxNext`
- Per-machine install: `--machine` (uses `%ProgramFiles%\PdxNext`; needs elevation)
- Custom directory: `--dir <path>`
- Silent: `--silent`
- Uninstall: `PdxNext-Setup.exe --uninstall [--machine] [--dir <path>]`

Its Start-menu entry is `PdxNext-Rust.lnk`, the uninstall entry is
`...\Uninstall\PdxNext-Rust`, and both the shortcut and uninstall entry point at
`pdxnext-rust.exe,0` for the icon. Existing shortcuts that already target this
installation are refreshed in place, keeping their arguments and other user
choices; shortcuts for the older PdxNext WinUI product are left untouched.
Shortcuts carry AppUserModelID `PdxNext.Rust`.

Uninstall removes program files, matching shortcuts and the uninstall entry,
and deliberately keeps `data\`. No administrator rights are requested for the
default per-user mode.

## Isolated lifecycle verification

`scripts/test-inno-isolated.ps1` is opt-in and never touches real HKCU,
shortcuts, the desktop or the real install location:

```powershell
pwsh -NoProfile -File scripts\test-inno-isolated.ps1              # plan only; never launches Setup
pwsh -NoProfile -File scripts\test-inno-isolated.ps1 -RunIsolated # test-only registry-free build
```

It compiles the same Inno script with `/DIsolatedVerify=1` using a temporary
AppId, temporary default directory, `CreateUninstallRegKey=no` and
`UpdateUninstallLogAppName=no`, so it exercises real Inno file copying,
directory resolution, in-place upgrade and the generated `unins000.exe` without
writing the uninstall key. It asserts the custom parent gets exactly one
independent `PdxNext-Rust` child, an in-place upgrade does not append another
child, ACL-unwritable targets are refused, legacy WinUI files and neighboring
directories keep their sentinels, and uninstall removes program files while
keeping `data` and neighbor sentinels.

Because that test-only build deliberately does not write the uninstall key,
Inno's real "remember previous directory" (`UsePreviousAppDir`) behaviour is
reported as `BLOCKED`, not `PASS`; proving it needs a disposable Windows
environment or an isolated real registry hive. Static compile-only checks
(`scripts\test-inno-static.ps1`) are manifest/source checks and are never
reported as a real install result. The script uses the current
`target\release\pdxnext-rust.exe` when present and records its hash, so a stale
`installer\payload\pdxnext-rust.exe` is not silently treated as the release
payload.
