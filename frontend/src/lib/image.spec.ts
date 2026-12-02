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

import { afterEach, describe, expect, rstest, test } from '@rstest/core';

import { MAX_DECODE_IMAGE_PIXELS, PROBE_COLOURS, prepareImage, scaleFactor } from './image';

const DECK = { W: 1280, H: 480 };
// SHA-256 of "abc", FIPS 180-2 appendix B.1.
const ABC_SHA256 = 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad';

afterEach(() => {
    rstest.restoreAllMocks();
});

describe('scaleFactor', () => {
    test('a picture smaller than the display is never enlarged', () => {
        expect(scaleFactor(640, 240, DECK.W, DECK.H)).toBe(1);
    });

    test.each([
        ['a landscape photo', 4032, 3024],
        ['a portrait photo', 3024, 4032],
        ['a panorama', 12_000, 1500],
    ])('%s still covers the whole display after scaling', (_case, w, h) => {
        const s = scaleFactor(w, h, DECK.W, DECK.H);

        expect(Math.round(w * s)).toBeGreaterThanOrEqual(DECK.W);
        expect(Math.round(h * s)).toBeGreaterThanOrEqual(DECK.H);
    });

    test('a 12 MP portrait photo scales under the decode limit', () => {
        const s = scaleFactor(3024, 4032, DECK.W, DECK.H);

        expect(Math.round(3024 * s) * Math.round(4032 * s)).toBeLessThanOrEqual(MAX_DECODE_IMAGE_PIXELS);
    });
});

// jsdom decodes no image and has no canvas encoder, so the tests stand both in.
function stubDecodedImage(width: number, height: number): void {
    URL.createObjectURL = rstest.fn(() => 'blob:original');
    URL.revokeObjectURL = rstest.fn();
    HTMLImageElement.prototype.decode = async () => {};
    rstest.spyOn(HTMLImageElement.prototype, 'naturalWidth', 'get').mockReturnValue(width);
    rstest.spyOn(HTMLImageElement.prototype, 'naturalHeight', 'get').mockReturnValue(height);
}

test('a file that is no picture is refused without reading it', async () => {
    const video = new File(['frames'], 'clip.mp4', { type: 'video/mp4' });
    const read = rstest.spyOn(video, 'arrayBuffer');

    const prepared = await prepareImage(video, { width: DECK.W, height: DECK.H });

    expect({ refused: 'refused' in prepared && prepared.refused, read: read.mock.calls.length }).toEqual({
        refused: 'unsupported',
        read: 0,
    });
});

test('a panorama too long to fit the decode limit once scaled is refused', async () => {
    // Covering the 480 px height leaves it 19 200 px wide: 9.2 MP.
    stubDecodedImage(40_000, 1_000);

    const prepared = await prepareImage(new File(['abc'], 'p.jpg', { type: 'image/jpeg' }), {
        width: DECK.W,
        height: DECK.H,
    });

    expect(prepared).toEqual({ hash: ABC_SHA256, refused: 'too_many_pixels' });
});

/** Stands in for the canvas; its `i`th pixel readback gives `readBack(i)`. */
function stubCanvas(reencoded: Blob, readBack: (probe: number) => readonly number[]) {
    let probes = 0;
    const context = {
        fillStyle: '',
        drawImage: rstest.fn(),
        fillRect: rstest.fn(),
        getImageData: () => ({ data: Uint8ClampedArray.from([...readBack(probes++), 255]) }),
    };
    rstest
        .spyOn(HTMLCanvasElement.prototype, 'getContext')
        .mockReturnValue(context as unknown as CanvasRenderingContext2D);
    const toBlob = rstest
        .spyOn(HTMLCanvasElement.prototype, 'toBlob')
        .mockImplementation(callback => callback(reencoded));
    return { context, toBlob };
}

const drawn = (probe: number): readonly number[] => PROBE_COLOURS[probe] ?? [];

test('a 12 MP phone photo over the decode limit as taken fits once scaled, so it uploads re-encoded under the hash of the original file', async () => {
    const reencoded = new Blob(['re-encoded'], { type: 'image/jpeg' });
    stubDecodedImage(4032, 3024);
    stubCanvas(reencoded, drawn);

    const prepared = await prepareImage(new File(['abc'], 'p.jpg', { type: 'image/jpeg' }), {
        width: DECK.W,
        height: DECK.H,
    });

    expect(prepared).toEqual({ hash: ABC_SHA256, blob: reencoded });
});

test('a transparent PNG lands on black, and the whole photo is drawn at the scaled size, not cropped to its corner', async () => {
    stubDecodedImage(4032, 3024);
    const { context } = stubCanvas(new Blob(['re-encoded']), drawn);

    await prepareImage(new File(['abc'], 'p.png', { type: 'image/png' }), { width: DECK.W, height: DECK.H });

    // 4032 × 3024 covers the 1280 × 480 display at 1280 × 960.
    const fillOrder = context.fillRect.mock.invocationCallOrder.at(-1) ?? Number.POSITIVE_INFINITY;
    expect({
        fill: [context.fillStyle, context.fillRect.mock.lastCall],
        draw: context.drawImage.mock.lastCall?.slice(1),
        fillBeforeDraw: fillOrder < context.drawImage.mock.invocationCallOrder[0],
    }).toEqual({ fill: ['black', [0, 0, 1280, 960]], draw: [0, 0, 1280, 960], fillBeforeDraw: true });
});

const LOW_BITS_FLIPPED = 0b11;

test("a canvas whose readback Firefox's randomization nudges still uploads", async () => {
    stubDecodedImage(4032, 3024);
    stubCanvas(new Blob(['re-encoded']), probe => drawn(probe).map(channel => channel - LOW_BITS_FLIPPED));

    const prepared = await prepareImage(new File(['abc'], 'p.jpg', { type: 'image/jpeg' }), {
        width: DECK.W,
        height: DECK.H,
    });

    expect('blob' in prepared).toBe(true);
});

test.each([
    ['first', 0],
    ['second', 1],
])(
    "a canvas that hides the %s probe colour is refused unencoded, so no random pixels reach the device under the photo's hash",
    async (_case, hidden) => {
        stubDecodedImage(4032, 3024);
        const { toBlob } = stubCanvas(new Blob(['random pixels']), probe =>
            probe === hidden ? [0, 0, 0] : drawn(probe),
        );

        const prepared = await prepareImage(new File(['abc'], 'p.jpg', { type: 'image/jpeg' }), {
            width: DECK.W,
            height: DECK.H,
        });

        expect({ prepared, encoded: toBlob.mock.calls.length }).toEqual({
            prepared: { hash: ABC_SHA256, refused: 'blocked' },
            encoded: 0,
        });
    },
);
