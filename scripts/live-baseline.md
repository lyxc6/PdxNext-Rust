# Live HOI4 baseline (read-only observation)

Recorded by /root before QA execution. This document must not be treated as a
live write test; `/root` coordinates any write and restores the original bytes.

- Game install: `<HOI4_INSTALL_DIR>`
- Launcher version string: `Operation Postern v1.20.2.1.0f3f (cd8b)`
- Launcher raw version: `1.20.2.1`
- User dir: `<HOI4_USER_DIR>`
- Descriptor count: 79 `ugc_*.mod` files (83 was an earlier miscount; 79 confirmed)
- `dlc_load.json` at observation time: `{"enabled_mods":[]}`
- `dlc_load.json` SHA-256 at read-only QA check:
  `D8016E3032D5315253E2FAB98B5C0E2999A181BEF4A484A5975C5183459AE8E7`
- QA confirmed `DescriptorCount = 79`, `ModDirectoryPresent = True`, and
  `ConfigPresent = True` via `scripts/check-hoi4-user-dir.ps1`.
- Process state at observation time: game and official Launcher not running;
  Steam was running.

Re-read this baseline with:

```powershell
pwsh -NoProfile -File .\scripts\check-hoi4-user-dir.ps1 -UserDir `
  '<HOI4_USER_DIR>'
```

For the real write test, `/root` will: (1) close game and Launcher, (2) hash
and back up `dlc_load.json`, (3) toggle exactly one known mod via the built
app with `--user-dir`, (4) read back and optionally verify one visible game
effect, (5) restore the original bytes and confirm their hash matches.
