# Releasing Folio

How a version gets from a clean checkout to a published GitHub release.
There are two halves and they are deliberately separate:

1. **CI makes a draft.** Pushing a `vX.Y.Z` tag runs
   `.github/workflows/release.yml`, which runs the full CI gate, builds the
   Kindle and the reMarkable 2 programs, stages a kit for each, and creates a
   **draft** GitHub release with both kits attached.
2. **The owner publishes it by hand**, only after the kit has been through
   a device session that passes the on-device acceptance checklist
   (RUNBOOK §7.4). A release is only ever marked **device-verified** after
   that session — CI going green does not mean the binary ran on the
   Kindle, and nothing in this flow auto-publishes or auto-installs. The
   reMarkable 2 kit needs its own session on the tablet (§8).

> Hard rule (AGENTS.md): the power button is physically broken. Every step
> below must keep `preventScreenSaver` at 1 and must never let the device
> suspend. If the device stops responding at any point, stop and follow the
> recovery procedure in RUNBOOK §7.5 exactly. Do not leave it plugged in
> while waiting for a drain. Never rely on the power button to recover it.

## 1. Write the changelog entry

Edit `CHANGELOG.md` and write what changed under `## [Unreleased]`.
`scripts/release.sh` refuses to cut a release from an empty section, and
the release workflow refuses a tag with no matching
`## [<version>] - <date>` section — the section becomes the draft's
release notes verbatim.

## 2. Rehearse

    scripts/release.sh patch --dry-run

This bumps the version, moves the changelog, runs the scriptlet guards,
`cargo fmt --all -- --check`, clippy with warnings denied and the host
tests, prints the new changelog section, then restores every file it
touched. Nothing is committed.

## 3. Cut the release locally

From a clean tree on `main` or a `folio-*` branch:

    scripts/release.sh patch        # or: minor | major | 0.2.0

That bumps the one workspace version in the root `Cargo.toml` (every crate
inherits it), moves `[Unreleased]` into `## [<new>] - <date>`, refreshes
`Cargo.lock`, runs the scriptlet guards, `cargo fmt --all -- --check`,
clippy (`-D warnings`) and the host tests, commits `release: vX.Y.Z` and
creates the annotated local tag. **It does not push anything.** It prints
the two commands to run when ready:

    git push origin <branch>
    git push origin vX.Y.Z

## 4. Let the workflow draft the release

Pushing the tag starts `.github/workflows/release.yml`, which:

1. checks the tag matches the Cargo workspace version and that
   `CHANGELOG.md` has a section for it;
2. re-runs the full CI gate (`ci.yml` via `workflow_call`: host
   fmt/clippy/tests, scriptlet guards, ARM build, cargo deny, `ci-ok`);
3. builds `folio` for `armv7-unknown-linux-musleabihf` and verifies it with
   `kindle/scripts/verify-arm-binary.sh` (static ARM EABI5 hard-float, no INTERP);
4. stages the device kit with `kindle/scripts/stage-device-kit.sh --no-build`;
5. builds and stages the reMarkable 2 kit with `remarkable-probe.yml`
   (`workflow_call`), the same jobs that run on every push;
6. creates a **draft** release titled `Folio X.Y.Z` with the changelog
   section as notes, and uploads:
   - `folio-kit-<ver>.tar.gz` — `documents/` (scriptlets),
     `folio/folio.new` + `folio/folio.new.sha256`, `folio/books/`
     (fixtures), `licenses/` (`LICENSE`, `OFL.txt` for the embedded Noto
     fonts, `THIRD_PARTY_LICENSES`), `MANIFEST.txt`;
   - `folio-armv7-<ver>` — the bare binary;
   - `folio-remarkable-kit-<ver>.tar.gz` — for the reMarkable 2: `bin/`, the
     install, add-books, run, stop, enable and disable scripts, `BUILD.txt`,
     `README.md`, `licenses/`. It needs neither this repo nor `gh`;
   - `SHA256SUMS` — sha256 of the three files above.

Leave the draft unpublished until step 7 passes.

## 5. Download and check the kit

    mkdir -p ~/folio-vX.Y.Z/kit
    gh release download vX.Y.Z --pattern 'folio-kit-*' --pattern 'SHA256SUMS' --dir ~/folio-vX.Y.Z
    (cd ~/folio-vX.Y.Z && shasum -a 256 -c --ignore-missing SHA256SUMS)
    tar xzf ~/folio-vX.Y.Z/folio-kit-X.Y.Z.tar.gz -C ~/folio-vX.Y.Z/kit

`SHA256SUMS` covers both kits and the bare binary; `--ignore-missing`
skips the files that this download does not fetch. The kit extracts
into `~/folio-vX.Y.Z/kit` with the same layout as a locally staged kit
(`~/kindle-stage/latest`), so point the copy script at it with
`KINDLE_STAGE=~/folio-vX.Y.Z/kit`. The binary's `folio --version` output is
`folio <version> (<short sha>, <build date>)`; the same line is the first
thing Folio logs on start, so `log.txt` after the session proves which
build actually ran.

### By hand, without this repo

Download `folio-kit-X.Y.Z.tar.gz` from the release page, plug the Kindle in,
then:

    mkdir -p ~/Downloads/folio-kit
    tar xzf ~/Downloads/folio-kit-X.Y.Z.tar.gz -C ~/Downloads/folio-kit
    cd ~/Downloads/folio-kit
    mkdir -p /Volumes/Kindle/folio/books
    cp documents/*.sh /Volumes/Kindle/documents/
    cp folio/folio.new folio/folio.new.sha256 /Volumes/Kindle/folio/
    diskutil eject /Volumes/Kindle

Do not drag the `folio` folder over in Finder: "Replace" would delete the
books and reading places on the Kindle. On the Kindle, tap **Folio install**,
which checks the checksum and must print `INSTALLED`, then **Folio**. The rules
of §6 stay the same.

## 6. Device session (no SSH)

Installs happen over USB: `folio.new` + `folio.new.sha256` onto the drive,
then tap the "Folio install" scriptlet. There is no working SSH on this
Kindle; logs come back over USB too. Full session procedure: RUNBOOK
("Next session, in order", §5.2, §7.4).

    # charge to at least 50% first; plug the Kindle in and wait for the drive
    KINDLE_STAGE=~/folio-vX.Y.Z/kit kindle/scripts/copy-to-kindle.sh --dry-run
    KINDLE_STAGE=~/folio-vX.Y.Z/kit kindle/scripts/copy-to-kindle.sh
    diskutil eject /Volumes/Kindle        # copy-to-kindle.sh prints this

On the Kindle: tap **Folio install**, then tap **Folio**. Run the probes
that the session needs (power probe before/after anything power-related),
then run the RUNBOOK §7.4 acceptance checklist on this binary and record
the date, firmware and per-test results in `kindle/docs/FACTS.md`. Note
the checklist's SSH steps predate the no-SSH session: pull `log.txt` and
probe output over USB (`kindle/scripts/copy-to-kindle.sh --pull-logs`) instead.

    # after eject/remount, before or after the session checks:
    kindle/scripts/copy-to-kindle.sh --pull-logs

## 7. Publish — only after the checklist passes

If every §7.4 test passes:

1. Publish the draft (GitHub web UI, or: `gh release edit vX.Y.Z --draft=false`).
2. Mark it device-verified: append a line to the release notes, e.g.
   `Device-verified on KT3, firmware <x>, <date>: RUNBOOK §7.4 passed
   (kindle/docs/FACTS.md).` — and make sure FACTS.md has the matching entry.

If anything fails: **do not publish.** Leave the draft as a draft, fix on
the branch, and cut a new version (the failed tag stays untagged-by-
release; its draft can be deleted). A suspended/dark device is a stop
everything event: follow the recovery procedure in RUNBOOK §7.5 exactly.

## 8. The reMarkable 2 kit

Download `folio-remarkable-kit-X.Y.Z.tar.gz`, unpack it and follow its
`README.md`: `bash install.sh`, then `bash run.sh`. The scripts refuse another
tablet, a running Folio and a file that does not match `BUILD.txt`, and they
never touch books or state.

Check on the tablet before publishing (nothing in CI shows these): the first
screen, page turns, pen ink in each width, the highlighter, the eraser, pinch,
a palm on the page while writing, the five-finger start and quit, and that the
stock UI comes back each time. Publish only when both kits have had their
session, or say in the release notes which one has not.

To try a build before any tag, take the artifact `folio-remarkable-kit` from a
`remarkable-probe` run on the Actions page (it is the same `.tar.gz`, inside a
zip), or use `remarkable/scripts/fetch-build.sh`.

## Local iterations are not releases

For a quick device try without a tag, `kindle/scripts/stage-device-kit.sh` +
`kindle/scripts/copy-to-kindle.sh` stage the same kit layout from the working
tree (`--allow-dirty` for uncommitted builds). That binary's MANIFEST has
`dirty: yes` and `built: yes`; a release kit has `dirty: no` and
`built: no-build` (the workflow stages the binary it just built, with
`--no-build`), and on the detached tag checkout its `branch:` line is the
tag (`git describe --tags --exact-match`). A dirty kit is fine for
testing, but it is not a release and must never be described as one.
