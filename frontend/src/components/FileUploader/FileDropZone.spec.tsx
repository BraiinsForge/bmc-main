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

import { afterEach, expect, rstest, test } from '@rstest/core';
import { cleanup, fireEvent, render } from '@testing-library/react/pure';

import { FileDropZone } from './FileDropZone';

const file = (n: number) => new File([`f${n}`], `f${n}.jpg`, { type: 'image/jpeg' });

afterEach(cleanup);

test.each([
    ['takes every dropped file when multiple', true, 3],
    ['takes only the first dropped file otherwise', false, 1],
])('%s', (_case, multiple, expected) => {
    const onFiles = rstest.fn();
    render(
        <FileDropZone id="z" accept={['image/jpeg']} multiple={multiple} title="t" buttonText="b" onFiles={onFiles} />,
    );

    fireEvent.drop(document.getElementById('z') as HTMLElement, {
        dataTransfer: { files: [file(1), file(2), file(3)] },
    });

    expect(onFiles).toHaveBeenCalledWith(
        [file(1), file(2), file(3)].slice(0, expected).map(f => expect.objectContaining({ name: f.name })),
    );
});
