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

import { describe, expect, rstest, test } from '@rstest/core';
import type { PreparedImage } from './image';
import { prepareImages } from './prepareImages';

const read: string[] = [];
rstest.mock('@/lib/image', () => ({
    ACCEPTED_IMAGE_TYPES: ['image/jpeg', 'image/png'],
    prepareImage: async (f: File): Promise<PreparedImage> => {
        read.push(f.name);
        if (f.name.startsWith('unreadable')) throw new Error('the browser cannot read it');
        if (f.name.startsWith('refused') || f.type === 'video/quicktime')
            return { hash: f.name, refused: 'unsupported' };
        return { hash: f.name, blob: f };
    },
}));

const display = { width: 1280, height: 480 };
const file = (name: string) => new File([name], name, { type: 'image/jpeg' });
const video = (name: string) => new File([name], name, { type: 'video/quicktime' });

describe('prepareImages', () => {
    test('an unreadable file gives its place in the list to the next one', async () => {
        const { prepared, unreadable } = await prepareImages(
            [file('unreadable'), file('a'), file('b')],
            2,
            display,
            () => {},
        );
        expect({ hashes: prepared.map(p => p.hash), unreadable }).toEqual({ hashes: ['a', 'b'], unreadable: 1 });
    });

    test('a file of another type takes no place from the pictures dropped with it', async () => {
        const { prepared, notPictures } = await prepareImages(
            [video('clip-1'), video('clip-2'), file('a'), file('b')],
            2,
            display,
            () => {},
        );
        expect({
            prepared: prepared.map(p => p.hash),
            notPictures: notPictures.map(p => p.hash),
        }).toEqual({ prepared: ['a', 'b'], notPictures: ['clip-1', 'clip-2'] });
    });

    test('a picture refused once read still takes its place, so a drop of such pictures is read no further', async () => {
        read.length = 0;
        await prepareImages([file('refused-1'), file('refused-2'), file('a')], 2, display, () => {});
        expect(read).toEqual(['refused-1', 'refused-2']);
    });

    test('a file past the free rows is never read', async () => {
        read.length = 0;
        await prepareImages([file('a'), file('b'), file('c')], 2, display, () => {});
        expect(read).toEqual(['a', 'b']);
    });

    test('the count names the picture being read among those that fit, an unreadable file taking no number', async () => {
        const heard: [number, number][] = [];
        await prepareImages([file('unreadable'), file('a'), file('b'), file('c')], 2, display, (current, total) =>
            heard.push([current, total]),
        );
        expect(heard).toEqual([
            [1, 2],
            [1, 2],
            [2, 2],
        ]);
    });
});
