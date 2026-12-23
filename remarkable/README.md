# Folio on the reMarkable 2

Status: a display and pen test (`probe/`) runs on the tablet. The app itself
is being written.

- `docs/FACTS.md`: facts read from the actual tablet.
- `docs/ARCHITECTURE.md`: the two programs and the messages between them.
- `probe/`: the display and pen test.
- `shell/`: the Qt display program (in progress). The Rust half is
  `../crates/folio-remarkable`.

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
