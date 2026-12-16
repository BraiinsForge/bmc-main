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

# The Unicode Character Database the case-mapping data is cut from, under `ucd/` as in unicode.org/Public/<tag>/.
# Its tag is the `TESTED_UNICODE_TAG` of datagen's `icu_provider_source`, as cldr-json's is its CLDR tag;
# `just intl::bump-icu4x` moves it with them.
{ fetchzip, linkFarm }:

let
  tag = "18.0.0";
in
linkFarm "unicode-${tag}-rscd" [
  {
    name = "ucd";
    path = fetchzip {
      name = "unicode-${tag}-ucd";
      url = "https://www.unicode.org/Public/${tag}/ucd/UCD.zip";
      stripRoot = false;
      hash = "sha256-xD3LVehqP02v8fsF01BmogKljnjQxnfdc6iqLTcu7FQ=";
    };
  }
]
