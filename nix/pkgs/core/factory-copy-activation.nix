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

# Activation entry: restore files kept under /mnt/data/factory/copy
# to their rootfs path when nothing is there.
# docs/devel/upgrades.md, "Initialization and Factory Reset", says why.
#
# Create-only: an existing file, directory or symlink is kept.
# A file that fails to copy is logged and skipped,
# since failing activation would leave every service down.
# FACTORY_COPY_ACTIVATION_ROOT relocates both trees for tests.
{ writeTextFile }:
writeTextFile {
  name = "factory-copy-activation";
  executable = true;
  destination = "/bin/factory-copy-activation";
  text = ''
    #!/bin/sh
    set -u

    root="''${FACTORY_COPY_ACTIVATION_ROOT:-/}"
    root="''${root%/}"
    source_dir="$root/mnt/data/factory/copy"

    [ -d "$source_dir" ] || exit 0

    find "$source_dir" -type f | while IFS= read -r source; do
        target="$root/''${source#"$source_dir"/}"
        if [ -e "$target" ] || [ -L "$target" ]; then
            continue
        fi
        dir="$(dirname "$target")"
        staged=
        # Staged beside the target, since a link cannot cross filesystems,
        # under a hidden name and synced before it is linked into place,
        # so a crash leaves the target absent or complete.
        # Unlike a rename, the link refuses a target written meanwhile.
        if mkdir -p "$dir" \
            && staged="$(mktemp "$dir/.$(basename "$target").XXXXXX")" \
            && cp -p "$source" "$staged" \
            && sync \
            && ln "$staged" "$target"; then
            logger -s -t factory-copy "restored $target"
        else
            logger -s -t factory-copy "failed to restore $target"
        fi
        [ -z "$staged" ] || rm -f "$staged"
    done

    exit 0
  '';
}
