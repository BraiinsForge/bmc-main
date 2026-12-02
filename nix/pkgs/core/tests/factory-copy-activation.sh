#!/bin/sh
# Copyright (C) 2026  Braiins Forge s.r.o.
#
# This program is free software: you can redistribute it and/or modify
# it under the terms of the GNU General Public License as published by
# the Free Software Foundation, either version 3 of the License, or
# (at your option) any later version.
#
# This program is distributed in the hope that it will be useful,
# but WITHOUT ANY WARRANTY; without even the implied warranty of
# MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
# GNU General Public License for more details.
#
# You should have received a copy of the GNU General Public License
# along with this program.  If not, see <https://www.gnu.org/licenses/>.
#
# Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
# to grant any party a license to this program, or any part thereof,
# under any terms, and such a grant shall be considered distinct from
# the grant above.

# Exercises the factory copy activation script against fake roots.
# The real rootfs is never touched. Argument $1 is the script to run.
# When FACTORY_COPY_ACTIVATION_SHELL is set, the script is run through that shell.
#
# Manual use from the repository root:
#
#   system=$(nix eval --impure --raw --expr builtins.currentSystem)
#   nix build -L ".#legacyPackages.${system}.deck-packages.core.pkg.tests.factory-copy-activation"
set -eu

script="$1"
tmp="${TMPDIR:-/tmp}/factory-copy-activation-test-$$"

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

cleanup() {
    rm -rf "$tmp"
}
trap cleanup EXIT

run_activation() {
    root="$1"
    if [ -n "${FACTORY_COPY_ACTIVATION_SHELL:-}" ]; then
        FACTORY_COPY_ACTIVATION_ROOT="$root" "$FACTORY_COPY_ACTIVATION_SHELL" "$script"
    else
        FACTORY_COPY_ACTIVATION_ROOT="$root" "$script"
    fi
}

factory_file() {
    root="$1"
    rel="$2"
    content="$3"
    mkdir -p "$(dirname "$root/mnt/data/factory/copy/$rel")"
    printf '%s\n' "$content" >"$root/mnt/data/factory/copy/$rel"
}

no_leftovers() {
    for entry in "$1"/* "$1"/.[!.]*; do
        case "$entry" in
        "$1/$2" | *'*') ;;
        *) fail "$3 left $entry behind" ;;
        esac
    done
}

# A soft reset wiped the feed servers: they come back.
root="$tmp/restore"
factory_file "$root" etc/nix-upgrade/servers.json '{"factory": true}'
run_activation "$root"
test "$(cat "$root/etc/nix-upgrade/servers.json")" = '{"factory": true}' \
    || fail "missing servers.json was not restored from the factory copy"
test "$(cat "$root/mnt/data/factory/copy/etc/nix-upgrade/servers.json")" = '{"factory": true}' \
    || fail "restoring servers.json used up the factory copy the next reset needs"
no_leftovers "$root/etc/nix-upgrade" servers.json "a restore"

# Servers the owner changed after setup survive every boot.
root="$tmp/keep"
factory_file "$root" etc/nix-upgrade/servers.json '{"factory": true}'
mkdir -p "$root/etc/nix-upgrade"
printf '{"owner": true}\n' >"$root/etc/nix-upgrade/servers.json"
run_activation "$root" 2>"$tmp/keep.log"
test "$(cat "$root/etc/nix-upgrade/servers.json")" = '{"owner": true}' \
    || fail "existing servers.json was overwritten by the factory copy"
# Every boot of a set-up Deck takes this path, so it must not log.
test ! -s "$tmp/keep.log" || fail "a kept servers.json was copied again: $(cat "$tmp/keep.log")"

# A file in place does not stop the next one from being restored.
# The roots swap which name is kept, so one of them lists the kept file first.
for kept in one two; do
    case "$kept" in
    one) missing=two ;;
    two) missing=one ;;
    esac
    root="$tmp/keep-$kept"
    factory_file "$root" "etc/one" 'factory'
    factory_file "$root" "etc/two" 'factory'
    mkdir -p "$root/etc"
    printf 'owner\n' >"$root/etc/$kept"
    run_activation "$root"
    test "$(cat "$root/etc/$missing")" = factory \
        || fail "etc/$kept in place stopped etc/$missing from being restored"
done

# A Deck without a factory copy boots as before.
root="$tmp/absent"
mkdir -p "$root"
run_activation "$root" 2>"$tmp/absent.log" || fail "activation failed without a factory copy"
test -z "$(ls -A "$root")" || fail "activation wrote into a root without a factory copy"
test ! -s "$tmp/absent.log" || fail "a Deck without a factory copy logged: $(cat "$tmp/absent.log")"

# A file holding credentials must not become readable to everyone.
root="$tmp/mode"
factory_file "$root" etc/secret 'token'
chmod 640 "$root/mnt/data/factory/copy/etc/secret"
run_activation "$root"
test "$(stat -c %a "$root/etc/secret")" = 640 \
    || fail "restored file lost its mode: $(stat -c %a "$root/etc/secret")"

# A file of the owner's beside the target is not staging space.
root="$tmp/neighbour"
factory_file "$root" etc/nix-upgrade/servers.json '{"factory": true}'
mkdir -p "$root/etc/nix-upgrade"
printf '{"owner": true}\n' >"$root/etc/nix-upgrade/servers.json.tmp"
run_activation "$root"
test "$(cat "$root/etc/nix-upgrade/servers.json.tmp")" = '{"owner": true}' \
    || fail "restoring servers.json clobbered servers.json.tmp"

# A symlink at the target is the system's own, even when dangling.
root="$tmp/symlink"
factory_file "$root" etc/linked 'factory'
mkdir -p "$root/etc"
ln -s /nonexistent "$root/etc/linked"
run_activation "$root" 2>"$tmp/symlink.log"
test "$(readlink "$root/etc/linked")" = /nonexistent \
    || fail "symlink at the target was replaced"
test ! -s "$tmp/symlink.log" || fail "a symlink at the target was copied over: $(cat "$tmp/symlink.log")"

# A directory at the target is the system's own too; a link would land inside it.
root="$tmp/directory"
factory_file "$root" etc/owned 'factory'
mkdir -p "$root/etc/owned"
run_activation "$root" 2>"$tmp/directory.log"
test -z "$(ls -A "$root/etc/owned")" || fail "the copy was linked into the directory at the target"
test ! -s "$tmp/directory.log" || fail "a directory at the target was copied over: $(cat "$tmp/directory.log")"

# A file that cannot be restored neither stops the others
# nor fails activation, which would leave every service down.
# Two blocked files, so no order find lists them in hides a loop that stops early.
root="$tmp/partial"
factory_file "$root" etc/blocked-a/file 'unreachable'
factory_file "$root" etc/nix-upgrade/servers.json '{"factory": true}'
factory_file "$root" etc/blocked-z/file 'unreachable'
mkdir -p "$root/etc"
printf 'not a directory\n' >"$root/etc/blocked-a"
printf 'not a directory\n' >"$root/etc/blocked-z"
run_activation "$root" 2>"$tmp/partial.log" || fail "a failed copy failed the activation"
test "$(cat "$root/etc/nix-upgrade/servers.json")" = '{"factory": true}' \
    || fail "a failed copy stopped the remaining files"
test "$(grep -c 'failed to restore' "$tmp/partial.log")" = 2 \
    || fail "expected both blocked files logged as failed to restore: $(cat "$tmp/partial.log")"

# A copy that fails once staged leaves nothing behind to pile up every boot.
root="$tmp/cleanup"
factory_file "$root" etc/unreadable 'factory'
chmod 000 "$root/mnt/data/factory/copy/etc/unreadable"
run_activation "$root" 2>/dev/null
test ! -e "$root/etc/unreadable" \
    || fail "the unreadable source was copied, so no copy failed: run the test as a non-root user"
no_leftovers "$root/etc" unreadable "a failed copy"

# Servers the owner writes while the copy is staged are not replaced by it.
# The step syncs between staging and publishing; a sync on PATH writes the target then.
# It notes a full copy staged beside the target, as a link cannot cross filesystems,
# and a target already in place, which a crash before the sync could leave empty.
root="$tmp/race"
factory_file "$root" etc/nix-upgrade/servers.json '{"factory": true}'
mkdir -p "$tmp/race-bin"
cat >"$tmp/race-bin/sync" <<EOF
#!/bin/sh
for staged in "$root"/etc/nix-upgrade/* "$root"/etc/nix-upgrade/.[!.]*; do
    if [ "\$(cat "\$staged" 2>/dev/null)" = '{"factory": true}' ]; then
        : >"$tmp/race-staged"
    fi
done
if [ -e "$root/etc/nix-upgrade/servers.json" ]; then
    : >"$tmp/race-linked-first"
fi
printf '{"owner": true}\n' >"$root/etc/nix-upgrade/servers.json"
EOF
chmod +x "$tmp/race-bin/sync"
(
    PATH="$tmp/race-bin:$PATH"
    run_activation "$root"
) 2>/dev/null
test "$(cat "$root/etc/nix-upgrade/servers.json")" = '{"owner": true}' \
    || fail "servers.json written while the copy was staged was replaced"
test -e "$tmp/race-staged" || fail "servers.json was not staged in full beside the target before the sync"
test ! -e "$tmp/race-linked-first" || fail "servers.json was linked into place before it was synced"
no_leftovers "$root/etc/nix-upgrade" servers.json "a refused copy"

echo "OK"
