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

import invariant from 'invariant';
import { sha256 } from '@noble/hashes/sha2.js';
import { bytesToHex, utf8ToBytes } from '@noble/hashes/utils.js';

import type { DisplaySize } from '@/lib/system';

/** The widget host's decode limit (`bmc-render`'s `MAX_DECODE_IMAGE_PIXELS`). */
export const MAX_DECODE_IMAGE_PIXELS = 4_194_304;
/** At 0.9 the uploads budget still holds hundreds of pictures, so a lower quality would give up detail for nothing. */
export const JPEG_QUALITY = 0.9;
/** PNG as well as JPEG makes iOS Safari hand over a HEIC photo converted to JPEG. */
export const ACCEPTED_IMAGE_TYPES = ['image/jpeg', 'image/png'];

export type PrepareRefusal = 'too_many_pixels' | 'unsupported' | 'blocked';
export type PreparedImage = { hash: string; blob: Blob } | { hash: string; refused: PrepareRefusal };

/** The factor that makes a w×h picture cover W×H, never enlarging it. */
export function scaleFactor(w: number, h: number, W: number, H: number): number {
    return Math.min(1, Math.max(W / w, H / h));
}

async function sha256Hex(file: Blob): Promise<string> {
    return bytesToHex(sha256(new Uint8Array(await file.arrayBuffer())));
}

/** Names a file refused unread, so its row can say why. The name never reaches the device. */
function unreadId(file: File): string {
    return bytesToHex(sha256(utf8ToBytes(`${file.type}\n${file.size}\n${file.lastModified}\n${file.name}`)));
}

export const PROBE_COLOURS: readonly (readonly [number, number, number])[] = [
    [200, 30, 120],
    [40, 220, 90],
];
/** Firefox's canvas randomization flips low bits of a readback, which still leaves the user's picture. */
export const PROBE_TOLERANCE = 16;

/**
 * Whether the canvas hands back what was drawn on it.
 * Firefox's resistFingerprinting and stricter fingerprinting protection give the page random pixels instead,
 * and its `toBlob` answers under the same check as `getImageData`.
 */
function readsBack(context: CanvasRenderingContext2D): boolean {
    return PROBE_COLOURS.every(colour => {
        context.fillStyle = `rgb(${colour.join(' ')})`;
        context.fillRect(0, 0, 1, 1);
        const read = context.getImageData(0, 0, 1, 1).data;
        return colour.every((channel, i) => Math.abs(read[i] - channel) <= PROBE_TOLERANCE);
    });
}

/**
 * Hashes the original (`crypto.subtle` is missing over plain http), then re-encodes it scaled to cover the display.
 * Drawing an `<img>` applies its EXIF orientation; the device drops whatever metadata the canvas encoder adds.
 */
export async function prepareImage(file: File, display: DisplaySize): Promise<PreparedImage> {
    // A dropped video could be gigabytes; only a picture is read.
    if (!ACCEPTED_IMAGE_TYPES.includes(file.type)) return { hash: unreadId(file), refused: 'unsupported' };
    const hash = await sha256Hex(file);
    const url = URL.createObjectURL(file);
    try {
        const img = new Image();
        img.src = url;
        try {
            await img.decode();
        } catch {
            return { hash, refused: 'unsupported' };
        }
        const s = scaleFactor(img.naturalWidth, img.naturalHeight, display.width, display.height);
        const width = Math.round(img.naturalWidth * s);
        const height = Math.round(img.naturalHeight * s);
        if (width * height > MAX_DECODE_IMAGE_PIXELS) return { hash, refused: 'too_many_pixels' };

        const canvas = document.createElement('canvas');
        canvas.width = width;
        canvas.height = height;
        const context = canvas.getContext('2d');
        invariant(context, 'BUG: a fresh canvas always has a 2D context');
        if (!readsBack(context)) return { hash, refused: 'blocked' };
        // JPEG has no alpha: a PNG's transparent pixels land on this black rather than on what the encoder picks.
        context.fillStyle = 'black';
        context.fillRect(0, 0, width, height);
        context.drawImage(img, 0, 0, width, height);
        const blob = await new Promise<null | Blob>(resolve => canvas.toBlob(resolve, 'image/jpeg', JPEG_QUALITY));
        return blob ? { hash, blob } : { hash, refused: 'unsupported' };
    } finally {
        URL.revokeObjectURL(url);
    }
}
