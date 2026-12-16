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

import { describe, test, expect } from '@rstest/core';

import { NumberFormat } from '@/proto/gen/web/shared_pb';

import { formatBytes } from './bytes';

const dotted = (bytes: bigint | number, placeholder?: string): string =>
    formatBytes(bytes, NumberFormat.COMMA_GROUP_DOT_DECIMAL, 'en-GB', placeholder);

const followed = (bytes: bigint | number, language: string): string =>
    formatBytes(bytes, NumberFormat.FOLLOW_LANGUAGE, language);

describe('formatBytes', () => {
    test('formats sub-kB counts with a plain B unit', () => {
        expect(dotted(0)).toBe('0 B');
        expect(dotted(1)).toBe('1 B');
        expect(dotted(500)).toBe('500 B');
        expect(dotted(999)).toBe('999 B');
    });

    test('applies SI prefixes on a decimal scale (1 kB = 1000 B)', () => {
        expect(dotted(1_000)).toBe('1 kB');
        expect(dotted(1_500)).toBe('1.5 kB');
        expect(dotted(348_000_000)).toBe('348 MB');
        expect(dotted(2_000_000_000)).toBe('2 GB');
    });

    test('keeps up to 4 significant figures, trimming trailing zeros', () => {
        expect(dotted(1_234_567)).toBe('1.235 MB');
    });

    test('accepts bigint, the uint64 wire type for byte fields', () => {
        expect(dotted(365_000_000n)).toBe('365 MB');
        expect(dotted(1_500n)).toBe('1.5 kB');
    });

    test('preserves the sign of a negative count', () => {
        // d3-format renders the sign with U+2212 (MINUS SIGN), not an ASCII hyphen.
        expect(dotted(-1_500)).toBe('−1.5 kB');
        expect(dotted(-500)).toBe('−500 B');
    });

    test('returns the placeholder for non-finite input', () => {
        expect(dotted(Number.NaN)).toBe('—');
        expect(dotted(Number.POSITIVE_INFINITY, 'n/a')).toBe('n/a');
        expect(followed(Number.NaN, 'en-GB')).toBe('—');
    });

    test.each([
        [NumberFormat.SPACE_GROUP_COMMA_DECIMAL, '1,5 kB'],
        [NumberFormat.COMMA_GROUP_DOT_DECIMAL, '1.5 kB'],
        [NumberFormat.DOT_GROUP_COMMA_DECIMAL, '1,5 kB'],
        [NumberFormat.SPACE_GROUP_DOT_DECIMAL, '1.5 kB'],
    ])('number format %i writes %s', (numberFormat, expected) => {
        // French writes `ko` under Follow, a fixed format keeps `kB`.
        expect(formatBytes(1_500, numberFormat, 'fr')).toBe(expected);
    });

    interface LanguageCase {
        language: string;
        expected: string;
    }
    test.each<LanguageCase>([
        { language: 'en-GB', expected: '1.5 kB' },
        { language: 'de', expected: '1,5 kB' },
        { language: 'fr', expected: '1,5 ko' },
        { language: 'zh', expected: '1.5 kB' },
    ])('under Follow the language $language writes $expected', ({ language, expected }) => {
        expect(followed(1_500, language).replace(/\s/g, ' ')).toBe(expected);
    });

    interface SizeCase {
        bytes: number;
        expected: string;
    }
    test.each<SizeCase>([
        { bytes: 1_000, expected: '1 kB' },
        { bytes: 1_234_567, expected: '1.235 MB' },
        { bytes: 999_949, expected: '999.9 kB' },
        { bytes: 999_950, expected: '1 MB' },
        { bytes: 2_000_000_000, expected: '2 GB' },
        { bytes: 3_000_000_000_000, expected: '3 TB' },
        { bytes: 4_000_000_000_000_000, expected: '4 PB' },
        { bytes: -1_500, expected: '-1.5 kB' },
    ])('under Follow English writes $bytes bytes as $expected', ({ bytes, expected }) => {
        expect(followed(bytes, 'en-GB')).toBe(expected);
    });

    test.each<LanguageCase & SizeCase>([
        { language: 'en-GB', bytes: 0, expected: '0 bytes' },
        { language: 'en-GB', bytes: 1, expected: '1 byte' },
        { language: 'en-GB', bytes: 999, expected: '999 bytes' },
        { language: 'de', bytes: 999, expected: '999 Byte' },
        { language: 'zh', bytes: 999, expected: '999字节' },
    ])('under Follow $language spells the unit of $bytes bytes out as $expected', ({ language, bytes, expected }) => {
        expect(followed(bytes, language)).toBe(expected);
    });

    test('under Follow a size past the largest unit stays in it', () => {
        expect(followed(5_000_000_000_000_000_000n, 'en-GB')).toBe('5,000 PB');
    });
});
