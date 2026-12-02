// Copyright (C) 2026  Braiins Systems s.r.o.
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

import { isPlainObject } from 'es-toolkit';

import type { Locale } from '@/lib/intl';

// BMC serves `/system.js`, a script assigning `window.SYSTEM`:
// the platform's `HardwareCapabilities` and, with the languages, the one the web boots in.
// BMC always generates the file, so a missing or malformed global is a fault, never a plain Deck.

export interface System {
    capabilities: Capabilities;
    /** Whether the device offers its languages; a device without them sends no `i18n` at all. */
    i18n: boolean;
    /**
     * The language the device boots the web in, with its catalog.
     * `null` boots in English: a device without its languages sends none,
     * and neither does one whose setting it no longer offers.
     */
    language: null | Locale;
}
export interface DisplaySize {
    width: number;
    height: number;
}
export interface Capabilities {
    combinedScenesSupported: boolean;
    wifiSupported: boolean;
    ethernetSupported: boolean;
    miningSupported: boolean;
    soundSupported: boolean;
    ledSupported: boolean;
    alarmSupported: boolean;
    boserManaged: boolean;
    productName: string;
    /** The panel's size in pixels; a picture is prepared to cover it. */
    display: DisplaySize;
}

class SystemParseError extends Error {
    constructor(...path: string[]) {
        super(`system.js: \`${path.join('.')}\` is missing or has the wrong type`);
    }
}

function bool(caps: Record<string, unknown>, key: string): boolean {
    const v = caps[key];
    if (typeof v !== 'boolean') throw new SystemParseError('capabilities', key);
    return v;
}

function positiveInteger(display: Record<string, unknown>, key: string): number {
    const v = display[key];
    if (typeof v !== 'number' || !Number.isInteger(v) || v <= 0)
        throw new SystemParseError('capabilities', 'display', key);
    return v;
}

function parseDisplay(display: unknown): DisplaySize {
    if (!isPlainObject(display)) throw new SystemParseError('capabilities', 'display');
    return { width: positiveInteger(display, 'width'), height: positiveInteger(display, 'height') };
}

function parseCapabilities(caps: unknown): Capabilities {
    if (!isPlainObject(caps)) throw new SystemParseError('capabilities');
    const productName = caps.product_name;
    if (typeof productName !== 'string') throw new SystemParseError('capabilities', 'product_name');
    if (caps.slot_grid != null && !isPlainObject(caps.slot_grid))
        throw new SystemParseError('capabilities', 'slot_grid');
    return {
        combinedScenesSupported: caps.slot_grid != null,
        wifiSupported: bool(caps, 'wifi_supported'),
        ethernetSupported: bool(caps, 'ethernet_supported'),
        miningSupported: bool(caps, 'mining_supported'),
        soundSupported: bool(caps, 'sound_supported'),
        ledSupported: bool(caps, 'led_supported'),
        alarmSupported: bool(caps, 'alarm_supported'),
        boserManaged: bool(caps, 'boser_managed'),
        productName,
        display: parseDisplay(caps.display),
    };
}

/**
 * A language without a tag boots in English;
 * a catalog that is not an object is left out, the language kept.
 */
function parseLanguage(raw: unknown): null | Locale {
    if (!isPlainObject(raw) || typeof raw.tag !== 'string' || raw.tag === '') return null;
    return { tag: raw.tag, messages: isPlainObject(raw.messages) ? (raw.messages as Locale['messages']) : undefined };
}

export function parseSystem(raw: unknown): System {
    if (!isPlainObject(raw)) throw new Error('system.js: `window.SYSTEM` is not set');
    return {
        capabilities: parseCapabilities(raw.capabilities),
        i18n: raw.i18n === true,
        language: parseLanguage(raw.language),
    };
}

/** Reads the global the deferred `system.js` script in index.html assigns before the bundle runs. */
export function readSystem(): System {
    return parseSystem((window as { SYSTEM?: unknown }).SYSTEM);
}
