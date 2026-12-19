# PdxNext Setup

`scripts/build-installer.ps1` builds `target\release\pdxnext-rust.exe`, copies it to
`installer\payload\pdxnext-rust.exe`, and compiles this crate to
`dist\installer\PdxNext-Setup-0.1.0.exe`.

The setup executable is self-contained:

- Default per-user install: `%LOCALAPPDATA%\Programs\PdxNext`
- Per-machine install: `--machine` (uses `%ProgramFiles%\PdxNext`; needs elevation)
- Custom directory: `--dir <path>`
- Silent: `--silent`
- Uninstall: `PdxNext-Setup.exe --uninstall [--machine] [--dir <path>]`

The Start-menu entry is `PdxNext-Rust.lnk`, the uninstall entry is
`...\Uninstall\PdxNext-Rust`, and both the shortcut and uninstall entry point at
`pdxnext-rust.exe,0` for the icon. Existing shortcuts that already target this
installation are refreshed in place, keeping their arguments and other user
choices; shortcuts for the older PdxNext WinUI product are left untouched.
Shortcuts carry AppUserModelID `PdxNext.Rust`, which the GUI process must also
set.

Uninstall removes program files, matching shortcuts and the uninstall entry,
and deliberately keeps `data\`. No administrator rights are requested for the
default per-user mode.
