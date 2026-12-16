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
import { cleanup, fireEvent, render, screen } from '@testing-library/react/pure';
import { IntlProvider } from 'react-intl';

import * as pb from '@/proto';
import { store } from '@/store';
import { deckSystemWire } from '@/pages/workspace/Display/capabilities.fixture';
import { SectionGeneral, type SectionGeneralProps } from './SectionGeneral';

function field<T>(value: T) {
    return { value, disabled: false, error: '', onChange: rstest.fn() };
}

const languages = [
    pb.create(pb.LanguageInfoSchema, { tag: 'en-GB', nativeName: 'English (UK)' }),
    pb.create(pb.LanguageInfoSchema, { tag: 'zh', nativeName: '简体中文' }),
];

function renderSection(
    language: SectionGeneralProps['language'],
    timezone: SectionGeneralProps['timezone'] = null,
    dateFormat: pb.DateFormat = pb.DateFormat.DD_MM_YYYY_DASH,
    numberFormat: pb.NumberFormat = pb.NumberFormat.SPACE_GROUP_DOT_DECIMAL,
): void {
    render(
        <IntlProvider locale="en">
            <SectionGeneral
                timeFormat={field(pb.TimeFormat.TIME_FORMAT_24_HOUR)}
                timezone={timezone}
                language={language}
                dateFormat={field(dateFormat)}
                firstWeekDay={field(pb.Weekday.MONDAY)}
                temperatureUnits={field(pb.TemperatureUnit.CELSIUS)}
                unitSystem={field(pb.UnitSystem.METRIC)}
                numberFormat={field(numberFormat)}
                systemActionsOwned={false}
                onFactoryReset={rstest.fn()}
                onSystemReboot={rstest.fn()}
                onDownloadSupportArchive={rstest.fn()}
            />
        </IntlProvider>,
    );
}

/**
 * Boots the store as a device whose languages
 * are on, or as one without them.
 */
function bootOffering(i18n: boolean): void {
    Object.assign(window, { SYSTEM: { ...deckSystemWire(), i18n } });
    store.boot();
    Reflect.deleteProperty(window, 'SYSTEM');
}

afterEach(() => {
    cleanup();
    bootOffering(false);
});

describe('SectionGeneral control names', () => {
    test.each(['Timezone', 'Date Format', 'First Day of the Week', 'Number Format'])(
        'the %s control is named by its field',
        name => {
            const prague = pb.create(pb.TimezoneSchema, { id: 'Europe/Prague', label: 'Prague', offset: '+02:00' });
            renderSection(null, { ...field(prague), items: [prague] });

            expect(screen.getByRole('combobox', { name })).toBeTruthy();
        },
    );
});

describe('SectionGeneral date format picker', () => {
    test('a device whose dates follow the language shows it closed', () => {
        renderSection(null, null, pb.DateFormat.FOLLOW_LANGUAGE);

        expect(screen.getByRole('combobox', { name: 'Date Format' }).textContent).toContain('Follow the language');
    });

    test('a device without the languages offers no layout that follows them', async () => {
        renderSection(null);

        fireEvent.click(screen.getByText('DD-MM-YYYY'));

        expect(await screen.findByText('M/D/YYYY')).toBeDefined();
        expect(screen.queryByText('Follow the language')).toBeNull();
    });

    test('a device with the languages offers the layout that follows them', async () => {
        bootOffering(true);
        renderSection(null);

        fireEvent.click(screen.getByText('DD-MM-YYYY'));

        expect(await screen.findByText('Follow the language')).toBeDefined();
    });
});

describe('SectionGeneral number format picker', () => {
    test('a device whose numbers follow the language shows it closed', () => {
        renderSection(null, null, undefined, pb.NumberFormat.FOLLOW_LANGUAGE);

        expect(screen.getByRole('combobox', { name: 'Number Format' }).textContent).toContain('Follow the language');
    });

    test('a device without the languages offers no format that follows them', async () => {
        renderSection(null);

        fireEvent.click(screen.getByText('1 234 567.89'));

        expect(await screen.findByText('1,234,567.89')).toBeDefined();
        expect(screen.queryByText('Follow the language')).toBeNull();
    });

    test('a device with the languages offers the format that follows them', async () => {
        bootOffering(true);
        renderSection(null);

        fireEvent.click(screen.getByText('1 234 567.89'));

        expect(await screen.findByText('Follow the language')).toBeDefined();
    });
});

describe('SectionGeneral language picker', () => {
    test('a device that does not offer its languages shows no picker', () => {
        renderSection(null);

        expect(screen.queryByText('Language')).toBeNull();
    });

    test('shows the language in effect and sets the one picked', () => {
        const language = { ...field('en-GB'), items: languages };
        renderSection(language);

        fireEvent.click(screen.getByText('English (UK)'));
        fireEvent.click(screen.getByText('简体中文'));

        expect(language.onChange).toHaveBeenCalledWith('zh');
    });

    test('the language dropdown is named for screen readers', () => {
        renderSection({ ...field('en-GB'), items: languages });

        expect(screen.getByRole('combobox', { name: 'Language' })).toBeTruthy();
    });

    test('a language the device no longer offers selects nothing and says so', () => {
        renderSection({ ...field<string | null>(null), items: languages, unavailable: true });

        expect(screen.getByRole('combobox', { name: 'Language' })).toBeTruthy();
        for (const { nativeName } of languages) {
            expect(screen.queryByText(nativeName)).toBeNull();
        }
        expect(screen.getByText('Language no longer available')).toBeTruthy();
    });
});
