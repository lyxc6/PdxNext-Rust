# Manual interaction checklist (Windows)

Run the Release executable with `--demo` or `--user-dir <path>`. Record the
actual observation next to each step in `../docs/acceptance/ACCEPTANCE.md`; do not mark PASS from
this template alone.

1. **IME search**: focus the search box, switch to Microsoft Pinyin (or another
   Chinese IME), type `huaxia`, confirm the candidate 华夏, and press Enter or
   Space to commit. Expected: the Chinese-named mod is the only visible row.
2. **Keyboard navigation**: press Tab from the committed search field into the
   list. Expected: focus ring appears on the first result.
3. **Selection**: press Down twice and Up once. Expected: the highlighted row
   follows the arrow keys and its title is shown as selected.
4. **Toggle**: press Space on a selected row. Expected: "saving" appears, then
   the row's enabled state changes; wait for the status to clear.
5. **Conflict**: while the app is open, append a harmless unknown key to
   `dlc_load.json` from a terminal, then toggle a row. Expected: a conflict /
   reload message appears and the app does not overwrite the external edit.
6. **Reopen**: quit and relaunch with the same arguments. Expected: the toggle
   from step 4 is still present in the enabled state.
7. **Search miss**: type `zzz-no-such-mod`. Expected: a no-results state, no
   crash, and no stale save indicator.

Record Windows version, display refresh rate, and whether the 1,000-mod
fixture was used. If PresentMon/ETW is unavailable, write "frame metrics not
captured" plus the observed scroll smoothness rather than inventing numbers.
