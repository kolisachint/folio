# Folio on the reMarkable 2

Status: planning. Nothing here runs on the tablet yet.

- `docs/FACTS.md`: facts read from the actual tablet.
- Planned: a small Qt display program, launch scripts, and a separate
  `folio-remarkable` binary. The shared Rust code stays in `../crates/`.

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
