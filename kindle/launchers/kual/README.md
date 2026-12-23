# KUAL launcher for Folio

Files:

- `folio/config.xml` and `folio/menu.json`: the KUAL extension and its one menu item, "Folio".
- `folio/run.sh`: a thin wrapper that runs `/mnt/us/documents/folio-launcher.sh` (the "Folio" scriptlet from `kindle/launchers/scriptlets/`). All launch logic, keep-awake included, lives in that one script.

Where they go on the Kindle:

- Copy the `kindle/launchers/kual/folio` folder to `/mnt/us/extensions/folio`.
- Do not copy the `folio` binary by hand. Stage it with
  `kindle/scripts/stage-device-kit.sh`, copy the kit with
  `kindle/scripts/copy-to-kindle.sh`, and on the Kindle tap the **Folio install**
  scriptlet (`kindle/launchers/scriptlets/folio-install.sh`): it checks
  `folio.new.sha256`, keeps the old binary as `folio.prev`, and prints
  `INSTALLED <first8>…<last8>`.

Status: the device commands (`stop`, `start`, `lab126_gui`) are marked `(verify)` and are not yet checked on a device.

Note (2026-10-11): KUAL is not installed. WinterBreak calls it obsolete and runs `.sh` scriptlets from `documents/` instead. This launcher may be replaced by a scriptlet (RUNBOOK Step 2.4). The screen and touch facts are filled. Sleep and Wi-Fi facts are not, so parts of `folio run` still return errors.

## If Folio hangs

**SSH is not available on this Kindle**, so the `ssh` commands in this
section cannot be used on the device; they are kept for reference only.
The device path is the no-SSH USB session in `kindle/docs/RUNBOOK.md`, and
logs come back with `kindle/scripts/copy-to-kindle.sh --pull-logs`.

The steps below were written for a device with the charger connected and
SSH open.

1. Check that `killall` exists on the Kindle:

   ```sh
   ssh KINDLE_USER@KINDLE_IP "which killall"
   ```

   If it prints nothing, stop. Do not reboot. Read RUNBOOK §0.

2. Stop Folio:

   ```sh
   ssh KINDLE_USER@KINDLE_IP "killall folio"
   ```

3. The launcher's exit trap then starts the Kindle UI again (verify, check V3).

Check: the Kindle UI comes back and the launcher prints
`Folio stopped (exit N): UI restored`. Then:

```sh
ssh KINDLE_USER@KINDLE_IP "tail -n 5 /mnt/us/folio/log.txt"
```

The last log line should read "UI restored, exit code N".

Do not use `killall -9 folio`. A kill with signal 9 skips the trap, so the UI stays down.

## Device checklist (V1 to V8)

Run these on the Kindle when you test the launcher. Items marked RISKY need the charger on. The `ssh` commands below are unavailable on this Kindle (no SSH); the USB session in `kindle/docs/RUNBOOK.md` covers the same checks.

- [ ] **V1** Folio shows in KUAL.
  `ls -l /mnt/us/extensions/folio/`
- [ ] **V2** The UI job names exist.
  `which start stop initctl; initctl list | grep -i gui; status lab126_gui`
- [ ] **V3 RISKY** Stopping `lab126_gui` does not kill the launcher.
  After a run, `tail -n 5 /mnt/us/folio/log.txt` ends with "UI restored, exit code N" and the screen shows `Folio stopped (exit N): UI restored`.
- [ ] **V4** The EXIT trap runs on a signal.
  `ssh KINDLE_USER@KINDLE_IP "sh -c 'trap \"echo EXIT-RAN\" EXIT; trap \"exit 143\" TERM; kill -TERM \$\$'"`
  You should see `EXIT-RAN`.
- [ ] **V5** `/mnt/us` and `/tmp` allow exec (no `noexec`).
  `mount | grep -E 'mnt/us|/tmp'`
  On the Mac, `git ls-files -s kindle/launchers/kual/folio/run.sh` should show `100755`.
- [ ] **V6** The Folio folder exists.
  `ls -ld /mnt/us/folio`
- [ ] **V7** The config matches a working extension.
  `cat /mnt/us/extensions/*/config.xml`
- [ ] **V8 RISKY** `killall` and `pidof` exist, and `killall folio` restores the UI.
  `which killall pidof`, then `killall folio` during a run.
