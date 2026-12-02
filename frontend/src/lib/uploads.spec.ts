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

import { afterEach, beforeEach, describe, expect, rstest, test } from '@rstest/core';

import { store } from '@/store';
import { FakeXhr, installFakeXhr } from './fakeXhr';
import { uploads } from './uploads';

const HASH = 'a'.repeat(64);
const blob = () => new Blob(['jpeg'], { type: 'image/jpeg' });
const settled = () => new Promise(resolve => setTimeout(resolve, 0));

let restore: () => void;
beforeEach(() => {
    restore = installFakeXhr();
});
afterEach(() => {
    uploads.clear();
    restore();
});

describe('uploads', () => {
    test('puts the picture under its hash as the JPEG the device insists on', () => {
        uploads.start(HASH, blob());

        expect(FakeXhr.sent.map(x => [x.method, x.url, x.headers['Content-Type']])).toEqual([
            ['PUT', `/api/uploads/${HASH}?format=image`, 'image/jpeg'],
        ]);
    });

    test('a picture already uploading is not sent twice', () => {
        uploads.start(HASH, blob());
        uploads.start(HASH, blob());

        expect(FakeXhr.sent).toHaveLength(1);
    });

    test('a picture still being read counts as in flight, so nothing saves without it', async () => {
        let finish: (value: string) => void = () => {};
        const work = uploads.preparing(new Promise<string>(resolve => (finish = resolve)));
        expect(uploads.inFlight()).toBe(true);

        finish('read');
        await work;

        expect(uploads.inFlight()).toBe(false);
    });

    test('a picture picked again after its upload finished is sent again, as the device may have collected it', async () => {
        uploads.start(HASH, blob());
        FakeXhr.sent[0].respond(204);
        await settled();

        uploads.start(HASH, blob());

        expect(FakeXhr.sent).toHaveLength(2);
    });

    test('an upload nothing holds any more stops, and holds back no save', async () => {
        const other = 'b'.repeat(64);
        uploads.start(HASH, blob());
        const release = uploads.want(HASH);
        uploads.start(other, blob());
        uploads.want(other);

        release();
        await settled();

        expect(FakeXhr.sent.map(xhr => xhr.aborted)).toEqual([true, false]);
        expect(uploads.blocks([HASH])).toBe(false);
    });

    test('a picture let go of and held again at once keeps uploading', async () => {
        uploads.start(HASH, blob());
        uploads.want(HASH)();
        uploads.want(HASH);
        await settled();

        expect(FakeXhr.sent[0].aborted).toBe(false);
    });

    test('a picture held twice keeps uploading until both let go of it', async () => {
        uploads.start(HASH, blob());
        const first = uploads.want(HASH);
        const second = uploads.want(HASH);

        first();
        await settled();
        expect(FakeXhr.sent[0].aborted).toBe(false);

        second();
        await settled();
        expect(FakeXhr.sent[0].aborted).toBe(true);
    });

    test('closing a form stops even the uploads still held', () => {
        uploads.start(HASH, blob());
        uploads.want(HASH);

        uploads.abortAll();

        expect(FakeXhr.sent[0].aborted).toBe(true);
    });

    test('a picture picked again after its upload was stopped uploads afresh, and the stopped one does not overwrite it', async () => {
        uploads.start(HASH, blob());
        uploads.abortAll();
        uploads.start(HASH, blob());
        await settled();

        expect({ sent: FakeXhr.sent.map(xhr => xhr.aborted), state: uploads.state(HASH)?.kind }).toEqual({
            sent: [true, false],
            state: 'uploading',
        });
    });

    test("a stopped upload's late progress leaves the picture's new upload the one that stops", () => {
        uploads.start(HASH, blob());
        uploads.abortAll();
        uploads.start(HASH, blob());
        FakeXhr.sent[0].upload.onprogress?.({ lengthComputable: true, loaded: 1, total: 2 });
        uploads.abortAll();

        expect(FakeXhr.sent.map(xhr => xhr.aborted)).toEqual([true, true]);
    });

    test('blocks a save while the picture uploads, and frees it once stored', async () => {
        uploads.start(HASH, blob());
        expect(uploads.blocks([HASH])).toBe(true);

        FakeXhr.sent[0].respond(204);
        await settled();

        expect(uploads.blocks([HASH])).toBe(false);
    });

    test('forgetting refusals frees a refused picture and keeps one still uploading', async () => {
        const other = 'b'.repeat(64);
        uploads.start(HASH, blob());
        FakeXhr.sent[0].respond(500);
        await settled();
        uploads.start(other, blob());

        uploads.forgetRefusals();

        expect(uploads.blocks([HASH])).toBe(false);
        expect(uploads.blocks([other])).toBe(true);
    });

    test.each<[string, (xhr: FakeXhr) => void, string]>([
        [
            'a refusal keeps the device’s reason',
            xhr => xhr.respond(413, JSON.stringify({ reason: 'too_large' })),
            'too_large',
        ],
        [
            'a reason the web app does not know reads as a plain failure',
            xhr => xhr.respond(500, JSON.stringify({ reason: 'cosmic_rays' })),
            'failed',
        ],
        [
            'an upload the device never answers ends as a failure rather than uploading for good',
            xhr => {
                expect(xhr.timeout).toBeGreaterThan(0);
                xhr.expire();
            },
            'failed',
        ],
    ])('%s, and blocks the save', async (_case, answer, reason) => {
        uploads.start(HASH, blob());

        answer(FakeXhr.sent[0]);
        await settled();

        expect(uploads.state(HASH)).toEqual({ kind: 'refused', reason });
        expect(uploads.blocks([HASH])).toBe(true);
    });

    test('a lost session makes the store check it', async () => {
        const recheck = rstest.spyOn(store, 'recheckSession').mockResolvedValue();
        uploads.start(HASH, blob());

        FakeXhr.sent[0].respond(401);
        await settled();

        expect(recheck).toHaveBeenCalled();
    });

    describe('pictures dropped together', () => {
        const [first, second, third] = ['a', 'b', 'c'].map(c => c.repeat(64));

        test('go out two at a time, so a waiting one never runs out its timeout in the queue', () => {
            for (const hash of [first, second, third]) uploads.start(hash, blob());

            expect(FakeXhr.sent.map(xhr => xhr.url)).toEqual([
                `/api/uploads/${first}?format=image`,
                `/api/uploads/${second}?format=image`,
            ]);
        });

        test('go out in the order they were added, so the first rows fill first', async () => {
            const fourth = 'd'.repeat(64);
            for (const hash of [first, second, third, fourth]) uploads.start(hash, blob());

            FakeXhr.sent[0].respond(204);
            await settled();

            expect(FakeXhr.sent.map(xhr => xhr.url)).toEqual([
                `/api/uploads/${first}?format=image`,
                `/api/uploads/${second}?format=image`,
                `/api/uploads/${third}?format=image`,
            ]);
        });

        test('a waiting picture counts as uploading, so nothing saves without it', () => {
            for (const hash of [first, second, third]) uploads.start(hash, blob());

            expect({ blocks: uploads.blocks([third]), state: uploads.state(third) }).toMatchObject({
                blocks: true,
                state: { kind: 'uploading', progress: 0 },
            });
        });

        test.each<[string, (xhr: FakeXhr) => void]>([
            ['a stored upload', xhr => xhr.respond(204)],
            ['a refused upload', xhr => xhr.respond(500)],
            ['an upload the device never answers', xhr => xhr.expire()],
        ])('%s frees its slot for the next picture waiting', async (_case, end) => {
            for (const hash of [first, second, third]) uploads.start(hash, blob());

            end(FakeXhr.sent[0]);
            await settled();

            expect(FakeXhr.sent.map(xhr => xhr.url)).toContain(`/api/uploads/${third}?format=image`);
        });

        test('a waiting picture let go of is never sent', async () => {
            for (const hash of [first, second, third]) uploads.start(hash, blob());
            uploads.want(third)();
            await settled();

            FakeXhr.sent[0].respond(204);
            await settled();

            expect(FakeXhr.sent).toHaveLength(2);
        });

        test('a waiting picture let go of and picked again is sent once', async () => {
            for (const hash of [first, second, third]) uploads.start(hash, blob());
            uploads.want(third)();
            await settled();
            uploads.start(third, blob());

            FakeXhr.sent[0].respond(204);
            FakeXhr.sent[1].respond(204);
            await settled();

            expect(FakeXhr.sent.filter(xhr => xhr.url.includes(third))).toHaveLength(1);
        });

        test('closing a form drops the waiting pictures and frees every slot', async () => {
            for (const hash of [first, second, third]) uploads.start(hash, blob());
            uploads.abortAll();
            await settled();

            uploads.start('d'.repeat(64), blob());
            uploads.start('e'.repeat(64), blob());

            expect(FakeXhr.sent.map(xhr => xhr.url.slice('/api/uploads/'.length, -'?format=image'.length))).toEqual([
                first,
                second,
                'd'.repeat(64),
                'e'.repeat(64),
            ]);
        });
    });

    test('a picture this page never uploaded does not block, as the device already holds it', () => {
        expect(uploads.blocks([HASH])).toBe(false);
    });
});
