# Folio on the reMarkable 2

Status: Folio runs on the tablet (reading, highlights, PDF). The v6 design
(`prototype/`) is being built; what only the tablet can show is marked (verify)
in the docs until it has been seen there.

- `docs/FACTS.md`: facts read from the actual tablet.
- `docs/ARCHITECTURE.md`: the two programs and the messages between them.
- `probe/`: the display and pen test.
- `shell/`: the Qt display program. The Rust half is `../crates/folio-remarkable`.
- `scripts/`: Mac-side scripts to fetch a build, install it, and add books, and
  the tools that run Folio on a computer.
- `launch/`: starts Folio with five fingers, without a computer.
- `kit/`: the README of the release kit.

## Rules

- The Kindle build and the reMarkable build are separate binaries. Neither may
  run on the other device; each checks the device before it opens any hardware.
- Only the shell may suspend the tablet, and only with `systemctl suspend`
  behind its guards (`docs/ARCHITECTURE.md`, "Sleep"). The core and the kit
  scripts never do. The Kindle's guarded real-sleep path (`AGENTS.md`) must
  never be linked in.
- Folio lives in `/home/root/folio`. The root partition has about 20 MB free;
  do not install there.
- Stopping `xochitl` (the stock UI) always comes with a way to start it again:
  `systemctl start xochitl`.
- reMarkable's own libraries are proprietary. Use the copies on the tablet;
  do not commit them.

## Install a release

Download `folio-remarkable-kit-<version>.tar.gz` from the release, then on the
Mac, with the tablet on USB:

    tar xzf folio-remarkable-kit-*.tar.gz && cd folio-remarkable-kit-*/
    bash install.sh
    bash run.sh

The kit's own `README.md` (`kit/README.md` here) has the rest: the ssh key,
books, the five-finger start, and going back to the stock UI. It needs neither
this repo nor `gh`. How a release is made: `../kindle/docs/RELEASE.md`.

## Mac scripts (`scripts/`)

Bash, macOS. Each script takes `--help`. All use the USB key `~/.ssh/remarkable`
with `BatchMode` (no passwords) and `StrictHostKeyChecking=yes`, so the tablet
must already be in `~/.ssh/known_hosts` (connect once by hand to accept it).

| Script | What it does |
|---|---|
| `fetch-build.sh [--run ID]` | Takes the newest successful `remarkable-probe.yml` run on `main` (`RM_BRANCH` names another branch; never a pull request's run), or the given successful run, with `gh`, and stages `target/remarkable-kit/`: `bin/folio-remarkable`, `bin/folio-shell`, `run-on-tablet.sh` and `BUILD.txt` (run, commit, sha256). Refuses unless both binaries are 32-bit ARM. `target/` is git-ignored; `dist/` is not, so it is not used. |
| `install.sh [--host 10.11.99.1]` | Copies the kit (the folder it is in, or `target/remarkable-kit/`) to `/home/root/folio` (`scp -O`, temporary names, sha256 compared on both sides, then renamed). Refuses unless the model is `reMarkable 2`, `/home` has 50 MB free and the `folio` unit is not active. Never touches `books/` or `state/`, and starts and stops nothing. |
| `add-books.sh [--replace] [--host H] FILE...` | Copies `.epub`, `.md`, `.txt` and `.pdf` (PDF up to 128 MB) into `books/` the same way. A different file with the same name is kept unless `--replace` is given. |
| `run.sh [--host H] [-- OPTIONS...]` | Runs `run-on-tablet.sh` over ssh (OPTIONS go to it, one argument each). When it ends, prints whether `xochitl` is active and the last 20 lines of `state/folio.log`. Exit status is the script's. |
| `stop.sh [--host H]` | `systemctl stop folio`, then waits up to 25 s for `xochitl` to be active. If it is not, runs `systemctl reset-failed xochitl` and `systemctl start xochitl`, and reports again. Exit 0 only if `xochitl` is active at the end. |
| `stage-kit.sh` | Makes the release kit from the two CI artifacts. CI runs it on every push (artifact `folio-remarkable-kit`) and for a release. |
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

The scripts do not touch power management; the running shell may put the tablet
to sleep (below).

To update, run `install.sh` again. If you use the five-finger start and its
last line says `NOW RUN`, run `bash remarkable/launch/enable.sh` as well: only
that writes the units on the tablet.

## Start without a computer

With the watcher enabled, a five-finger hold on the screen starts Folio:
hold for 1.5 s to start, and hold for 2 s to quit. On battery, Folio puts the
tablet to sleep after 5 minutes with no touch or pen contact, or on a short press
of the power button; the button wakes it back into Folio
(`folio-shell --sleep-minutes N`; 0 = never) (verify). Where it cannot sleep (on
the charger or USB, say) it quits after 10 minutes, so the stock UI returns
(`--idle-minutes N`; 0 = never). Enable it once over USB:

    bash remarkable/launch/enable.sh

Disable it again with:

    bash remarkable/launch/disable.sh

An OS update removes the watcher (its units live on the root partition).
Run enable.sh again after an update. Books and notes in /home stay.

## Wi-Fi and Add books

Folio keeps Wi-Fi off while it runs. Add books and Export turn it on to send to
and from the phone, wait up to 30 s for an address, and turn it off when the
screen is left or has been quiet for 10 minutes. When Folio ends, Wi-Fi is as
you had it. If you had it off (flight mode), Folio turns it on only when you tap
"Turn on Wi-Fi", for that screen.

While it is off because of Folio, `state/wifi-was-on` exists; while Folio has it
on for an owner who had it off, `state/wifi-was-off` does. After a crash or an
empty battery `wifi-restore.sh` puts Wi-Fi back: when the Folio unit ends, and
when the tablet starts if the five-finger watcher is enabled. Folio itself
ignores a marker written before the last restart and takes Wi-Fi as it finds it.

## Try it on a computer

The core runs on any Linux or macOS computer. `scripts/host_run.py` plays the
shell: it starts the core, sends touches and pen strokes, and writes what is on
the screen, live ink included, as PNG. Python 3 and Pillow.

    cargo build --release -p folio-remarkable
    python3 remarkable/scripts/make_fixtures.py /tmp/rm        # the prototype's library
    python3 remarkable/scripts/host_run.py --root /tmp/rm \
        "shot home.png" "tap 1030 1114 read.png" "pen 200 460 1000 462 pen.png"
    python3 remarkable/scripts/compare.py proto.png read.png diff.png

Each step prints the time to the next PRESENT, or `NO PRESENT`. The verbs are
those of `drive.py`, plus `hold`, `palm`, `pendown` and `penup`. `--help` lists
them; as a module, `Host(root)` has the same as methods. The battery (82 %) and
the clock are fixed, so pictures can be compared. `make_fixtures.py` needs
Playwright with Chromium for the PDFs. The core reads and writes in `--root`:
make the fixtures again for a fresh start.

`check_states.py OUTDIR` drives the core to all 77 states of the prototype,
gives each a score, and puts prototype and app side by side on sheets
(`--proto DIR` keeps the prototype's pictures for the next run). It needs a
debug build, `cargo build -p folio-remarkable`, because the server listens only
on the tablet's Wi-Fi in a release. `soak.py` taps, holds, drags, pinches and
writes at random over a library with broken files in it, kills the core now and
then, and says what went wrong.

The times are of the computer, not of the tablet, and the picture is the frame,
not the panel. The whole shell runs on a computer too: `shell/README.md`.

## Tests

    bash remarkable/scripts/test-scripts.sh
    bash remarkable/launch/tests/test-launch-scripts.sh
    sh remarkable/shell/tests/run-on-tablet-test.sh
    sh remarkable/shell/pen/tests/ink-test.sh

`test-scripts.sh` also makes a release kit, unpacks it where there is no repo
and installs from it. Runs on bash 3.2 (macOS) and on the CI runner. shellcheck runs when installed.
