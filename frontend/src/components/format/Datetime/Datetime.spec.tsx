// Copyright (C) 2025  Braiins Systems s.r.o.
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

import { afterEach, beforeEach, describe, test, expect } from '@rstest/core';
import { act, cleanup, render } from '@testing-library/react/pure';

import * as pb from '@/proto';
import { mocks } from '@/proto/transport';
import type { ServiceMocks } from '@/lib/proto';
import { store } from '@/store';
import { deckSystemWire } from '@/pages/workspace/Display/capabilities.fixture';

import { Date as DateOnly } from './Date';
import { Datetime, type DatetimeProps } from './Datetime';

beforeEach(cleanup);

async function prefer(dateFormat: pb.DateFormat, timeFormat: pb.TimeFormat, language?: string): Promise<void> {
    const methods: Partial<ServiceMocks<typeof pb.ConfigurationService>> = {
        getGeneralSettingsData: () =>
            pb.create(pb.GeneralSettingsDataResponseSchema, { dateFormat, timeFormat, language }),
    };
    mocks.service(pb.ConfigurationService, methods as ServiceMocks<typeof pb.ConfigurationService>);
    await store.loadFormats();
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

function renderDatetime(props: DatetimeProps) {
    const utils = render(<Datetime {...props} />);

    return {
        ...utils,
        time: () => utils.baseElement.querySelector('span'),
    };
}

const props = {
    value: 1571665269,
    format: '%d.%m.%Y %H:%M:%S',
    placeholder: 'placeholder',
    tzname: 'UTC',
};

describe('<Datetime />', () => {
    test('checks if a timestamp is changed into a correct format', () => {
        const { time } = renderDatetime({ ...props });

        expect(time()?.textContent).toEqual('21.10.2019 13:41:09');
    });
});

describe("<Date /> and <Datetime /> by the device's preferences", () => {
    // 5 August 2025, 14:07 UTC: single digits, so a padded layout differs from an unpadded one.
    const value = Date.UTC(2025, 7, 5, 14, 7) / 1e3;
    const morning = Date.UTC(2025, 7, 5, 9, 5) / 1e3;
    const written = (rendered: { baseElement: HTMLElement }) => rendered.baseElement.querySelector('span')?.textContent;

    afterEach(async () => {
        bootOffering(false);
        await prefer(pb.DateFormat.DD_MM_YYYY_DOT, pb.TimeFormat.TIME_FORMAT_24_HOUR);
        mocks.clear();
    });

    test.each([
        [pb.DateFormat.DD_MM_YYYY_DOT, '05.08.2025'],
        [pb.DateFormat.DD_MM_YYYY_SLASH, '05/08/2025'],
        [pb.DateFormat.D_M_YYYY_SLASH, '5/8/2025'],
        [pb.DateFormat.M_D_YYYY_SLASH, '8/5/2025'],
        [pb.DateFormat.DD_MM_YYYY_DASH, '05-08-2025'],
        [pb.DateFormat.YYYY_M_D_SLASH, '2025/8/5'],
        [pb.DateFormat.YYYY_MM_DD_DOT, '2025.08.05'],
        [pb.DateFormat.YYYY_MM_DD_DASH, '2025-08-05'],
    ])('date layout %i writes %s', async (dateFormat, expected) => {
        await prefer(dateFormat, pb.TimeFormat.TIME_FORMAT_24_HOUR);

        expect(written(render(<DateOnly value={value} />))).toEqual(expected);
    });

    test.each([
        ['en-GB', '05/08/2025'],
        ['en-US', '8/5/2025'],
        ['de', '5.8.2025'],
        ['zh', '2025/8/5'],
    ])('under Follow the device language %s writes %s', async (language, expected) => {
        await prefer(pb.DateFormat.FOLLOW_LANGUAGE, pb.TimeFormat.TIME_FORMAT_24_HOUR, language);
        expect(written(render(<DateOnly value={value} />))).toEqual(expected);
    });

    test('under Follow, settings naming no language write as a device offering languages speaks', async () => {
        bootOffering(true);
        await prefer(pb.DateFormat.FOLLOW_LANGUAGE, pb.TimeFormat.TIME_FORMAT_24_HOUR);
        expect(written(render(<DateOnly value={value} />))).toEqual('05/08/2025');
    });

    test('under Follow a shown date follows a change of the device language', async () => {
        await prefer(pb.DateFormat.FOLLOW_LANGUAGE, pb.TimeFormat.TIME_FORMAT_24_HOUR, 'en-GB');
        const rendered = render(<DateOnly value={value} />);
        await act(() => prefer(pb.DateFormat.FOLLOW_LANGUAGE, pb.TimeFormat.TIME_FORMAT_24_HOUR, 'en-US'));
        expect(written(rendered)).toEqual('8/5/2025');
    });

    test.each([
        [pb.TimeFormat.TIME_FORMAT_24_HOUR, '05.08.2025 14:07'],
        [pb.TimeFormat.TIME_FORMAT_12_HOUR, '05.08.2025 2:07 PM'],
    ])('time format %i writes %s', async (timeFormat, expected) => {
        await prefer(pb.DateFormat.DD_MM_YYYY_DOT, timeFormat);

        expect(written(render(<Datetime value={value} />))).toEqual(expected);
    });

    test.each([
        [pb.DateFormat.FOLLOW_LANGUAGE, 'zh', '2025/8/5 下午2:07'],
        [pb.DateFormat.DD_MM_YYYY_DOT, 'zh', '05.08.2025 下午2:07'],
        [pb.DateFormat.DD_MM_YYYY_DOT, 'en-GB', '05.08.2025 2:07 pm'],
    ])('under date layout %i the device language %s writes the time: %s', async (dateFormat, language, expected) => {
        await prefer(dateFormat, pb.TimeFormat.TIME_FORMAT_12_HOUR, language);

        expect(written(render(<Datetime value={value} />))).toEqual(expected);
    });

    test.each([
        ['en-GB', '05.08.2025 09:05'],
        ['zh', '05.08.2025 09:05'],
        ['cs', '05.08.2025 9:05'],
    ])('a 24-hour time in %s pads its hour as the language does: %s', async (language, expected) => {
        await prefer(pb.DateFormat.DD_MM_YYYY_DOT, pb.TimeFormat.TIME_FORMAT_24_HOUR, language);

        expect(written(render(<Datetime value={morning} />))).toEqual(expected);
    });

    test.each([
        [pb.TimeFormat.TIME_FORMAT_12_HOUR, '05.08.2025 12:05 am'],
        [pb.TimeFormat.TIME_FORMAT_24_HOUR, '05.08.2025 00:05'],
    ])('time format %i writes midnight as the device does: %s', async (timeFormat, expected) => {
        await prefer(pb.DateFormat.DD_MM_YYYY_DOT, timeFormat, 'en-GB');
        const midnight = Date.UTC(2025, 7, 5, 0, 5) / 1e3;

        expect(written(render(<Datetime value={midnight} />))).toEqual(expected);
    });

    test('the time is written in the time zone the date is', async () => {
        await prefer(pb.DateFormat.FOLLOW_LANGUAGE, pb.TimeFormat.TIME_FORMAT_12_HOUR, 'zh');
        // 20:07 UTC is past midnight in Shanghai, so either half left in UTC shows.
        const evening = Date.UTC(2025, 7, 5, 20, 7) / 1e3;

        expect(written(render(<Datetime value={evening} tzname="Asia/Shanghai" />))).toEqual('2025/8/6 上午4:07');
    });

    test('under a fixed layout, a language Intl refuses leaves the placeholder', async () => {
        await prefer(pb.DateFormat.DD_MM_YYYY_DOT, pb.TimeFormat.TIME_FORMAT_24_HOUR, 'not a tag');

        expect(written(render(<Datetime value={value} placeholder="---" />))).toEqual('---');
    });

    test('a shown date follows a change of the preferences', async () => {
        await prefer(pb.DateFormat.DD_MM_YYYY_DOT, pb.TimeFormat.TIME_FORMAT_24_HOUR);
        const rendered = render(<DateOnly value={value} />);

        await act(() => prefer(pb.DateFormat.YYYY_MM_DD_DASH, pb.TimeFormat.TIME_FORMAT_24_HOUR));

        expect(written(rendered)).toEqual('2025-08-05');
    });

    test('a shown date and time follow a change of the preferences', async () => {
        await prefer(pb.DateFormat.DD_MM_YYYY_DOT, pb.TimeFormat.TIME_FORMAT_24_HOUR);
        const rendered = render(<Datetime value={value} />);

        await act(() => prefer(pb.DateFormat.YYYY_MM_DD_DASH, pb.TimeFormat.TIME_FORMAT_12_HOUR));

        expect(written(rendered)).toEqual('2025-08-05 2:07 PM');
    });

    test('an explicit format wins over them', async () => {
        await prefer(pb.DateFormat.M_D_YYYY_SLASH, pb.TimeFormat.TIME_FORMAT_12_HOUR);

        const { time } = renderDatetime({ value, format: '%Y' });

        expect(time()?.textContent).toEqual('2025');
    });
});
