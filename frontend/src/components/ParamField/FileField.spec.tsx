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
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react/pure';
import { useState } from 'react';
import { IntlProvider } from 'react-intl';

import * as pb from '@/proto';
import { FakeXhr, installFakeXhr } from '@/lib/fakeXhr';
import { deferred } from '@/lib/async';
import type { PreparedImage } from '@/lib/image';
import { uploads } from '@/lib/uploads';
import { store } from '@/store';
import { deckCapabilities } from '@/pages/workspace/Display/capabilities.fixture';
import { ParamField } from './ParamField';
import { type FieldValue, listItem } from './value';

const prepareImage = rstest.fn();
rstest.mock('@/lib/image', () => ({
    ACCEPTED_IMAGE_TYPES: ['image/jpeg', 'image/png'],
    prepareImage: (...args: unknown[]) => prepareImage(...args),
}));

const hashOf = (n: number) => String(n).repeat(64).slice(0, 64);
const photo = (n: number) => new File([`photo ${n}`], `photo-${n}.jpg`, { type: 'image/jpeg' });
const settled = () => act(() => new Promise(resolve => setTimeout(resolve, 0)));

const image = () => pb.create(pb.ParamFileSchema, { format: pb.FileFormat.IMAGE });

const listOf = (key: string, name: string, maxItems: number, itemKind: pb.ArrayItemKind['kind'], minItems = 0) =>
    pb.create(pb.ManifestParamDefinitionSchema, {
        key,
        name,
        kind: {
            case: 'paramArray',
            value: pb.create(pb.ParamArraySchema, {
                minItems,
                maxItems,
                items: pb.create(pb.ArrayItemKindSchema, { kind: itemKind }),
            }),
        },
    });

const pictureList = (maxItems: number, minItems = 0) =>
    listOf('photos', 'Photos', maxItems, { case: 'paramFile', value: image() }, minItems);

const slideList = listOf('slides', 'Slides', 10, {
    case: 'paramObject',
    value: pb.create(pb.ParamObjectSchema, {
        fields: [
            { key: 'picture', name: 'Picture', kind: { case: 'paramFile', value: image() } },
            { key: 'title', name: 'Title', kind: { case: 'paramString', value: {} } },
        ],
    }),
});

const preparedOf = (file: File): PreparedImage => ({
    hash: hashOf(Number(file.name.match(/\d+/)?.[0])),
    blob: new Blob(['jpeg']),
});

const video = (n: number) => new File([`clip ${n}`], `clip-${n}.mov`, { type: 'video/quicktime' });
const isVideo = (file: File) => file.type.startsWith('video/');
const refusedOf = (file: File): PreparedImage => ({ hash: file.name.padEnd(64, 'v'), refused: 'unsupported' });

function dropOnAdd(...files: File[]): void {
    fireEvent.drop(document.getElementById('f-add') as HTMLElement, { dataTransfer: { files } });
}

/** Holds the next picture's preparation until the returned function hands it its result. */
function deferredPrepare(): (prepared: PreparedImage) => void {
    const reading = deferred<PreparedImage>();
    prepareImage.mockImplementationOnce(() => reading);
    return prepared => void reading.resolve(prepared);
}

// What the last change handed up, so a stale update overwriting another row or the field shows.
let latestSingle: unknown;
let latestRows: unknown[] = [];

function Harness({ definition, initial }: { definition: pb.ManifestParamDefinition; initial: FieldValue }) {
    const [value, setValue] = useState<FieldValue>(initial);
    const record = (next: FieldValue) => {
        latestSingle = Array.isArray(next) ? undefined : next;
        latestRows = Array.isArray(next) ? next.map(item => item.value) : [];
        setValue(next);
    };
    return (
        <IntlProvider locale="en">
            <ParamField id="f" definition={definition} value={value} onChange={(_k, v) => record(v)} timezones={[]} />
        </IntlProvider>
    );
}

const rows = () => document.body.querySelectorAll('[data-list-row]');
/** The status line's text, or null while nothing is read or uploading. */
const statusLine = () => document.querySelector('.cds--inline-loading__text')?.textContent ?? null;

let restoreXhr: () => void;
beforeEach(() => {
    cleanup();
    latestSingle = undefined;
    latestRows = [];
    restoreXhr = installFakeXhr();
    store.setHardwareCapabilities(deckCapabilities());
    URL.createObjectURL = rstest.fn(() => 'blob:preview');
    URL.revokeObjectURL = rstest.fn();
    prepareImage.mockImplementation(async (file: File) => preparedOf(file));
});
afterEach(() => {
    uploads.clear();
    restoreXhr();
    prepareImage.mockReset();
});

describe('a list of pictures', () => {
    test('several dropped files become one row each, each uploaded', async () => {
        render(<Harness definition={pictureList(10)} initial={[]} />);

        dropOnAdd(photo(1), photo(2), photo(3));
        await settled();
        for (const xhr of FakeXhr.sent) xhr.respond(204);
        await settled();

        expect(rows()).toHaveLength(3);
        expect(FakeXhr.sent.map(x => x.url)).toEqual([1, 2, 3].map(n => `/api/uploads/${hashOf(n)}?format=image`));
    });

    test('a drop still being read when a later one lands adds its row after it, keeping both', async () => {
        render(<Harness definition={pictureList(10)} initial={[]} />);
        const finishReading = deferredPrepare();

        dropOnAdd(photo(1));
        dropOnAdd(photo(2));
        await settled();
        finishReading(preparedOf(photo(1)));
        await settled();

        expect(latestRows).toEqual([hashOf(2), hashOf(1)]);
    });

    test('while a drop is read, the zone says which of its pictures is being read, then how many are uploaded', async () => {
        render(<Harness definition={pictureList(10)} initial={[]} />);
        const finishFirst = deferredPrepare();
        const finishSecond = deferredPrepare();

        dropOnAdd(photo(1), photo(2));
        await settled();
        const shown = [statusLine()];
        finishFirst(preparedOf(photo(1)));
        await settled();
        shown.push(statusLine());
        finishSecond(preparedOf(photo(2)));
        await settled();
        shown.push(statusLine());

        expect(shown).toEqual([
            'Preparing picture 1 of 2…',
            'Preparing picture 2 of 2…',
            'Uploading pictures: 0 of 2 done',
        ]);
    });

    test('an older drop still being read never takes over the line of the newer one', async () => {
        render(<Harness definition={pictureList(10)} initial={[]} />);
        const finishOlderFirst = deferredPrepare();
        const finishNewer = deferredPrepare();
        const finishOlderSecond = deferredPrepare();

        dropOnAdd(photo(1), photo(2));
        dropOnAdd(photo(3));
        await settled();
        const shown = [statusLine()];
        finishOlderFirst(preparedOf(photo(1)));
        await settled();
        shown.push(statusLine());
        finishOlderSecond(preparedOf(photo(2)));
        await settled();
        shown.push(statusLine());
        finishNewer(preparedOf(photo(3)));
        await settled();
        shown.push(statusLine());

        expect(shown).toEqual([
            'Preparing the picture…',
            'Preparing the picture…',
            'Preparing the picture…',
            'Uploading pictures: 0 of 3 done',
        ]);
    });

    test('a picture still uploading is never fetched from the device, which has no copy to send yet', async () => {
        const setAttribute = rstest.spyOn(Element.prototype, 'setAttribute');
        render(<Harness definition={pictureList(10)} initial={[]} />);

        dropOnAdd(photo(1));
        await settled();

        const sources = setAttribute.mock.calls.filter(([name]) => name === 'src').map(([, value]) => value);
        setAttribute.mockRestore();
        expect(sources).toEqual(['blob:preview']);
    });

    test('the drop zone comes before the rows, so a long list never pushes it out of view', () => {
        render(<Harness definition={pictureList(10)} initial={[listItem(hashOf(1)), listItem(hashOf(2))]} />);

        const add = document.getElementById('f-add') as HTMLElement;
        expect(add.compareDocumentPosition(rows()[0]) & Node.DOCUMENT_POSITION_FOLLOWING).toBe(
            Node.DOCUMENT_POSITION_FOLLOWING,
        );
    });

    test.each<[string, number, string[], File[]]>([
        ['files past the list’s limit are left out and counted', 2, [], [photo(1), photo(2), photo(3)]],
        ['a drop onto a full list adds nothing and says so', 1, [hashOf(1)], [photo(2)]],
    ])('%s', async (_case, maxItems, initial, files) => {
        render(<Harness definition={pictureList(maxItems)} initial={initial.map(hash => listItem(hash))} />);

        dropOnAdd(...files);
        await settled();

        expect(rows()).toHaveLength(maxItems);
        expect(
            screen.getByText(`One picture was not added: Photos holds at most ${maxItems}.`, { exact: false }),
        ).toBeTruthy();
    });

    test('files of other types take no row a picture of the same drop needs, and are counted', async () => {
        prepareImage.mockImplementation(async (file: File) => (isVideo(file) ? refusedOf(file) : preparedOf(file)));
        render(<Harness definition={pictureList(2)} initial={[]} />);

        dropOnAdd(video(1), video(2), photo(1), photo(2));
        await settled();

        expect({
            rows: latestRows,
            notice: screen.queryByText('2 files were not added: the device shows only JPEG and PNG pictures.'),
            overflow: screen.queryByText(/not added: Photos holds at most/),
        }).toEqual({ rows: [hashOf(1), hashOf(2)], notice: expect.anything(), overflow: null });
    });

    test('a file of another type gets a row saying why where the pictures leave one free', async () => {
        prepareImage.mockImplementation(async (file: File) => (isVideo(file) ? refusedOf(file) : preparedOf(file)));
        render(<Harness definition={pictureList(3)} initial={[]} />);

        dropOnAdd(video(1), photo(1));
        await settled();

        expect({ rows: latestRows, notice: screen.queryByText(/not added: the device shows only/) }).toEqual({
            rows: [hashOf(1), refusedOf(video(1)).hash],
            notice: null,
        });
    });

    test('with one row left after a later drop, a picture still comes before a file of another type dropped ahead of it', async () => {
        prepareImage.mockImplementation(async (file: File) => (isVideo(file) ? refusedOf(file) : preparedOf(file)));
        render(<Harness definition={pictureList(2)} initial={[]} />);
        const finishReading = deferredPrepare();

        dropOnAdd(video(1), photo(1));
        dropOnAdd(photo(2));
        await settled();
        finishReading(preparedOf(photo(1)));
        await settled();

        expect(latestRows).toEqual([hashOf(2), hashOf(1)]);
    });

    test('removing the last picture moves focus to the drop zone button', async () => {
        render(<Harness definition={pictureList(10)} initial={[listItem(hashOf(1))]} />);

        fireEvent.keyDown(screen.getByRole('button', { name: 'Remove Photos, item 1' }), { key: 'Enter' });
        await settled();

        expect(rows()).toHaveLength(0);
        expect(document.activeElement).toBe(document.querySelector('#f-add button'));
    });

    describe('under the drop zone, as rows uploading may be out of view', () => {
        test('the line counts the pictures the device has stored', async () => {
            render(<Harness definition={pictureList(10)} initial={[]} />);
            dropOnAdd(photo(1), photo(2), photo(3));
            await settled();

            FakeXhr.sent[0].respond(204);
            await settled();

            expect(statusLine()).toBe('Uploading pictures: 1 of 3 done');
        });

        test('the line goes once every picture is stored', async () => {
            render(<Harness definition={pictureList(10)} initial={[]} />);
            dropOnAdd(photo(1), photo(2));
            await settled();

            for (const xhr of FakeXhr.sent) xhr.respond(204);
            await settled();

            expect(statusLine()).toBeNull();
        });

        test('pictures the list already held are not counted, as they are not uploading', async () => {
            render(<Harness definition={pictureList(10)} initial={[listItem(hashOf(1))]} />);

            dropOnAdd(photo(2));
            await settled();

            expect(statusLine()).toBe('Uploading the picture…');
        });

        test('a notice counts the refused files, as each one keeps Done waiting', async () => {
            render(<Harness definition={pictureList(10)} initial={[]} />);
            dropOnAdd(photo(1), photo(2), photo(3));
            await settled();

            FakeXhr.sent[0].respond(500);
            FakeXhr.sent[1].respond(507, JSON.stringify({ reason: 'no_space' }));
            await settled();

            expect(screen.getByText('2 files were not added to the device. Their rows say why.')).toBeTruthy();
        });

        test('the line does not interrupt a screen reader, as it changes with every stored picture', async () => {
            render(<Harness definition={pictureList(10)} initial={[]} />);
            dropOnAdd(photo(1), photo(2));
            await settled();

            expect(document.querySelector('.cds--inline-loading')?.getAttribute('aria-live')).toBe('polite');
        });

        test('the line leaves out a refused file, which will never be stored', async () => {
            prepareImage.mockImplementation(async (file: File) => (isVideo(file) ? refusedOf(file) : preparedOf(file)));
            render(<Harness definition={pictureList(10)} initial={[]} />);
            dropOnAdd(photo(1), video(1), photo(2));
            await settled();

            expect(statusLine()).toBe('Uploading pictures: 0 of 2 done');
        });
    });

    test('a refused picture shows its reason in its own row and leaves the others alone', async () => {
        render(<Harness definition={pictureList(10)} initial={[]} />);
        dropOnAdd(photo(1), photo(2));
        await settled();

        FakeXhr.sent[0].respond(204);
        FakeXhr.sent[1].respond(507, JSON.stringify({ reason: 'no_space' }));
        await settled();

        const [first, second] = [...rows()];
        expect(first.textContent).not.toContain('No space left');
        expect(second.textContent).toContain('No space left on the device for pictures.');
    });

    test('a file the browser cannot read is counted, and the others in the drop still become rows', async () => {
        prepareImage.mockImplementation(async (file: File) => {
            if (file.name === 'photo-2.jpg') throw new DOMException('gone', 'NotReadableError');
            return preparedOf(file);
        });
        render(<Harness definition={pictureList(10)} initial={[]} />);

        dropOnAdd(photo(1), photo(2), photo(3));
        await settled();

        expect(rows()).toHaveLength(2);
        expect(screen.getByText(/One picture could not be read/)).toBeTruthy();
    });

    test('a row’s picture is fixed: the row takes no file of its own', () => {
        render(<Harness definition={pictureList(10)} initial={[listItem(hashOf(1))]} />);

        expect(rows()[0].querySelector('input[type="file"], button')).toBeNull();
    });

    test('removing down to the list’s minimum moves focus to the drop zone button', async () => {
        render(<Harness definition={pictureList(10, 1)} initial={[listItem(hashOf(1)), listItem(hashOf(2))]} />);

        fireEvent.keyDown(screen.getByRole('button', { name: 'Remove Photos, item 1' }), { key: 'Enter' });
        await settled();

        expect(document.activeElement).toBe(document.querySelector('#f-add button'));
    });
});

describe('a list of pictures with a title each', () => {
    const slide = (n: number, title: string) => listItem({ picture: hashOf(n), title });

    test('a dropped picture becomes a row whose title is still to be typed', async () => {
        render(<Harness definition={slideList} initial={[]} />);

        dropOnAdd(photo(1));
        await settled();

        expect(screen.getByRole('img', { name: 'Slides, item 1, Picture' }).getAttribute('src')).toBe('blob:preview');
        expect(screen.getByRole('textbox', { name: 'Slides, item 1, Title' })).toBeTruthy();
    });

    test('the line under the drop zone counts the rows’ pictures', async () => {
        render(<Harness definition={slideList} initial={[]} />);
        dropOnAdd(photo(1), photo(2));
        await settled();

        FakeXhr.sent[0].respond(204);
        await settled();

        expect(statusLine()).toBe('Uploading pictures: 1 of 2 done');
    });

    test('the title stays editable while the picture is fixed', () => {
        render(<Harness definition={slideList} initial={[slide(1, 'Lobby')]} />);

        fireEvent.change(screen.getByRole('textbox', { name: 'Slides, item 1, Title' }), {
            target: { value: 'Pool' },
        });

        expect(screen.getByRole<HTMLInputElement>('textbox', { name: 'Slides, item 1, Title' }).value).toBe('Pool');
    });
});

describe('a list whose rows may go without their picture', () => {
    const iconList = listOf('icons', 'Icons', 10, {
        case: 'paramObject',
        value: pb.create(pb.ParamObjectSchema, {
            fields: [
                { key: 'label', name: 'Label', kind: { case: 'paramString', value: {} } },
                { key: 'icon', name: 'Icon', isOptional: true, kind: { case: 'paramFile', value: image() } },
            ],
        }),
    });

    test('keeps its Add button, so a row can start without a picture', () => {
        render(<Harness definition={iconList} initial={[]} />);

        expect(screen.getByRole('button', { name: 'Add to Icons' })).toBeTruthy();
    });

    test('a row stored without its picture can still take one', async () => {
        render(<Harness definition={iconList} initial={[listItem({ label: 'Home', icon: null })]} />);

        fireEvent.drop(screen.getByRole('button', { name: 'Select a picture for Icons, item 1, Icon (optional)' }), {
            dataTransfer: { files: [photo(2)] },
        });
        await settled();
        FakeXhr.sent[0].respond(204);
        await settled();

        expect(latestRows).toEqual([{ label: 'Home', icon: hashOf(2) }]);
    });
});

describe('a list row with two pictures', () => {
    const posterList = listOf('posters', 'Posters', 4, {
        case: 'paramObject',
        value: pb.create(pb.ParamObjectSchema, {
            fields: [
                { key: 'front', name: 'Front', kind: { case: 'paramFile', value: image() } },
                { key: 'back', name: 'Back', isOptional: true, kind: { case: 'paramFile', value: image() } },
            ],
        }),
    });
    const front = 'Posters, item 1, Front';
    const back = 'Posters, item 1, Back (optional)';

    test('a file dropped on an empty picture fills that picture only', async () => {
        render(<Harness definition={posterList} initial={[listItem({ front: hashOf(1) })]} />);

        fireEvent.drop(screen.getByRole('button', { name: `Select a picture for ${back}` }), {
            dataTransfer: { files: [photo(2)] },
        });
        await settled();
        FakeXhr.sent[0].respond(204);
        await settled();

        expect(latestRows).toEqual([{ front: hashOf(1), back: hashOf(2) }]);
    });

    test('a file dropped on a set picture replaces it', async () => {
        render(<Harness definition={posterList} initial={[listItem({ front: hashOf(1), back: hashOf(2) })]} />);

        fireEvent.drop(screen.getByRole('button', { name: `Replace ${front}` }), {
            dataTransfer: { files: [photo(3)] },
        });
        await settled();
        FakeXhr.sent[0].respond(204);
        await settled();

        expect(latestRows).toEqual([{ front: hashOf(3), back: hashOf(2) }]);
    });

    test('two rows whose uploads settle in one tick each keep their own picture', async () => {
        render(
            <Harness
                definition={posterList}
                initial={[listItem({ front: hashOf(1) }), listItem({ front: hashOf(2) })]}
            />,
        );

        for (const [item, n] of [
            [1, 3],
            [2, 4],
        ]) {
            fireEvent.drop(
                screen.getByRole('button', { name: `Select a picture for Posters, item ${item}, Back (optional)` }),
                {
                    dataTransfer: { files: [photo(n)] },
                },
            );
        }
        await settled();
        act(() => {
            FakeXhr.sent[0].respond(204);
            FakeXhr.sent[1].respond(204);
        });
        await settled();

        expect(latestRows).toEqual([
            { front: hashOf(1), back: hashOf(3) },
            { front: hashOf(2), back: hashOf(4) },
        ]);
    });

    test('removing the optional picture clears it alone and leaves focus on its empty box', async () => {
        render(<Harness definition={posterList} initial={[listItem({ front: hashOf(1), back: hashOf(2) })]} />);

        fireEvent.click(screen.getByRole('button', { name: `Remove ${back}` }));
        await settled();

        expect(latestRows).toEqual([{ front: hashOf(1), back: null }]);
        expect(document.activeElement).toBe(screen.getByRole('button', { name: `Select a picture for ${back}` }));
    });

    test('a required picture offers no removal', () => {
        render(<Harness definition={posterList} initial={[listItem({ front: hashOf(1), back: hashOf(2) })]} />);

        expect(screen.queryByRole('button', { name: `Remove ${front}` })).toBeNull();
    });

    test('a refused picture says why under its own box', async () => {
        render(<Harness definition={posterList} initial={[listItem({ front: hashOf(1) })]} />);

        fireEvent.drop(screen.getByRole('button', { name: `Select a picture for ${back}` }), {
            dataTransfer: { files: [photo(2)] },
        });
        await settled();
        FakeXhr.sent[0].respond(413, JSON.stringify({ reason: 'too_large' }));
        await settled();

        const field = screen.getByText('The picture is too large.').parentElement;
        expect(field?.contains(screen.getByRole('button', { name: `Select a picture for ${back}` }))).toBe(true);
    });
});

describe('a single picture', () => {
    const single = pb.create(pb.ManifestParamDefinitionSchema, {
        key: 'photo',
        name: 'Photo',
        isOptional: true,
        kind: { case: 'paramFile', value: pb.create(pb.ParamFileSchema, { format: pb.FileFormat.IMAGE }) },
    });

    test('a set picture keeps its drop zone, and a file dropped there replaces it', async () => {
        render(<Harness definition={single} initial={hashOf(1)} />);

        fireEvent.drop(screen.getByText('Drag and drop a picture here'), { dataTransfer: { files: [photo(2)] } });
        await settled();
        FakeXhr.sent[0].respond(204);
        await settled();

        expect(latestSingle).toBe(hashOf(2));
    });

    test('a refused replacement keeps the previous picture', async () => {
        render(<Harness definition={single} initial={hashOf(1)} />);

        fireEvent.change(document.getElementById('f-input') as HTMLElement, { target: { files: [photo(2)] } });
        await settled();
        FakeXhr.sent[0].respond(413, JSON.stringify({ reason: 'too_large' }));
        await settled();

        expect(screen.getByRole('img').getAttribute('src')).toBe(`/api/uploads/${hashOf(1)}`);
        expect(screen.getByText('The picture is too large.')).toBeTruthy();
    });

    test('a picture replaced while it uploads stops uploading, and the replacement keeps on', async () => {
        render(<Harness definition={single} initial={hashOf(1)} />);
        const input = document.getElementById('f-input') as HTMLElement;

        fireEvent.change(input, { target: { files: [photo(2)] } });
        await settled();
        fireEvent.change(input, { target: { files: [photo(3)] } });
        await settled();

        expect(FakeXhr.sent.map(xhr => xhr.aborted)).toEqual([true, false]);
    });

    test('removing a picture while it uploads stops the upload', async () => {
        render(<Harness definition={single} initial={hashOf(1)} />);

        fireEvent.change(document.getElementById('f-input') as HTMLElement, { target: { files: [photo(2)] } });
        await settled();
        fireEvent.keyDown(screen.getByRole('button', { name: 'Remove Photo (optional)' }), { key: 'Enter' });
        await settled();

        expect(FakeXhr.sent[0].aborted).toBe(true);
    });

    test('a picture that finished uploading stays on the device once the field takes it', async () => {
        render(<Harness definition={single} initial={hashOf(1)} />);

        fireEvent.change(document.getElementById('f-input') as HTMLElement, { target: { files: [photo(2)] } });
        await settled();
        FakeXhr.sent[0].respond(204);
        await settled();

        expect(uploads.state(hashOf(2))?.kind).toBe('done');
    });

    test('a picture still uploading when the field goes stops uploading', async () => {
        const { unmount } = render(<Harness definition={single} initial={hashOf(1)} />);
        fireEvent.change(document.getElementById('f-input') as HTMLElement, { target: { files: [photo(2)] } });
        await settled();

        unmount();
        await settled();

        expect(FakeXhr.sent[0].aborted).toBe(true);
    });

    test('a pick still being read when the field goes uploads nothing', async () => {
        const finishReading = deferredPrepare();
        const { unmount } = render(<Harness definition={single} initial={hashOf(1)} />);
        fireEvent.change(document.getElementById('f-input') as HTMLElement, { target: { files: [photo(2)] } });
        await settled();

        unmount();
        finishReading({ hash: hashOf(2), blob: new Blob(['jpeg']) });
        await settled();

        expect({ uploads: FakeXhr.sent.length, inFlight: uploads.inFlight() }).toEqual({ uploads: 0, inFlight: false });
    });

    test('an earlier pick finishing its upload after a newer pick does not take the field', async () => {
        // The newer pick is still being read when the earlier upload lands.
        prepareImage.mockImplementationOnce(async () => ({ hash: hashOf(2), blob: new Blob(['jpeg']) }));
        const finishReading = deferredPrepare();
        render(<Harness definition={single} initial={hashOf(1)} />);
        const input = document.getElementById('f-input') as HTMLElement;

        fireEvent.change(input, { target: { files: [photo(2)] } });
        await settled();
        fireEvent.change(input, { target: { files: [photo(3)] } });
        await settled();
        FakeXhr.sent[0].respond(204);
        await settled();

        expect(latestSingle).toBeUndefined();
        finishReading({ hash: hashOf(3), blob: new Blob(['jpeg']) });
        await settled();
        FakeXhr.sent[1].respond(204);
        await settled();
        expect(latestSingle).toBe(hashOf(3));
    });

    test('an earlier pick still being read when a newer one lands neither uploads nor takes the field', async () => {
        const finishReading = deferredPrepare();
        prepareImage.mockImplementationOnce(async () => ({ hash: hashOf(3), blob: new Blob(['jpeg']) }));
        render(<Harness definition={single} initial={hashOf(1)} />);
        const input = document.getElementById('f-input') as HTMLElement;

        fireEvent.change(input, { target: { files: [photo(2)] } });
        fireEvent.change(input, { target: { files: [photo(3)] } });
        await settled();
        FakeXhr.sent[0].respond(204);
        await settled();
        finishReading({ hash: hashOf(2), blob: new Blob(['jpeg']) });
        await settled();

        expect(FakeXhr.sent).toHaveLength(1);
        expect(latestSingle).toBe(hashOf(3));
    });

    test('a picked picture says it is being prepared until it is read', async () => {
        const finishReading = deferredPrepare();
        render(<Harness definition={single} initial={hashOf(1)} />);

        fireEvent.change(document.getElementById('f-input') as HTMLElement, { target: { files: [photo(2)] } });
        await settled();
        const shown = [statusLine()];
        finishReading(preparedOf(photo(2)));
        await settled();
        shown.push(statusLine());

        expect(shown).toEqual(['Preparing the picture…', null]);
    });

    test('an earlier pick read first leaves the line to the newer pick until that one is read', async () => {
        const finishEarlier = deferredPrepare();
        const finishNewer = deferredPrepare();
        render(<Harness definition={single} initial={hashOf(1)} />);
        const input = document.getElementById('f-input') as HTMLElement;

        fireEvent.change(input, { target: { files: [photo(2)] } });
        fireEvent.change(input, { target: { files: [photo(3)] } });
        await settled();
        finishEarlier(preparedOf(photo(2)));
        await settled();
        const shown = [statusLine()];
        finishNewer(preparedOf(photo(3)));
        await settled();
        shown.push(statusLine());

        expect(shown).toEqual(['Preparing the picture…', null]);
    });

    test('removing the picture while a pick is read takes the preparing line with it', async () => {
        deferredPrepare();
        render(<Harness definition={single} initial={hashOf(1)} />);

        fireEvent.change(document.getElementById('f-input') as HTMLElement, { target: { files: [photo(2)] } });
        await settled();
        fireEvent.click(screen.getByRole('button', { name: 'Remove Photo (optional)' }));
        await settled();

        expect(statusLine()).toBeNull();
    });

    test('removing the picture moves focus to the drop zone button', async () => {
        render(<Harness definition={single} initial={hashOf(1)} />);

        fireEvent.keyDown(screen.getByRole('button', { name: 'Remove Photo (optional)' }), { key: 'Enter' });
        await settled();

        expect(latestSingle).toBeNull();
        expect(document.activeElement).toBe(document.querySelector('#f button'));
    });

    test('a pick from the empty field keeps focus on the zone button as the upload starts', async () => {
        render(<Harness definition={single} initial={null} />);
        const button = document.querySelector<HTMLButtonElement>('#f button') as HTMLButtonElement;
        button.focus();

        fireEvent.change(document.getElementById('f-input') as HTMLElement, { target: { files: [photo(2)] } });
        await settled();

        expect(screen.getByRole('img')).toBeTruthy();
        expect(document.activeElement).toBe(button);
    });

    test('a file the browser cannot read says so and keeps the previous picture', async () => {
        prepareImage.mockRejectedValueOnce(new DOMException('gone', 'NotReadableError'));
        render(<Harness definition={single} initial={hashOf(1)} />);

        fireEvent.change(document.getElementById('f-input') as HTMLElement, { target: { files: [photo(2)] } });
        await settled();

        expect(screen.getByText('The picture could not be read. Pick it again.')).toBeTruthy();
        expect(screen.getByRole('img').getAttribute('src')).toBe(`/api/uploads/${hashOf(1)}`);
    });
});

describe('a list of pictures whose dialog closes', () => {
    test('a drop still being read adds nothing and uploads nothing', async () => {
        const finishReading = deferredPrepare();
        const { unmount } = render(<Harness definition={pictureList(10)} initial={[]} />);
        dropOnAdd(photo(1));
        await settled();

        unmount();
        finishReading({ hash: hashOf(1), blob: new Blob(['jpeg']) });
        await settled();

        expect({ handedUp: latestRows, uploads: FakeXhr.sent.length }).toEqual({ handedUp: [], uploads: 0 });
    });
});
