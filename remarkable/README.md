# Folio on the reMarkable 2

Status: a display and pen test (`probe/`) runs on the tablet. The app itself
is being written; the shell draws live ink (`shell/`), not verified on the
device yet.

- `docs/FACTS.md`: facts read from the actual tablet.
- `docs/ARCHITECTURE.md`: the two programs and the messages between them.
- `probe/`: the display and pen test.
- `shell/`: the Qt display program. The Rust half is `../crates/folio-remarkable`.
- `scripts/`: Mac-side scripts to fetch a build, install it, and add books.

## Rules

- The Kindle build and the reMarkable build are separate binaries. Neither may
  run on the other device; each checks the device before it opens any hardware.
- The reMarkable build contains no suspend code. The Kindle's guarded
  real-sleep path (`AGENTS.md`) must never be linked into it.
- Folio lives in `/home/root/folio`. The root partition has about 20 MB free;
  do not install there.
- Stopping `xochitl` (the stock UI) always comes with a way to start it again:
  `systemctl start xochitl`.
- reMarkable's own libraries are proprietary. Use the copies on the tablet;
  do not commit them.

## Mac scripts (`scripts/`)

Bash, macOS. Each script takes `--help`. All use the USB key `~/.ssh/remarkable`
with `BatchMode` (no passwords) and `StrictHostKeyChecking=yes`, so the tablet
must already be in `~/.ssh/known_hosts` (connect once by hand to accept it).

| Script | What it does |
|---|---|
| `fetch-build.sh [--run ID]` | Takes the newest successful `remarkable-probe.yml` run on `folio-remarkable` (or the given successful run) with `gh`, and stages `target/remarkable-kit/`: `bin/folio-remarkable`, `bin/folio-shell`, `run-on-tablet.sh` and `BUILD.txt` (run, commit, sha256). Refuses unless both binaries are 32-bit ARM. `target/` is git-ignored; `dist/` is not, so it is not used. |
| `install.sh [--host 10.11.99.1]` | Copies the kit to `/home/root/folio` (`scp -O`, temporary names, sha256 compared on both sides, then renamed). Refuses unless the model is `reMarkable 2`, `/home` has 50 MB free and the `folio` unit is not active. Never touches `books/` or `state/`, and starts and stops nothing. |
| `add-books.sh [--replace] [--host H] FILE...` | Copies `.epub`, `.md`, `.txt` and `.pdf` (PDF up to 128 MB) into `books/` the same way. A different file with the same name is kept unless `--replace` is given. |
| `run.sh [--host H] [-- OPTIONS...]` | Runs `run-on-tablet.sh` over ssh (OPTIONS go to it, one argument each). When it ends, prints whether `xochitl` is active and the last 20 lines of `state/folio.log`. Exit status is the script's. |
| `stop.sh [--host H]` | `systemctl stop folio`, then waits up to 25 s for `xochitl` to be active. If it is not, runs `systemctl reset-failed xochitl` and `systemctl start xochitl`, and reports again. Exit 0 only if `xochitl` is active at the end. |
| `lib-ssh.sh` | Shared by the scripts above, not run. One ssh connection per run (ControlMaster, ControlPersist=30) in a private `/tmp` socket directory, removed on exit. Connection failures (ssh exit 255, any scp failure) are retried up to 3 times with 1 s and 3 s pauses; refusals are not. |
| `test-scripts.sh` | Tests all of them with fake `ssh`, `scp`, `gh`, `systemctl`, `df` and `sha256sum` (`test-fakes.sh`). No tablet, no network. CI runs it in the `core` job. |

### Install, add books, run, restore

    remarkable/scripts/fetch-build.sh
    remarkable/scripts/install.sh
    remarkable/scripts/add-books.sh ~/Books/*.epub
    remarkable/scripts/run.sh
    remarkable/scripts/stop.sh

`run-on-tablet.sh` stops `xochitl` inside a transient unit and starts the shell;
when the unit ends, `xochitl` starts again. Log: `/home/root/folio/state/folio.log`.

If the stock UI is ever left down, on the tablet:

    systemctl reset-failed xochitl && systemctl start xochitl

Nothing here touches power management.

## Start without a computer

With the watcher enabled, a five-finger hold on the screen starts Folio:
hold for 1.5 s to start, and hold for 2 s to quit. Folio also quits by itself
after 30 minutes with no touch or pen contact, so the stock UI returns and the
tablet can sleep (`folio-shell --idle-minutes N`; 0 = never). Enable it once over USB:

    bash remarkable/launch/enable.sh

Disable it again with:

    bash remarkable/launch/disable.sh

An OS update removes the watcher (its units live on the root partition).
Run enable.sh again after an update. Books and notes in /home stay.

## Tests

    bash remarkable/scripts/test-scripts.sh

Runs on bash 3.2 (macOS) and on the CI runner. shellcheck runs when installed.
