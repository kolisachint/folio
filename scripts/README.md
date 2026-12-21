# Mac-side scripts

Two scripts for a Kindle session over USB. The Kindle has no working SSH, so
files go on the USB drive (`/Volumes/Kindle` or `/Volumes/KINDLE`).

## 1. Stage a kit

    scripts/stage-device-kit.sh

Builds `folio-app` for `armv7-unknown-linux-musleabi` (through
`~/.agents/skills/this-machine/scripts/cargo-locked.sh`), checks the binary is
static ARM EABI5 soft-float, and writes:

    ~/kindle-stage/<UTC date>-<short sha>/
      folio/folio.new            the binary
      folio/folio.new.sha256     sha256 of folio.new
      documents/*.sh             the scriptlets from launchers/scriptlets/
      folio/books/*              reading fixtures (epub, pdf, txt, md)
      MANIFEST.txt               git sha, branch, date, size, sha256 of every file
    ~/kindle-stage/latest        symlink to the newest kit

Flags: `--no-build` (stage an existing binary), `--allow-dirty` (continue with
uncommitted changes), `--help`.

## 2. Copy the kit to the Kindle

Plug the Kindle in, wait for the drive, then:

    scripts/copy-to-kindle.sh --dry-run    # show what would be copied
    scripts/copy-to-kindle.sh              # copy, verify, sync

It copies `documents/*.sh` to `<vol>/documents/`, `folio/folio.new` and its
`.sha256` to `<vol>/folio/`, and the books to `<vol>/folio/books/` (existing
books are kept unless `--force`). It never writes `<vol>/folio/folio`: the
"Folio install" scriptlet installs the binary on the device. Every copied file
is checked against `MANIFEST.txt`, then it prints
`Now eject: diskutil eject <vol>` (add `--eject` to eject automatically).

Refuses if no Kindle volume is mounted or if two are. Set `KINDLE_VOL` to pick
a volume, `KINDLE_STAGE` to pick a kit (default `~/kindle-stage/latest`).

## 3. Pull logs back

After a session, before ejecting (or after mounting again):

    scripts/copy-to-kindle.sh --pull-logs

Copies `<vol>/folio/{log.txt,keep-awake.log,install.log,usb-probe.txt,power-probe.txt}`
and `<vol>/folio/hall-probe/` to `~/kindle-logs/<UTC date>/`. Add `--dry-run`
to list what would be pulled.

## Typical session

    scripts/stage-device-kit.sh
    # plug in the Kindle
    scripts/copy-to-kindle.sh
    diskutil eject /Volumes/Kindle
    # on the Kindle: tap the "Folio install" scriptlet, then "Folio"
    # plug in again and pull the logs
    scripts/copy-to-kindle.sh --pull-logs
