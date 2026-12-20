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

import { cleanup, render, screen } from '@testing-library/react/pure';
import { IntlProvider } from 'react-intl';
import { afterEach, describe, expect, rstest, test } from '@rstest/core';

import * as pb from '@/proto';
import { mocks } from '@/proto/transport';
import type { ServiceMocks } from '@/lib/proto';
import { store } from '@/store';

import { SectionUpgrade } from './SectionUpgrade';

const deviceFormats = store.formats;

async function prefer(numberFormat: pb.NumberFormat, language: string): Promise<void> {
    const methods: Partial<ServiceMocks<typeof pb.ConfigurationService>> = {
        getGeneralSettingsData: () => pb.create(pb.GeneralSettingsDataResponseSchema, { numberFormat, language }),
    };
    mocks.service(pb.ConfigurationService, methods as ServiceMocks<typeof pb.ConfigurationService>);
    await store.loadFormats();
}

afterEach(async () => {
    cleanup();
    await prefer(deviceFormats.number, deviceFormats.language);
    mocks.clear();
});

describe('SectionUpgrade', () => {
    interface SizeCase {
        numberFormat: pb.NumberFormat;
        size: RegExp;
    }
    test.each<SizeCase>([
        { numberFormat: pb.NumberFormat.COMMA_GROUP_DOT_DECIMAL, size: /^346\.5 MB$/ },
        { numberFormat: pb.NumberFormat.FOLLOW_LANGUAGE, size: /^346,5\sMo$/ },
    ])(
        'a French device under number format $numberFormat offers an upgrade of $size',
        async ({ numberFormat, size }) => {
            await prefer(numberFormat, 'fr');

            render(
                <IntlProvider locale="en">
                    <SectionUpgrade
                        automaticUpgrades={{ value: true, onChange: rstest.fn() }}
                        systemVersion="26.09"
                        packagesVersion={null}
                        status={{
                            kind: 'upgrade-available',
                            upgradeInfo: pb.create(pb.CheckForUpgradeResponseSchema, {
                                firmware: { version: '26.10', fileSizeBytes: 346_500_000n },
                            }),
                        }}
                        onCheckUpdates={rstest.fn()}
                        onStartUpgrade={rstest.fn()}
                    />
                </IntlProvider>,
            );

            expect(screen.getByText(size)).toBeTruthy();
        },
    );
});
