// Copyright (C) 2026  Braiins Forge s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

import { ACCEPTED_IMAGE_TYPES, type PreparedImage, prepareImage } from '@/lib/image';
import type { DisplaySize } from '@/lib/system';

/**
 * Prepares the pictures among `files` one at a time until `room` of them are ready,
 * so a drop of many photos holds one in memory at once.
 * A picture the browser cannot read gives its place to the next one; the pictures left past `room` are never read.
 * The other files come back refused in `notPictures`, unread: they take no room a picture needs.
 * `onPicture` hears which of the pictures that fit the list is being read.
 */
export async function prepareImages(
    files: File[],
    room: number,
    display: DisplaySize,
    onPicture: (current: number, total: number) => void,
): Promise<{ prepared: PreparedImage[]; notPictures: PreparedImage[]; unreadable: number }> {
    const pictures = files.filter(file => ACCEPTED_IMAGE_TYPES.includes(file.type));
    const prepared: PreparedImage[] = [];
    let unreadable = 0;
    const total = Math.min(pictures.length, room);
    for (const file of pictures) {
        if (prepared.length >= room) break;
        onPicture(prepared.length + 1, total);
        try {
            prepared.push(await prepareImage(file, display));
        } catch {
            unreadable += 1;
        }
    }
    const notPictures = await Promise.all(
        files.filter(file => !pictures.includes(file)).map(file => prepareImage(file, display)),
    );
    return { prepared, notPictures, unreadable };
}
