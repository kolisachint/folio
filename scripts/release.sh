#!/usr/bin/env bash
# Cut a Folio release locally: bump the version, move the changelog,
# commit, and tag. This script never pushes and never creates a GitHub
# release — it prints the push command for you to run (see
# kindle/docs/RELEASE.md for the whole flow).
#
#   scripts/release.sh <patch|minor|major|X.Y.Z> [--dry-run]
#
# Non-dry run, in order:
#   1. Require a clean tree on main or a folio-* branch, a non-empty
#      [Unreleased] changelog section, and no existing local tag.
#   2. Bump the one workspace version in the root Cargo.toml. Every crate
#      inherits it (`version.workspace = true`), so all crates move together;
#      the script refuses to run if a crate pins its own version.
#   3. Move CHANGELOG.md [Unreleased] into `## [<new>] - <UTC date>`.
#   4. Refresh Cargo.lock, run kindle/scripts/check-scriptlets.sh, the launcher
#      tests, `cargo fmt --all -- --check`, `cargo clippy --workspace
#      --all-targets --locked -- -D warnings` and the host tests (all cargo
#      through ~/.agents/skills/this-machine/scripts/cargo-locked.sh with
#      CARGO_TARGET_DIR=<repo>/target).
#   5. Commit "release: vX.Y.Z" and create the annotated tag vX.Y.Z locally.
#   6. Print the push command. Pushing the tag runs .github/workflows/
#      release.yml, which drafts the GitHub release; publish it by hand
#      only after the on-device acceptance checklist passes.
#
# --dry-run: do steps 2-4, print the new changelog section and the diff,
# then restore Cargo.toml, Cargo.lock and CHANGELOG.md (also on failure).
# It relaxes the branch and clean-tree checks so it can rehearse anywhere.
#
# Env:
#   CARGO_LOCKED      cargo wrapper (default ~/.agents/skills/this-machine/scripts/cargo-locked.sh)
#   CARGO_TARGET_DIR  cargo target dir (default <repo>/target)
#   CARGO_TEST_ARGS   host test args (default: --workspace --locked);
#                     set e.g. "-p folio-app --locked" on a constrained Mac.

set -euo pipefail

usage() {
    awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 { exit }' "$0"
}

DRY_RUN=0
BUMP=""
for arg in "$@"; do
    case "$arg" in
        --dry-run) DRY_RUN=1 ;;
        -h|--help) usage; exit 0 ;;
        patch|minor|major) [ -z "$BUMP" ] || { echo "release: one version argument only" >&2; exit 2; }; BUMP=$arg ;;
        [0-9]*.[0-9]*.[0-9]*) [ -z "$BUMP" ] || { echo "release: one version argument only" >&2; exit 2; }; BUMP=$arg ;;
        *) echo "release: unknown argument: $arg" >&2; usage >&2; exit 2 ;;
    esac
done
[ -n "$BUMP" ] || { echo "release: usage: release.sh <patch|minor|major|X.Y.Z> [--dry-run]" >&2; exit 2; }

REPO=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
cd "$REPO"

die() { echo "release: $*" >&2; exit 1; }

managed=(Cargo.toml Cargo.lock CHANGELOG.md)

current=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
[ -n "$current" ] || die "no workspace version in Cargo.toml"
pinned=$(grep -l '^version = "' crates/*/Cargo.toml 2>/dev/null || true)
[ -z "$pinned" ] || die "crates pin their own version (expected version.workspace = true): $pinned"

new=$(python3 - "$current" "$BUMP" <<'PY'
import re, sys
current, bump = sys.argv[1], sys.argv[2]
m = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)", current)
if not m:
    sys.exit(f"release: workspace version is not semver: {current!r}")
major, minor, patch = map(int, m.groups())
if bump == "major":
    print(f"{major + 1}.0.0")
elif bump == "minor":
    print(f"{major}.{minor + 1}.0")
elif bump == "patch":
    print(f"{major}.{minor}.{patch + 1}")
elif re.fullmatch(r"\d+\.\d+\.\d+", bump):
    if tuple(map(int, bump.split("."))) <= (major, minor, patch):
        sys.exit(f"release: {bump} is not ahead of the current version {current}")
    print(bump)
else:
    sys.exit(f"release: cannot parse bump: {bump!r}")
PY
)
tag="v$new"
echo "release: $current -> $new ($tag)"

# --- Preconditions -----------------------------------------------------------
if [ "$DRY_RUN" = 0 ]; then
    [ -z "$(git status --porcelain)" ] || { git status --short >&2; die "working tree is not clean; commit or stash first"; }
    branch=$(git branch --show-current)
    case "$branch" in
        main|folio-*) ;;
        *) die "not on main or a folio-* branch (branch: ${branch:-detached HEAD}); release from one of those" ;;
    esac
    if git rev-parse -q --verify "refs/tags/$tag" >/dev/null; then
        die "tag $tag already exists locally; refusing to release twice"
    fi
fi

# A release with an empty [Unreleased] has nothing to say to the user.
unreleased_body=$(python3 - CHANGELOG.md <<'PY'
import pathlib, sys
lines = pathlib.Path(sys.argv[1]).read_text().splitlines()
start = next((i for i, l in enumerate(lines) if l.rstrip() == "## [Unreleased]"), None)
if start is None:
    sys.exit("release: CHANGELOG.md has no [Unreleased] section")
end = next((i for i in range(start + 1, len(lines)) if lines[i].startswith("## ")), len(lines))
print("\n".join(l for l in lines[start + 1:end] if l.strip()))
PY
)
if [ -z "$unreleased_body" ]; then
    if [ "$DRY_RUN" = 0 ]; then
        die "CHANGELOG.md [Unreleased] is empty; write the release notes there first"
    fi
    echo "release: warning: [Unreleased] is empty; a real release would refuse" >&2
fi

# --- Snapshot for rollback (inkuno release.sh pattern) -----------------------
scratch=$(mktemp -d)
rollback=0
snapshot() {
    for file in "${managed[@]}"; do
        mkdir -p "$scratch/original/$(dirname "$file")"
        cp "$file" "$scratch/original/$file"
    done
    rollback=1
}
cleanup() {
    code=$?
    trap - EXIT
    if [ "$rollback" = 1 ]; then
        # Restore only the files this script owns; preserve untracked files.
        # (A file like a brand-new CHANGELOG.md may be untracked on a dry
        # run; git reset rejects those paths, so reset tracked files only
        # and let the copies below restore the rest.)
        tracked=()
        for file in "${managed[@]}"; do
            git ls-files --error-unmatch -- "$file" >/dev/null 2>&1 && tracked+=("$file")
        done
        if [ "${#tracked[@]}" -gt 0 ]; then
            git reset -q HEAD -- "${tracked[@]}" || code=1
        fi
        for file in "${managed[@]}"; do
            cp "$scratch/original/$file" "$file" || code=1
        done
    fi
    rm -rf "$scratch"
    exit "$code"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
snapshot

# --- Bump + changelog ---------------------------------------------------------
# First `version` line only: that is [workspace.package] in the root
# Cargo.toml, which every crate inherits.
perl -pi -e 's/^version = ".*"/version = "'"$new"'"/ if !$done && ($done = /^version = /)' Cargo.toml
grep -q "^version = \"$new\"" Cargo.toml || die "Cargo.toml version was not set to $new"

release_date=$(date -u +%F)
python3 - CHANGELOG.md "$new" "$release_date" <<'PY'
import pathlib, re, sys
path, version, date = pathlib.Path(sys.argv[1]), sys.argv[2], sys.argv[3]
lines = path.read_text().splitlines()
start = next((i for i, l in enumerate(lines) if l.rstrip() == "## [Unreleased]"), None)
if start is None:
    sys.exit("release: CHANGELOG.md has no [Unreleased] section")
end = next((i for i in range(start + 1, len(lines)) if lines[i].startswith("## ")), len(lines))
body = lines[start + 1:end]
while body and not body[0].strip():
    body = body[1:]
while body and not body[-1].strip():
    body = body[:-1]
if body and any(re.match(rf"^##\s+\[?{re.escape(version)}\]?(?:\s|$)", l) for l in lines):
    sys.exit(f"release: CHANGELOG.md already has a [{version}] section")
if not body:
    raise SystemExit(0)
tail = lines[end:]
out = lines[:start + 1] + ["", f"## [{version}] - {date}", ""] + body + ([""] if tail else []) + tail
text = "\n".join(out) + "\n"
path.write_text(text)
print(f"release: moved [Unreleased] into [{version}] - {date}")
PY

# --- Checks -------------------------------------------------------------------
CARGO_LOCKED="${CARGO_LOCKED:-$HOME/.agents/skills/this-machine/scripts/cargo-locked.sh}"
[ -x "$CARGO_LOCKED" ] || die "cargo wrapper not found or not executable: $CARGO_LOCKED"
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$REPO/target}"
export CARGO_TARGET_DIR

echo "release: refreshing Cargo.lock (offline)"
"$CARGO_LOCKED" update --workspace --offline -q

echo "release: running kindle/scripts/check-scriptlets.sh"
"$REPO/kindle/scripts/check-scriptlets.sh"
echo "release: running kindle/scripts/test-launchers.sh"
sh "$REPO/kindle/scripts/test-launchers.sh"

echo "release: running cargo fmt --all -- --check"
"$CARGO_LOCKED" fmt --all -- --check

echo "release: running cargo clippy --workspace --all-targets --locked -- -D warnings"
"$CARGO_LOCKED" clippy --workspace --all-targets --locked -- -D warnings

echo "release: running host tests ($CARGO_LOCKED test ${CARGO_TEST_ARGS:-"--workspace --locked"})"
# Word splitting of CARGO_TEST_ARGS is intended.
# shellcheck disable=SC2086
"$CARGO_LOCKED" test ${CARGO_TEST_ARGS:---workspace --locked}

if [ "$DRY_RUN" = 1 ]; then
    echo "release: --- new CHANGELOG section ---"
    awk -v v="$new" '$0 ~ "^## \\[" v "\\]" {on=1; print; next} /^## /{if(on) exit} on{print}' CHANGELOG.md
    echo "release: --- diff stat ---"
    git diff --stat -- "${managed[@]}"
    echo "release: dry run complete: restoring Cargo.toml, Cargo.lock, CHANGELOG.md"
    exit 0
fi

# --- Commit + tag locally; the owner pushes -----------------------------------
git add "${managed[@]}"
git commit -q -m "release: $tag"
rollback=0
git tag -a "$tag" -m "Folio $new"

branch=$(git branch --show-current)
echo "release: committed and tagged $tag locally. Nothing has been pushed."
echo "release: when ready, push the branch and the tag:"
echo "  git push origin $branch"
echo "  git push origin $tag"
echo "release: that starts .github/workflows/release.yml, which drafts the GitHub"
echo "release. Publish the draft only after the on-device acceptance checklist"
echo "passes (kindle/docs/RELEASE.md)."
