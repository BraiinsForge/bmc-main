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

import { formatLocale } from 'd3-format';
import { NumberFormat } from '@/proto/gen/web/shared_pb';

type FixedFormat = Exclude<NumberFormat, NumberFormat.FOLLOW_LANGUAGE>;

// The decimal mark the device writes its figures with (`NumberFormat` in `bmc-shared/utils`).
// Only the decimal: the `.4~s` format has no `,` flag, so its figures are never grouped.
const DECIMAL_MARKS: Record<FixedFormat, string> = {
    [NumberFormat.UNSPECIFIED]: ',',
    [NumberFormat.SPACE_GROUP_COMMA_DECIMAL]: ',',
    [NumberFormat.COMMA_GROUP_DOT_DECIMAL]: '.',
    [NumberFormat.DOT_GROUP_COMMA_DECIMAL]: ',',
    [NumberFormat.SPACE_GROUP_DOT_DECIMAL]: '.',
};

const SIGNIFICANT_DIGITS = 4;

// By thousands, as far as `Intl.NumberFormat` has units.
const BYTE_UNITS = ['byte', 'kilobyte', 'megabyte', 'gigabyte', 'terabyte', 'petabyte'];

/** `n` bytes as `language` writes them, the unit included. */
function languageBytes(n: number, language: string): string {
    // Rounded first, so that 999,950 reads as one megabyte rather than a thousand kilobytes.
    const exponent = Number(n.toExponential(SIGNIFICANT_DIGITS - 1).split('e')[1]);
    const thousands = Math.min(Math.max(Math.floor(exponent / 3), 0), BYTE_UNITS.length - 1);
    return new Intl.NumberFormat(language, {
        style: 'unit',
        unit: BYTE_UNITS[thousands],
        // CLDR's short English for a bare byte has no plural: "512 byte".
        unitDisplay: thousands === 0 ? 'long' : 'short',
        maximumSignificantDigits: SIGNIFICANT_DIGITS,
    }).format(n / 1_000 ** thousands);
}

/**
 * Format a byte count as a human-readable string with an SI unit, by the given preference,
 * and under Follow as `language` writes it, its unit included.
 *
 * With a dot decimal: `1_500n` → `"1.5 kB"`, `348_000_000` → `"348 MB"`, `500` → `"500 B"`.
 * Accepts `bigint` (the wire type for `uint64` byte fields) or `number`;
 * non-finite input returns `placeholder`.
 */
export function formatBytes(
    bytes: bigint | number,
    numberFormat: NumberFormat,
    language: string,
    placeholder = '—',
): string {
    const n = Number(bytes);
    if (!Number.isFinite(n)) return placeholder;
    if (numberFormat === NumberFormat.FOLLOW_LANGUAGE) return languageBytes(n, language);

    // SI-prefixed, up to 4 significant figures, trailing zeros trimmed.
    // Decimal scale (1 kB = 1000 B).
    const fmt = formatLocale({
        decimal: DECIMAL_MARKS[numberFormat],
        thousands: '',
        grouping: [3],
        currency: ['', ''],
    }).format('.4~s');

    // d3 SI output is a (possibly signed) number ending in at most one prefix
    // letter (k/M/G/…). Split off that letter and keep everything else verbatim,
    // so the sign (d3 uses U+2212) and decimals survive.
    const formatted = fmt(n);
    const prefix = /\p{L}$/u.test(formatted) ? formatted.slice(-1) : '';
    const value = prefix ? formatted.slice(0, -1) : formatted;
    return `${value} ${prefix}B`;
}
