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

import { afterEach, describe, test, expect, rstest } from '@rstest/core';
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react/pure';
import { MemoryRouter } from 'react-router';
import { IntlProvider } from 'react-intl';
import { HelmetProvider } from '@dr.pogodin/react-helmet';
import { Code, ConnectError } from '@connectrpc/connect';

import InitSetup from './InitSetup';
import * as pb from '@/proto';
import { mocks } from '@/proto/transport';
import { store } from '@/store';
import type { ServiceMocks } from '@/lib/proto';
import { proto, timezones } from '@/mocks';
import { deckCapabilities, deckSystemWire } from '@/pages/workspace/Display/capabilities.fixture';
import type { Capabilities } from '@/lib/system';

// `mocks.service` wants every method typed;
// at runtime it only registers what we pass.
// This lets us register a typed subset.
type AnyService = Parameters<typeof mocks.service>[0];
function registerMocks<S extends AnyService>(service: S, methods: Partial<ServiceMocks<S>>): void {
    mocks.service(service, methods as ServiceMocks<S>);
}

const miner = deckCapabilities({ miningSupported: true, ethernetSupported: true, productName: 'Braiins Mini Miner' });
const deck = deckCapabilities();

const POOL_URL = 'stratum+tcp://solo.stratum.braiins.com:3333';
const HOSTNAME = 'miner-01';
const settingsData = pb.create(pb.SettingsDataResponseSchema, {
    timezones,
    timezoneId: timezones[0]?.id ?? 'Europe/Prague',
    timeFormat: pb.TimeFormat.TIME_FORMAT_24_HOUR,
    dateFormat: pb.DateFormat.DD_MM_YYYY_DOT,
    numberFormat: pb.NumberFormat.SPACE_GROUP_COMMA_DECIMAL,
    temperatureUnit: pb.TemperatureUnit.CELSIUS,
    unitSystem: pb.UnitSystem.METRIC,
    hostname: HOSTNAME,
    pool: pb.create(pb.PoolConfigSchema, { url: POOL_URL, user: '' }),
    network: pb.create(pb.NetworkConfigSchema, { protocol: { case: 'dhcp', value: {} } }),
});

type SetupDeviceMock = ServiceMocks<typeof pb.services.InitialSetupService>['setupDevice'];

function installMocks(capabilities: Capabilities, setupDevice: SetupDeviceMock): void {
    mocks.clear();
    store.setHardwareCapabilities(capabilities);
    registerMocks(pb.services.InitialSetupService, {
        getSettingsData: () => settingsData,
        setupDevice,
    });
}

// jsdom won't let us spy on location.replace directly; swap the whole location.
const REAL_LOCATION = window.location;
function stubReplace(): ReturnType<typeof rstest.fn> {
    const replace = rstest.fn();
    Object.defineProperty(window, 'location', {
        configurable: true,
        value: Object.assign(new URL(window.location.href), { replace }),
    });
    return replace;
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

function renderPage() {
    return render(
        <HelmetProvider>
            <IntlProvider locale="en">
                <MemoryRouter>
                    <InitSetup />
                </MemoryRouter>
            </IntlProvider>
        </HelmetProvider>,
    );
}

afterEach(() => {
    cleanup();
    bootOffering(false);
    mocks.clear();
    rstest.restoreAllMocks();
    Object.defineProperty(window, 'location', { configurable: true, value: REAL_LOCATION });
});

describe('InitSetup', () => {
    test('a miner gets the pool and network form, prefilled from the backend', async () => {
        installMocks(
            miner,
            rstest.fn(() => ({})),
        );
        renderPage();

        await screen.findByDisplayValue(POOL_URL);
        expect(screen.getByText('Mining Pool')).toBeTruthy();
        expect(screen.getByText('Ethernet Network')).toBeTruthy();
        expect(screen.getByDisplayValue(HOSTNAME)).toBeTruthy();
    });

    test('a display device gets the localization form only', async () => {
        installMocks(
            deck,
            rstest.fn(() => ({})),
        );
        renderPage();

        await screen.findByText('Time, Date and Regional Settings');
        expect(screen.queryByText('Mining Pool')).toBeNull();
    });

    test('a display device leaving the setup has the store read what the form saved', async () => {
        installMocks(
            deck,
            rstest.fn(() => ({})),
        );
        const load = rstest.spyOn(store, 'loadFormats').mockResolvedValue();
        renderPage();

        await screen.findByText('Time, Date and Regional Settings');
        fireEvent.click(screen.getByRole('button', { name: 'Save and Continue' }));

        await waitFor(() => expect(load).toHaveBeenCalledTimes(1));
    });

    test('a setup can have dates follow the language', async () => {
        let received: pb.SettingsRequest | undefined;
        installMocks(deck, ({ req }) => {
            received = req;
            return {};
        });
        rstest.spyOn(store, 'loadFormats').mockResolvedValue();
        bootOffering(true);
        renderPage();

        fireEvent.click(await screen.findByText('DD.MM.YYYY'));
        fireEvent.click(await screen.findByText('Follow the language'));
        fireEvent.click(screen.getByRole('button', { name: 'Save and Continue' }));

        await waitFor(() => expect(received).toBeDefined());
        expect(received?.dateFormat).toBe(pb.DateFormat.FOLLOW_LANGUAGE);
    });

    test('a setup can have numbers follow the language', async () => {
        let received: pb.SettingsRequest | undefined;
        installMocks(deck, ({ req }) => {
            received = req;
            return {};
        });
        rstest.spyOn(store, 'loadFormats').mockResolvedValue();
        bootOffering(true);
        renderPage();

        fireEvent.click(await screen.findByText('1 234 567,89'));
        fireEvent.click(await screen.findByText('Follow the language'));
        fireEvent.click(screen.getByRole('button', { name: 'Save and Continue' }));

        await waitFor(() => expect(received).toBeDefined());
        expect(received?.numberFormat).toBe(pb.NumberFormat.FOLLOW_LANGUAGE);
    });

    test('a setup without the languages offers no layout that follows them', async () => {
        installMocks(deck, () => ({}));
        rstest.spyOn(store, 'loadFormats').mockResolvedValue();
        renderPage();

        fireEvent.click(await screen.findByText('DD.MM.YYYY'));

        expect(await screen.findByText('M/D/YYYY')).toBeDefined();
        expect(screen.queryByText('Follow the language')).toBeNull();
    });

    test('a setup without the languages offers no number format that follows them', async () => {
        installMocks(deck, () => ({}));
        rstest.spyOn(store, 'loadFormats').mockResolvedValue();
        renderPage();

        fireEvent.click(await screen.findByText('1 234 567,89'));

        expect(await screen.findByText('1,234,567.89')).toBeDefined();
        expect(screen.queryByText('Follow the language')).toBeNull();
    });

    test('saving a miner sends the pool and network and leaves for the site root', async () => {
        let received: pb.SettingsRequest | undefined;
        const setupDevice: SetupDeviceMock = ({ req }) => {
            received = req;
            return {};
        };
        installMocks(miner, setupDevice);
        const replace = stubReplace();
        const load = rstest.spyOn(store, 'loadFormats').mockResolvedValue();
        renderPage();

        await screen.findByDisplayValue(POOL_URL);
        fireEvent.click(screen.getByRole('button', { name: 'Save and Continue' }));

        await waitFor(() => expect(received).toBeDefined());
        expect(received?.pool?.url).toBe(POOL_URL);
        expect(received?.hostname).toBe(HOSTNAME);
        expect(received?.network?.protocol.case).toBe('dhcp');
        await waitFor(() => expect(replace).toHaveBeenCalledWith('/'));
        expect(load, 'a full reload reads them at boot').not.toHaveBeenCalled();
    });

    test('a failed settings load holds the form behind a Retry that reloads it', async () => {
        let attempts = 0;
        installMocks(
            miner,
            rstest.fn(() => ({})),
        );
        registerMocks(pb.services.InitialSetupService, {
            getSettingsData: () => {
                attempts += 1;
                if (attempts === 1) throw new ConnectError('boom', Code.Unavailable);
                return settingsData;
            },
            setupDevice: rstest.fn(() => ({})),
        });
        renderPage();

        const retry = await screen.findByRole('button', { name: 'Retry' });
        expect(screen.queryByText('Mining Pool')).toBeNull();

        fireEvent.click(retry);

        await screen.findByDisplayValue(POOL_URL);
        expect(screen.queryByRole('button', { name: 'Retry' })).toBeNull();
    });
});

describe('InitSetup save that the network restart may drop', () => {
    // The first read loads the form, every later one
    // is the probe asking whether the setup applied
    function saveMinerFailing(setupError: ConnectError, probe: () => pb.SettingsDataResponse): () => number {
        let reads = 0;
        installMocks(miner, () => {
            throw setupError;
        });
        registerMocks(pb.services.InitialSetupService, {
            getSettingsData: () => {
                reads += 1;
                return reads === 1 ? settingsData : probe();
            },
        });
        return () => reads;
    }

    test('a lost connection the probe finds applied leaves the setup', async () => {
        saveMinerFailing(proto.lostConnection(), () => {
            throw new ConnectError('The device is already set up.', Code.FailedPrecondition);
        });
        const replace = stubReplace();
        renderPage();

        await screen.findByDisplayValue(POOL_URL);
        fireEvent.click(screen.getByRole('button', { name: 'Save and Continue' }));

        await waitFor(() => expect(replace).toHaveBeenCalledWith('/'));
    });

    test('a lost connection the probe finds still pending says the save failed', async () => {
        saveMinerFailing(proto.lostConnection(), () => settingsData);
        const replace = stubReplace();
        renderPage();

        await screen.findByDisplayValue(POOL_URL);
        fireEvent.click(screen.getByRole('button', { name: 'Save and Continue' }));

        await screen.findByText('Failed to save the device setup!');
        expect(replace).not.toHaveBeenCalled();
    });

    test("the device's own Unavailable is shown without probing", async () => {
        const reads = saveMinerFailing(
            new ConnectError('The network is being reconfigured.', Code.Unavailable),
            () => settingsData,
        );
        renderPage();

        await screen.findByDisplayValue(POOL_URL);
        fireEvent.click(screen.getByRole('button', { name: 'Save and Continue' }));

        await screen.findByText('The network is being reconfigured.');
        expect(reads(), 'only the form load read the settings').toBe(1);
    });
});
