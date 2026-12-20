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

# `intl-cldr-blob LOCALE OUT`: LOCALE's ICU4X blob, holding the data the marker probe links.
# Beside it go `LICENSE-unicode`, the notice the Unicode License asks to travel with the data,
# and `cldr.markers`, the ICU4X data markers cut into the blob, by which a device judges it.
# The one place blobs are made, so the recipes and the freshness check cannot disagree.
{ writeShellApplication, runCommand, coreutils, gnused, icu4x-datagen, cldr-json, unicode-rscd, intl-markers }:

let
  # The UCD download carries no licence, so `unicode-license.txt` keeps the one unicode.org serves.
  # Its URL has no version and its years move each January, which would break a pinned fetch.
  notice = runCommand "LICENSE-unicode" { } ''
    {
      printf '%s\n\n' \
        '# Unicode CLDR and the Unicode Character Database' \
        'The `.postcard` files in this directory are cut from Unicode CLDR and the Unicode Character Database.' \
        '## Unicode CLDR'
      cat ${cldr-json}/LICENSE
      printf '\n%s\n\n' '## Unicode Character Database'
      cat ${./unicode-license.txt}
    } >$out
  '';
in
writeShellApplication {
  name = "intl-cldr-blob";
  runtimeInputs = [ icu4x-datagen coreutils gnused ];
  text = ''
    if [ "$#" -ne 2 ]; then
      echo "usage: intl-cldr-blob LOCALE OUT" >&2
      exit 2
    fi

    work="$(mktemp -d)"
    trap 'rm -rf "$work"' EXIT

    # `RUST_LOG`: datagen names the markers it cut only in its log, at `info`.
    # `retain-base-languages`: `check_catalog` refuses a pack whose locale data
    # was deduplicated into root.
    RUST_LOG=info icu4x-datagen \
      --markers-for-bin ${intl-markers}/bin/bmc-intl-markers \
      --locales "$1" \
      --cldr-root ${cldr-json} \
      --unicode-rscd-root ${unicode-rscd} \
      --deduplication retain-base-languages \
      --format blob \
      --out "$work/blob" 2>&1 | tee "$work/log" >&2

    sed -n 's/.*Generated marker \([A-Za-z0-9][A-Za-z0-9]*\).*/\1/p' "$work/log" | LC_ALL=C sort -u >"$work/markers"
    if [ ! -s "$work/markers" ]; then
      echo "icu4x-datagen's log names no marker: has its wording changed?" >&2
      exit 1
    fi

    dir="$(dirname "$2")"
    mkdir -p "$dir"
    install -m 644 "$work/blob" "$2"
    install -m 644 "$work/markers" "$dir/cldr.markers"
    install -m 644 ${notice} "$dir/LICENSE-unicode"
  '';
}
