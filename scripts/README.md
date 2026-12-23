# Mac-side scripts

Two scripts for a Kindle session over USB. The Kindle has no working SSH, so
files go on the USB drive (`/Volumes/Kindle` or `/Volumes/KINDLE`).

## 1. Stage a kit

    kindle/scripts/stage-device-kit.sh

Builds `folio-app` for `armv7-unknown-linux-musleabihf` (through
`~/.agents/skills/this-machine/scripts/cargo-locked.sh`), checks the binary is
static ARM EABI5 hard-float, and writes:

    ~/kindle-stage/<UTC date>-<short sha>/
      folio/folio.new            the binary
      folio/folio.new.sha256     sha256 of folio.new
      documents/*.sh             the scriptlets from kindle/launchers/scriptlets/
      folio/books/*              reading fixtures (epub, pdf, txt, md)
      licenses/LICENSE           Folio's MIT licence
      licenses/OFL.txt           the embedded Noto fonts' OFL 1.1
      licenses/THIRD_PARTY_LICENSES  crate name, version and licence
      MANIFEST.txt               git sha, branch, dirty, built, date, size, sha256 of every file
    ~/kindle-stage/latest        symlink to the newest kit

Flags: `--no-build` (stage an existing binary), `--allow-dirty` (continue with
uncommitted changes), `--help`.

## 2. Copy the kit to the Kindle

Plug the Kindle in, wait for the drive, then:

    kindle/scripts/copy-to-kindle.sh --dry-run    # show what would be copied
    kindle/scripts/copy-to-kindle.sh              # copy, verify, sync

It copies `documents/*.sh` to `<vol>/documents/`, `folio/folio.new` and its
`.sha256` to `<vol>/folio/`, and the books to `<vol>/folio/books/` (existing
books are kept unless `--force`). `licenses/` stays on the Mac. It never
writes `<vol>/folio/folio`: the
"Folio install" scriptlet installs the binary on the device. Every copied file
is checked against `MANIFEST.txt`, then it prints
`Now eject: diskutil eject <vol>` (add `--eject` to eject automatically).

Refuses if no Kindle volume is mounted or if two are. Set `KINDLE_VOL` to pick
a volume, `KINDLE_STAGE` to pick a kit (default `~/kindle-stage/latest`).

## 3. Pull logs back

After a session, before ejecting (or after mounting again):

    kindle/scripts/copy-to-kindle.sh --pull-logs

Copies `<vol>/folio/{log.txt,keep-awake.log,install.log,usb-probe.txt,power-probe.txt}`,
the volume-root probes `<vol>/{folio-facts.txt,folio-ssh-probe.txt,folio-wifi-probe.txt}`
and `<vol>/folio/hall-probe/` to `~/kindle-logs/<UTC date>/`. Add `--dry-run`
to list what would be pulled.

## 4. Check the launchers and scripts

    kindle/scripts/check-scriptlets.sh

Syntax-checks (`sh -n`, `bash -n` where the shebang says so) every script
under `kindle/launchers/`, `kindle/scripts/` and `scripts/`, runs shellcheck `-s sh` on the launchers
when it is installed (busybox ash on the device; skipped with a notice
otherwise — CI installs it), and enforces the AGENTS.md power-safety
guards: no launcher may set `preventScreenSaver 0`, write
`/sys/power/state`, call a suspend (`lipc-set-prop com.lab126.powerd ...
suspend`, `powerd_test -p`, `echo mem`), or run `start lab126_gui` without
an earlier `preventScreenSaver 1` in the same function/file. The power
button is broken, so these fail the build rather than warn.

## 5. Verify an ARM binary

    kindle/scripts/verify-arm-binary.sh <path-to-binary>

Checks a built `folio` is a static ARM EABI5 hard-float binary with no
INTERP segment. `stage-device-kit.sh` and CI share this one script so the
checks cannot drift apart.

## 6. Cut a release

    scripts/release.sh patch --dry-run   # rehearse: bump, check, restore
    scripts/release.sh patch             # commit "release: vX.Y.Z", tag locally

From a clean tree on `main` or a `folio-*` branch: bumps the workspace
version, moves CHANGELOG.md `[Unreleased]` into the new version, refreshes
the lockfile, runs `check-scriptlets.sh`, `test-launchers.sh`,
`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets
--locked -- -D warnings` and the host tests, commits and tags locally. It
never pushes; it prints the push commands. Pushing the tag runs the
draft-release workflow. Full flow: `kindle/docs/RELEASE.md`.

## Typical session

    kindle/scripts/stage-device-kit.sh
    # plug in the Kindle
    kindle/scripts/copy-to-kindle.sh
    diskutil eject /Volumes/Kindle
    # on the Kindle: tap the "Folio install" scriptlet, then "Folio"
    # plug in again and pull the logs
    kindle/scripts/copy-to-kindle.sh --pull-logs
