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

import { afterEach, beforeEach, describe, test, expect, rstest } from '@rstest/core';
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react/pure';
import { MemoryRouter } from 'react-router';
import { type IntlShape, RawIntlProvider } from 'react-intl';
import { HelmetProvider } from '@dr.pogodin/react-helmet';
import { ConnectError, Code } from '@connectrpc/connect';

import Settings from './Settings';
import * as pb from '@/proto';
import { mocks } from '@/proto/transport';
import { store } from '@/store';
import { deckCapabilities, deckSystemWire } from '@/pages/workspace/Display/capabilities.fixture';
import { Toaster, toast } from '@/lib/toast';
import AppContext, { getAppContextDefault } from '@/context';
import type { ServiceMocks } from '@/lib/proto';
import { intlFor } from '@/lib/intl';
import { pseudoIntl } from '@/mocks/intl';
import { proto } from '@/mocks/proto';

// Committing an upgrade goes through the confirm-modal context; answer it per test.
// A spy so tests can assert how many times the confirmation was actually asked.
let confirmAnswer = true;
const confirmSpy = rstest.fn(() => Promise.resolve(confirmAnswer));
const appContext = { ...getAppContextDefault(), confirm: confirmSpy };

// Fake-timer helper: advance and flush the RPC/debounce promise chain inside act().
const advance = async (ms: number): Promise<void> => {
    await act(async () => {
        await rstest.advanceTimersByTimeAsync(ms);
    });
};

// The server instance id the reconcile polls: the first read is the pre-upgrade
// baseline, later reads return `polledInstanceId` — set it different to simulate the
// app cycling after `finished`.
let baselineInstanceId = 'instance-pre';
let polledInstanceId = 'instance-pre';
let instanceReads = 0;
let metadataReads = 0;
let timezoneReads = 0;
let metadataFailsAfterFirstRead = false;
// Reads after the first return `secondStamp` when set, after `secondReadDelay` ms.
let secondStamp: string | null = null;
let secondReadDelay = 0;
let firstReadDelay = 0;

// jsdom won't let us spy on location.reload directly; swap the whole location.
const REAL_LOCATION = window.location;
function stubReload(): ReturnType<typeof rstest.fn> {
    const reload = rstest.fn();
    Object.defineProperty(window, 'location', {
        configurable: true,
        value: Object.assign(new URL(window.location.href), { reload }),
    });
    return reload;
}

// `mocks.service` wants every method typed; at runtime it only registers what we
// pass. This lets us register a typed subset.
type AnyService = Parameters<typeof mocks.service>[0];
function registerMocks<S extends AnyService>(service: S, methods: Partial<ServiceMocks<S>>): void {
    mocks.service(service, methods as ServiceMocks<S>);
}

// A package-only offer: no firmware, so the backend would arbitrate this as an
// AppRestart. All the fold cares about is that it yields an upgradeId to start.
function packageOffer(stamp: string | null = '2026.07.04-424f9a7f-26.07'): pb.CheckForUpgradeResponse {
    const packages = pb.create(pb.PackageUpgradePlanSchema, {
        changes: [
            pb.create(pb.PackageChangeSchema, {
                name: 'core',
                versionFrom: '26.06',
                versionTo: '26.07',
                category: 'system',
            }),
        ],
    });
    if (stamp != null) packages.bmcVersion = stamp;
    return pb.create(pb.CheckForUpgradeResponseSchema, {
        upgradeId: 'upgrade-0',
        disruption: pb.UpgradeDisruption.APP_RESTART,
        packages,
    });
}

// A StartUpgrade progress event as the client reads it. The mock interceptor
// returns the object verbatim and the fold only consumes `event.case`/`value`.
type Progress = pb.UpgradeProgress;
const pkgPhase = (value: pb.PackageUpgradePhase): Progress => ({ event: { case: 'packagePhase', value } }) as Progress;
const finished: Progress = { event: { case: 'finished', value: {} } } as Progress;

type StartUpgradeMock = ServiceMocks<typeof pb.services.UpgradeService>['startUpgrade'];

function installMocks(startUpgrade: StartUpgradeMock): void {
    mocks.clear();
    store.setHardwareCapabilities(deckCapabilities());
    registerMocks(pb.services.UpgradeService, {
        checkForUpgrade: () => packageOffer(),
        startUpgrade,
    });
    // Reconcile reads the server instance id: first read = baseline, later reads =
    // `polledInstanceId` (change it to simulate a restart).
    registerMocks(pb.services.MetadataService, {
        getServerInstance: () => {
            instanceReads += 1;
            return pb.create(pb.GetServerInstanceResponseSchema, {
                serverInstanceId: instanceReads === 1 ? baselineInstanceId : polledInstanceId,
            });
        },
        getMetadata: ({ conf }) => {
            metadataReads += 1;
            if (metadataReads > 1) {
                if (metadataFailsAfterFirstRead) {
                    throw new ConnectError('mock: metadata unavailable', Code.Unavailable);
                }
                conf({ delay: secondReadDelay });
            } else {
                conf({ delay: firstReadDelay });
            }
            const packagesVersion = (metadataReads > 1 && secondStamp) || '2026.09.18-39e9db98-26.10';
            return pb.create(pb.MetadataSchema, { version: '26.02', packagesVersion });
        },
    });
    const prague = pb.create(pb.TimezoneSchema, { id: 'Europe/Prague', label: 'Prague', offset: '+02:00' });
    registerMocks(pb.services.SystemService, {
        getTimezone: () => {
            timezoneReads += 1;
            return { timezone: prague };
        },
        getTimezoneList: () => ({ timezones: [prague] }),
    });
}

// `page: false` leaves the page but keeps this Toaster; a remounted one shows no toast.
function pageTree(hash: string, page = true, intl: IntlShape = intlFor({ tag: 'en' })) {
    return (
        <HelmetProvider>
            <RawIntlProvider value={intl}>
                <AppContext.Provider value={appContext}>
                    <MemoryRouter initialEntries={[`/${hash}`]}>
                        {page && <Settings />}
                        <Toaster />
                    </MemoryRouter>
                </AppContext.Provider>
            </RawIntlProvider>
        </HelmetProvider>
    );
}

function renderPage(hash = '#updates', intl?: IntlShape) {
    return render(pageTree(hash, true, intl));
}

const startButton = (): HTMLElement => screen.getByRole('button', { name: /Download & Upgrade/i });

afterEach(() => {
    cleanup();
    mocks.clear();
    confirmAnswer = true;
    confirmSpy.mockClear();
    rstest.restoreAllMocks();
    rstest.useRealTimers();
    store.setHardwareCapabilities(null);
    window.history.replaceState(null, '', window.location.pathname);
    baselineInstanceId = 'instance-pre';
    polledInstanceId = 'instance-pre';
    instanceReads = 0;
    metadataReads = 0;
    timezoneReads = 0;
    metadataFailsAfterFirstRead = false;
    secondStamp = null;
    secondReadDelay = 0;
    firstReadDelay = 0;
    Object.defineProperty(window, 'location', { configurable: true, value: REAL_LOCATION });
});

describe('Settings upgrade stream terminal classification (BDK-559)', () => {
    // `ACTIVATING` is emitted before the fallible activation,
    // so a stream error after it must surface as a failure
    // — not be masked as a reboot.
    test('a stream error after ACTIVATING surfaces as a failure, not "restarting"', async () => {
        rstest.useFakeTimers();
        installMocks(() =>
            (async function* () {
                yield pkgPhase(pb.PackageUpgradePhase.REALIZING);
                yield pkgPhase(pb.PackageUpgradePhase.VERIFYING);
                yield pkgPhase(pb.PackageUpgradePhase.BUILDING);
                yield pkgPhase(pb.PackageUpgradePhase.ACTIVATING);
                throw new ConnectError('mock: activation failed', Code.Internal);
            })(),
        );

        renderPage();
        await advance(300); // debounced mount (150ms) + initial fetches
        fireEvent.click(startButton());
        await advance(1_000);
        await advance(300); // the failure re-checks for the offer once React commits it

        // Never entered the restart/reload overlay...
        expect(screen.queryByText(/restarting/i)).toBeNull();
        // ...the failure surfaced...
        expect(screen.getByText(/mock: activation failed/)).toBeTruthy();
        // ...and the offer is interactive again, not stuck behind a blocking overlay.
        expect(startButton()).toBeTruthy();
    });

    // A package `finished` with no server cycle settles in place:
    // the instance id never changes, so reconcile runs its window
    // out and toasts, never showing the overlay.
    test('a package "finished" with no restart settles with a toast', async () => {
        rstest.useFakeTimers();
        installMocks(() =>
            (async function* () {
                yield pkgPhase(pb.PackageUpgradePhase.REALIZING);
                yield pkgPhase(pb.PackageUpgradePhase.VERIFYING);
                yield pkgPhase(pb.PackageUpgradePhase.BUILDING);
                yield pkgPhase(pb.PackageUpgradePhase.ACTIVATING);
                yield finished;
            })(),
        );

        renderPage();
        await advance(300); // debounced mount (150ms) + initial fetches
        fireEvent.click(startButton());

        // After `finished` the stepper shows the animated "finishing up" row
        // while the reconcile runs — never the restart overlay.
        //
        // The stepper renders twice: inline facts + the blocking overlay, hence getAllByText.
        await advance(2_000);
        expect(screen.getAllByText('Finishing up…').length).toBeGreaterThan(0);
        expect(screen.queryByText(/restarting/i)).toBeNull();

        // A stable instance id settles to the toast once the window elapses.
        await advance(11_000);
        expect(screen.getByText('Packages updated')).toBeTruthy();
        expect(screen.queryByText(/restarting/i)).toBeNull();

        // The installed stamp changed on disk when the generation activated;
        // without a re-fetch the page would keep showing the old one.
        // The timezone is not re-read: that would discard an unsaved edit.
        expect(metadataReads).toBeGreaterThanOrEqual(2);
        expect(timezoneReads).toBe(1);
    });

    // Activating the generation changed the stamp on disk, not the firmware.
    test('a failed metadata re-read after a package upgrade drops the stale stamp only', async () => {
        rstest.useFakeTimers();
        metadataFailsAfterFirstRead = true;
        installMocks(() =>
            (async function* () {
                yield pkgPhase(pb.PackageUpgradePhase.ACTIVATING);
                yield finished;
            })(),
        );

        renderPage();
        await advance(300);
        expect(screen.getByText('2026.09.18-39e9db98-26.10')).toBeTruthy();
        fireEvent.click(startButton());

        await advance(13_000);
        expect(screen.getByText('Packages updated')).toBeTruthy();
        expect(screen.queryByText('2026.09.18-39e9db98-26.10')).toBeNull();
        expect(screen.getByText('mock: metadata unavailable')).toBeTruthy();
        const row = (label: string) => screen.getByText(label).closest('tr') as HTMLTableRowElement;
        expect(row('Your system version:').textContent).toContain('26.02');
    });

    test('a package upgrade shows no installed stamp until the re-read returns the new one', async () => {
        rstest.useFakeTimers();
        secondStamp = '2026.10.19-0abc1234-26.11';
        secondReadDelay = 5000;
        installMocks(() =>
            (async function* () {
                yield pkgPhase(pb.PackageUpgradePhase.ACTIVATING);
                yield finished;
            })(),
        );

        renderPage();
        await advance(300);
        expect(screen.getByText('2026.09.18-39e9db98-26.10')).toBeTruthy();
        fireEvent.click(startButton());

        await advance(13_000);
        expect(screen.getByText('Packages updated')).toBeTruthy();
        expect(screen.queryByText('2026.09.18-39e9db98-26.10')).toBeNull();
        expect(screen.queryByText('2026.10.19-0abc1234-26.11')).toBeNull();

        await advance(5000);
        expect(screen.getByText('2026.10.19-0abc1234-26.11')).toBeTruthy();
    });

    test('a system info read that answers after a metadata re-read keeps the re-read stamp', async () => {
        rstest.useFakeTimers();
        firstReadDelay = 20_000;
        secondStamp = '2026.10.19-0abc1234-26.11';
        installMocks(() =>
            (async function* () {
                yield pkgPhase(pb.PackageUpgradePhase.ACTIVATING);
                yield finished;
            })(),
        );

        renderPage();
        await advance(300);
        fireEvent.click(startButton());
        await advance(13_000);
        expect(screen.getByText('2026.10.19-0abc1234-26.11')).toBeTruthy();

        await advance(10_000);
        expect(screen.getByText('2026.10.19-0abc1234-26.11')).toBeTruthy();
    });

    // The offer's stamp is the latest packages value, never the firmware's.
    test('shows the system and packages versions with their latest values', async () => {
        rstest.useFakeTimers();
        installMocks(() => (async function* () {})());

        renderPage();
        await advance(300);

        const row = (label: string) => screen.getByText(label).closest('tr') as HTMLTableRowElement;
        expect(row('Your system version:').textContent).toContain('26.02');
        expect(row('Latest system version:').textContent).toContain('26.02');
        expect(row('Your packages version:').textContent).toContain('2026.09.18-39e9db98-26.10');
        expect(row('Latest packages version:').textContent).toContain('2026.07.04-424f9a7f-26.07');
    });

    // The two pairs read alike; the stylesheet separates the row groups.
    test('groups the packages rows apart from the system rows', async () => {
        rstest.useFakeTimers();
        installMocks(() => (async function* () {})());

        renderPage();
        await advance(300);

        const group = (label: string) => screen.getByText(label).closest('tbody');
        expect(group('Your packages version:')).toBe(group('Latest packages version:'));
        expect(group('Your packages version:')).not.toBe(group('Latest system version:'));
    });

    // Showing the installed stamp as the latest would pass a stale value
    // off as the version of an offer that carries none.
    test('an offer without a stamp shows N/A as the latest packages version', async () => {
        rstest.useFakeTimers();
        installMocks(() => (async function* () {})());
        registerMocks(pb.services.UpgradeService, {
            checkForUpgrade: () => packageOffer(null),
        });

        renderPage();
        await advance(300);

        const row = (label: string) => screen.getByText(label).closest('tr') as HTMLTableRowElement;
        expect(row('Your packages version:').textContent).toContain('2026.09.18-39e9db98-26.10');
        expect(row('Latest packages version:').textContent).toContain('N/A');
    });

    test("words a missing packages version in the page's language", async () => {
        rstest.useFakeTimers();
        installMocks(() => (async function* () {})());
        registerMocks(pb.services.UpgradeService, {
            checkForUpgrade: () => packageOffer(null),
        });

        renderPage('#updates', pseudoIntl);
        await advance(300);

        expect(screen.getByText('[Ƞ/Ȧ]')).toBeTruthy();
    });

    // Two N/A rows would read as a fault rather than an absence.
    test('hides the packages rows when no stamp is installed or offered', async () => {
        rstest.useFakeTimers();
        installMocks(() => (async function* () {})());
        registerMocks(pb.services.MetadataService, {
            getMetadata: () => pb.create(pb.MetadataSchema, { version: '26.02' }),
        });
        registerMocks(pb.services.UpgradeService, {
            checkForUpgrade: () => pb.create(pb.CheckForUpgradeResponseSchema, {}),
        });

        renderPage();
        await advance(300);

        const row = (label: string) => screen.getByText(label).closest('tr') as HTMLTableRowElement;
        expect(row('Your system version:').textContent).toContain('26.02');
        expect(screen.queryByText('Your packages version:')).toBeNull();
        expect(screen.queryByText('Latest packages version:')).toBeNull();
    });

    // The upgrade that brings the first stamp is when the user wants to see it.
    test('shows an offered stamp beside N/A on an unstamped device', async () => {
        rstest.useFakeTimers();
        installMocks(() => (async function* () {})());
        registerMocks(pb.services.MetadataService, {
            getMetadata: () => pb.create(pb.MetadataSchema, { version: '26.02' }),
        });

        renderPage();
        await advance(300);

        const row = (label: string) => screen.getByText(label).closest('tr') as HTMLTableRowElement;
        expect(row('Your packages version:').textContent).toContain('N/A');
        expect(row('Latest packages version:').textContent).toContain('2026.07.04-424f9a7f-26.07');
    });

    // A package `finished` followed by a server cycle: the instance id changes,
    // so the reconcile reloads the app instead of settling.
    test('a package "finished" that cycles the server reloads', async () => {
        rstest.useFakeTimers();
        polledInstanceId = 'instance-post'; // later reads differ from the baseline
        const reload = stubReload();
        installMocks(() =>
            (async function* () {
                yield pkgPhase(pb.PackageUpgradePhase.ACTIVATING);
                yield finished;
            })(),
        );

        renderPage();
        await advance(300);
        fireEvent.click(startButton());

        // The first poll after `finished` sees the changed id and reloads — no toast.
        await advance(2_000);

        expect(reload).toHaveBeenCalledTimes(1);
        expect(screen.queryByText('Packages updated')).toBeNull();
    });

    // The upgrade's hold on the unload guard is its own: leaving Settings
    // mid-wait must release it, as no other page can.
    test('leaving the page while it waits for a restart stops guarding the unload', async () => {
        rstest.useFakeTimers();
        const leaveIsQuestioned = (): boolean => !window.dispatchEvent(new Event('beforeunload', { cancelable: true }));
        installMocks(() =>
            (async function* () {
                yield pkgPhase(pb.PackageUpgradePhase.ACTIVATING);
                yield finished;
            })(),
        );

        const { rerender } = renderPage();
        await advance(300);
        fireEvent.click(startButton());
        await advance(2_000);
        expect(leaveIsQuestioned()).toBe(true);

        rerender(pageTree('#updates', false));
        await advance(1_000);
        expect(leaveIsQuestioned()).toBe(false);
    });

    // Declining the pre-commit confirmation must not start the run.
    // Asserted on the RPC spy after the confirmation has resolved
    // — the UI-only checks are all true from the initial state,
    // so they would pass before a buggy "ignore the decline"
    // path ever reached `startUpgrade`.
    test('a declined confirmation does not start the upgrade', async () => {
        rstest.useFakeTimers();
        confirmAnswer = false;
        const startUpgrade = rstest.fn(() =>
            (async function* () {
                yield finished;
            })(),
        );
        installMocks(startUpgrade);

        renderPage();
        await advance(300); // debounced mount (150ms) + initial fetches
        fireEvent.click(startButton());

        // The confirmation is asked and answered "no"; advancing drains that branch,
        // so a path that ignored the answer would already have launched the run.
        await advance(1_000);
        expect(confirmSpy).toHaveBeenCalledTimes(1);

        expect(startUpgrade).not.toHaveBeenCalled();
        // ...and nothing surfaced: no progress overlay, no toast, offer still interactive.
        expect(screen.queryByText('Upgrading the system')).toBeNull();
        expect(screen.queryByText('Packages updated')).toBeNull();
        expect(startButton()).toBeTruthy();
    });

    // The re-entry guard drops a rapid second click, so a double click asks the
    // confirmation and launches the run exactly once — not twice, where the second run
    // would abort the first via `replace()`.
    test('a double click confirms and starts the upgrade only once', async () => {
        rstest.useFakeTimers();
        const startUpgrade = rstest.fn(() =>
            (async function* () {
                yield finished;
            })(),
        );
        installMocks(startUpgrade);

        renderPage();
        await advance(300); // debounced mount (150ms) + initial fetches
        fireEvent.click(startButton());
        fireEvent.click(startButton());
        await advance(1_000);

        expect(startUpgrade).toHaveBeenCalledTimes(1);
        expect(confirmSpy).toHaveBeenCalledTimes(1);
    });
});

describe('Settings upgrade check failures', () => {
    beforeEach(() => {
        rstest.useFakeTimers();
    });

    function checkFailsWith(error: ConnectError): void {
        installMocks(() => (async function* () {})());
        registerMocks(pb.services.UpgradeService, {
            checkForUpgrade: () => {
                throw error;
            },
        });
    }

    test('a check that loses the device reports it in the page’s words', async () => {
        checkFailsWith(proto.lostConnection());
        const showError = rstest.spyOn(toast, 'error').mockReturnValue('toast');
        renderPage();
        await advance(300);

        expect(screen.getByText('Failed to check for upgrade!'), 'the upgrade panel').toBeTruthy();
        expect(showError).not.toHaveBeenCalledWith('Failed to check for upgrade!');
        expect(screen.queryByText(/Failed to fetch/)).toBeNull();
    });

    test('a check the device answers as unavailable keeps its words', async () => {
        checkFailsWith(new ConnectError('The upgrade server cannot be reached.', Code.Unavailable));
        renderPage();
        await advance(300);

        expect(screen.getByText('The upgrade server cannot be reached.')).toBeTruthy();
    });
});

const packageChange = (name: string, versionFrom?: string, versionTo?: string): pb.PackageChange =>
    pb.create(pb.PackageChangeSchema, { name, versionFrom, versionTo });
// A core change rebuilds the packages built against it; they keep their version.
const rebuilt = (name: string): pb.PackageChange => packageChange(name, '0.1.0', '0.1.0');

function offerOf(changes: pb.PackageChange[], firmware?: pb.FirmwareUpgrade): pb.CheckForUpgradeResponse {
    return pb.create(pb.CheckForUpgradeResponseSchema, {
        upgradeId: 'upgrade-0',
        disruption: pb.UpgradeDisruption.APP_RESTART,
        firmware,
        packages: pb.create(pb.PackageUpgradePlanSchema, { changes }),
    });
}

describe('Settings upgrade package changes (BDK-1091)', () => {
    test('lists and counts only the packages whose version moves', async () => {
        rstest.useFakeTimers();
        installMocks(() => (async function* () {})());
        registerMocks(pb.services.UpgradeService, {
            checkForUpgrade: () =>
                offerOf([
                    rebuilt('widget-clock'),
                    packageChange('widget-ticker', '0.1.0', '0.2.0'),
                    packageChange('widget-weather', undefined, '0.1.0'),
                    packageChange('widget-metronome', '0.1.0'),
                ]),
        });

        renderPage();
        await advance(300);

        expect(screen.getByText('3 package updates available')).toBeTruthy();
        expect(screen.queryByText('widget-clock')).toBeNull();
        expect(screen.getByText('widget-ticker')).toBeTruthy();
        expect(screen.getByText('widget-weather')).toBeTruthy();
        expect(screen.getByText('widget-metronome')).toBeTruthy();
    });

    // The rebuilds still install, so the notice stays:
    // without it "Download & Upgrade" would sit there with nothing announced to press for.
    test('an offer of rebuilds alone is announced without a count or a list, and starts', async () => {
        rstest.useFakeTimers();
        const startUpgrade = rstest.fn(() =>
            (async function* () {
                yield finished;
            })(),
        );
        installMocks(startUpgrade);
        registerMocks(pb.services.UpgradeService, {
            checkForUpgrade: () => offerOf([rebuilt('core'), rebuilt('widget-clock')]),
        });

        renderPage();
        await advance(300);

        expect(screen.getByText('Package update available')).toBeTruthy();
        expect(screen.queryByText(/\d+ package updates? available/)).toBeNull();
        expect(screen.queryByText('core')).toBeNull();
        expect(screen.queryByText('widget-clock')).toBeNull();

        fireEvent.click(startButton());
        await advance(1_000);
        expect(startUpgrade).toHaveBeenCalledTimes(1);
    });

    test('a firmware offer with rebuilds alone announces both updates', async () => {
        rstest.useFakeTimers();
        installMocks(() => (async function* () {})());
        registerMocks(pb.services.UpgradeService, {
            checkForUpgrade: () =>
                offerOf([rebuilt('core')], pb.create(pb.FirmwareUpgradeSchema, { version: '26.11' })),
        });

        renderPage();
        await advance(300);

        expect(screen.getByText('New firmware version available')).toBeTruthy();
        expect(screen.getByText('Package update available')).toBeTruthy();
        expect(screen.queryByText(/\d+ package updates? available/)).toBeNull();
        expect(screen.queryByText('core')).toBeNull();
    });
});

// The tab strip marks the active tab only through a CSS-module class,
// which jsdom renders empty, so an open General tab is told by its first field set instead.
const TAB_LABELS = ['General', 'Display', 'Sound & Light', 'Security', 'Upgrades'];
const tabLabels = (): string[] =>
    screen
        .getAllByRole('button')
        .map(x => x.textContent ?? '')
        .filter(x => TAB_LABELS.includes(x));
const generalTabOpen = (): boolean => screen.queryByText('Time & Date') !== null;

describe('Settings tabs on a boser-managed device (BOS-3948)', () => {
    test('a standalone Deck shows every tab and follows the hash', async () => {
        rstest.useFakeTimers();
        store.setHardwareCapabilities(deckCapabilities({ boserManaged: false }));

        renderPage('#updates');
        await advance(300);

        expect(tabLabels()).toEqual(TAB_LABELS);
        expect(generalTabOpen()).toBe(false);
        expect(window.location.hash).toBe('#updates');
    });

    test('a managed device hides Security and Upgrades and falls back to General', async () => {
        rstest.useFakeTimers();
        store.setHardwareCapabilities(deckCapabilities({ boserManaged: true }));

        renderPage('#updates');
        await advance(300);

        expect(tabLabels()).toEqual(['General', 'Display', 'Sound & Light']);
        expect(generalTabOpen()).toBe(true);
        expect(window.location.hash).toBe('#general');
        expect(screen.queryByRole('heading', { name: 'System Actions' })).toBeNull();
        expect(screen.queryByText('Braiins OS Interface')).toBeNull();
    });
});

function installSoundLightMocks() {
    const getSoundVolumeSettings = rstest.fn(() =>
        pb.create(pb.SoundVolumeSettingsResponseSchema, {
            volume: { value: 40, min: 0, max: 100, step: 1 },
            volumeNightmode: { value: 20, min: 0, max: 100, step: 1 },
        }),
    );
    const getBootSoundSettings = rstest.fn(() =>
        pb.create(pb.BootSoundSettingsResponseSchema, { bootSoundEnabled: true }),
    );
    const getLedSettings = rstest.fn(() =>
        pb.create(pb.LedSettingsResponseSchema, { ledEnabled: true, ledEnabledNightmode: false }),
    );
    registerMocks(pb.services.ConfigurationService, { getSoundVolumeSettings, getBootSoundSettings, getLedSettings });
    return { getSoundVolumeSettings, getBootSoundSettings, getLedSettings };
}
const soundControlsShown = (): boolean => screen.queryByText('Sound Volume') !== null;
const ledControlsShown = (): boolean => screen.queryByText('Enable LED Notifications') !== null;

describe('Settings Sound & Light gating (BDK-794)', () => {
    test('a Deck shows the sound and LED controls and loads both', async () => {
        rstest.useFakeTimers();
        store.setHardwareCapabilities(deckCapabilities({ soundSupported: true, ledSupported: true }));
        const rpc = installSoundLightMocks();

        renderPage('#sound-and-light');
        await advance(300);

        expect(soundControlsShown()).toBe(true);
        expect(ledControlsShown()).toBe(true);
        expect(rpc.getSoundVolumeSettings).toHaveBeenCalledTimes(1);
        expect(rpc.getBootSoundSettings).toHaveBeenCalledTimes(1);
        expect(rpc.getLedSettings).toHaveBeenCalledTimes(1);
    });

    test('sound only hides the LED controls and never asks for LED settings', async () => {
        rstest.useFakeTimers();
        store.setHardwareCapabilities(deckCapabilities({ soundSupported: true, ledSupported: false }));
        const rpc = installSoundLightMocks();

        renderPage('#sound-and-light');
        await advance(300);

        expect(tabLabels()).toContain('Sound & Light');
        expect(soundControlsShown()).toBe(true);
        expect(ledControlsShown()).toBe(false);
        expect(rpc.getLedSettings).not.toHaveBeenCalled();
    });

    test('LED only hides the sound controls and never asks for sound settings', async () => {
        rstest.useFakeTimers();
        store.setHardwareCapabilities(deckCapabilities({ soundSupported: false, ledSupported: true }));
        const rpc = installSoundLightMocks();

        renderPage('#sound-and-light');
        await advance(300);

        expect(tabLabels()).toContain('Sound & Light');
        expect(soundControlsShown()).toBe(false);
        expect(ledControlsShown()).toBe(true);
        expect(rpc.getSoundVolumeSettings).not.toHaveBeenCalled();
        expect(rpc.getBootSoundSettings).not.toHaveBeenCalled();
    });

    test('neither output drops the tab, falls back to General and asks for nothing', async () => {
        rstest.useFakeTimers();
        store.setHardwareCapabilities(deckCapabilities({ soundSupported: false, ledSupported: false }));
        const rpc = installSoundLightMocks();

        renderPage('#sound-and-light');
        await advance(300);

        expect(tabLabels()).toEqual(['General', 'Display', 'Security', 'Upgrades']);
        expect(generalTabOpen()).toBe(true);
        expect(window.location.hash).toBe('#general');
        expect(rpc.getSoundVolumeSettings).not.toHaveBeenCalled();
        expect(rpc.getBootSoundSettings).not.toHaveBeenCalled();
        expect(rpc.getLedSettings).not.toHaveBeenCalled();
    });
});

function installAutoUpgradeMocks(init: { enabled: boolean } | 'unavailable', setFails = false) {
    let enabled = init === 'unavailable' ? false : init.enabled;
    const setAutoUpgrade = rstest.fn(({ req }: { req: pb.SetAutoUpgradeRequest }) => {
        if (setFails) throw new ConnectError('mock: config not saved', Code.Internal);
        enabled = req.enabled;
        return {};
    });
    store.setHardwareCapabilities(deckCapabilities({ boserManaged: false }));
    registerMocks(pb.services.UpgradeService, {
        checkForUpgrade: () => pb.create(pb.CheckForUpgradeResponseSchema, {}),
        getAutoUpgrade: () => {
            if (init === 'unavailable') throw new ConnectError('mock: unreachable', Code.Unavailable);
            return pb.create(pb.GetAutoUpgradeResponseSchema, { enabled });
        },
        setAutoUpgrade,
    });
    return { setAutoUpgrade };
}
const autoUpgradeSwitch = (): HTMLButtonElement => screen.getByRole('switch');

// Users must not opt out of automatic updates,
// but a device a developer opted out must be recoverable from the UI.
describe('Settings automatic updates (BDK-926)', () => {
    test('automatic updates that are on cannot be switched off', async () => {
        rstest.useFakeTimers();
        installAutoUpgradeMocks({ enabled: true });

        renderPage('#updates');
        await advance(300);

        expect(autoUpgradeSwitch().getAttribute('aria-checked')).toBe('true');
        expect(autoUpgradeSwitch().disabled).toBe(true);
    });

    test('automatic updates that are off can be switched back on', async () => {
        rstest.useFakeTimers();
        const rpc = installAutoUpgradeMocks({ enabled: false });

        renderPage('#updates');
        await advance(300);
        expect(autoUpgradeSwitch().getAttribute('aria-checked')).toBe('false');
        expect(autoUpgradeSwitch().disabled).toBe(false);

        fireEvent.click(autoUpgradeSwitch());
        await advance(0);

        expect(rpc.setAutoUpgrade).toHaveBeenCalledTimes(1);
        expect(rpc.setAutoUpgrade.mock.calls[0]?.[0].req.enabled).toBe(true);
        expect(autoUpgradeSwitch().getAttribute('aria-checked')).toBe('true');
        expect(autoUpgradeSwitch().disabled).toBe(true);
    });

    test('a failed enable shows the device state again', async () => {
        rstest.useFakeTimers();
        installAutoUpgradeMocks({ enabled: false }, true);

        renderPage('#updates');
        await advance(300);
        fireEvent.click(autoUpgradeSwitch());
        await advance(0);

        expect(screen.getByText(/mock: config not saved/)).toBeTruthy();
        expect(autoUpgradeSwitch().getAttribute('aria-checked')).toBe('false');
        expect(autoUpgradeSwitch().disabled).toBe(false);
    });

    test('a failed enable that cannot reread the state does not claim it is on', async () => {
        rstest.useFakeTimers();
        store.setHardwareCapabilities(deckCapabilities({ boserManaged: false }));
        let reads = 0;
        registerMocks(pb.services.UpgradeService, {
            checkForUpgrade: () => pb.create(pb.CheckForUpgradeResponseSchema, {}),
            getAutoUpgrade: () => {
                reads += 1;
                if (reads > 1) throw new ConnectError('mock: unreachable', Code.Unavailable);
                return pb.create(pb.GetAutoUpgradeResponseSchema, { enabled: false });
            },
            setAutoUpgrade: () => {
                throw new ConnectError('mock: config not saved', Code.Internal);
            },
        });

        renderPage('#updates');
        await advance(300);
        fireEvent.click(autoUpgradeSwitch());
        await advance(0);

        expect(screen.queryByRole('switch')).toBeNull();
    });

    test('an unknown state shows no switch rather than a false Off', async () => {
        rstest.useFakeTimers();
        installAutoUpgradeMocks('unavailable');

        renderPage('#updates');
        await advance(300);

        expect(screen.queryByRole('switch')).toBeNull();
    });

    test('a state still loading shows no switch rather than a false Off', async () => {
        rstest.useFakeTimers();
        store.setHardwareCapabilities(deckCapabilities({ boserManaged: false }));
        registerMocks(pb.services.UpgradeService, {
            checkForUpgrade: () => pb.create(pb.CheckForUpgradeResponseSchema, {}),
            getAutoUpgrade: ({ conf }) => {
                conf({ delay: 60_000 });
                return pb.create(pb.GetAutoUpgradeResponseSchema, { enabled: false });
            },
        });

        renderPage('#updates');
        await advance(300);

        expect(screen.queryByRole('switch')).toBeNull();
    });

    test('leaving the page cancels an enable in flight, toast included', async () => {
        rstest.useFakeTimers();
        store.setHardwareCapabilities(deckCapabilities({ boserManaged: false }));
        registerMocks(pb.services.UpgradeService, {
            checkForUpgrade: () => pb.create(pb.CheckForUpgradeResponseSchema, {}),
            getAutoUpgrade: () => pb.create(pb.GetAutoUpgradeResponseSchema, { enabled: false }),
            setAutoUpgrade: ({ conf }) => {
                conf({ delay: 1000 });
                return {};
            },
        });

        const { rerender } = renderPage('#updates');
        await advance(300);
        fireEvent.click(autoUpgradeSwitch());
        await advance(0);
        rerender(pageTree('#updates', false));
        await advance(2000);

        expect(screen.queryByText(/Automatic updates enabled/)).toBeNull();
    });
});

describe('Settings formatting preferences', () => {
    afterEach(() => {
        rstest.restoreAllMocks();
    });

    const current = pb.create(pb.GeneralSettingsDataResponseSchema, {
        timeFormat: pb.TimeFormat.TIME_FORMAT_24_HOUR,
        dateFormat: pb.DateFormat.DD_MM_YYYY_DOT,
        numberFormat: pb.NumberFormat.SPACE_GROUP_COMMA_DECIMAL,
        firstDayOfWeek: pb.Weekday.MONDAY,
        language: 'en-US',
    });

    async function pick(open: null | string, option: string): Promise<void> {
        renderPage('#general');
        await advance(300);
        if (open) {
            fireEvent.click(screen.getByText(open));
            await advance(0);
        }
        fireEvent.click(screen.getByText(option));
        await advance(300);
    }

    test.each([
        ['time', 'setTimeFormat', null, '12-hour', { timeFormat: pb.TimeFormat.TIME_FORMAT_12_HOUR }],
        ['date', 'setDateFormat', 'DD.MM.YYYY', 'M/D/YYYY', { dateFormat: pb.DateFormat.M_D_YYYY_SLASH }],
        [
            'Follow date',
            'setDateFormat',
            'DD.MM.YYYY',
            'Follow the language',
            { dateFormat: pb.DateFormat.FOLLOW_LANGUAGE },
        ],
        [
            'number',
            'setNumberFormat',
            '1 234 567,89',
            '1,234,567.89',
            { numberFormat: pb.NumberFormat.COMMA_GROUP_DOT_DECIMAL },
        ],
        [
            'Follow number',
            'setNumberFormat',
            '1 234 567,89',
            'Follow the language',
            { numberFormat: pb.NumberFormat.FOLLOW_LANGUAGE },
        ],
        ['first day', 'setFirstDayOfWeek', 'Monday', 'Sunday', { firstDayOfWeek: pb.Weekday.SUNDAY }],
    ] as const)('a %s preference is read once again after its save', async (_case, setter, open, option, saved) => {
        rstest.useFakeTimers();
        Object.assign(window, { SYSTEM: { ...deckSystemWire(), i18n: true } });
        store.boot();
        Reflect.deleteProperty(window, 'SYSTEM');
        const order: string[] = [];
        let held = current;
        let sent: unknown = null;
        registerMocks(pb.services.ConfigurationService, {
            getGeneralSettingsData: () => {
                order.push('read');
                return held;
            },
            [setter]: ({ req }: { req: unknown }) => {
                order.push('save');
                sent = req;
                held = pb.create(pb.GeneralSettingsDataResponseSchema, { ...current, ...saved });
                return {};
            },
        });

        await pick(open, option);

        expect(sent).toMatchObject(saved);
        expect(order.slice(order.indexOf('save'))).toEqual(['save', 'read']);
        expect(store.formats).toEqual({
            date: held.dateFormat,
            time: held.timeFormat,
            number: held.numberFormat,
            firstDay: held.firstDayOfWeek,
            language: held.language,
        });
    });

    test('a read that fails after the page is left raises no toast on the next page', async () => {
        rstest.useFakeTimers();
        Object.assign(window, { SYSTEM: deckSystemWire() });
        store.boot();
        Reflect.deleteProperty(window, 'SYSTEM');
        rstest.spyOn(console, 'warn').mockImplementation(() => {});
        const read = rstest
            .spyOn(pb.rpc.config, 'getGeneralSettingsData')
            .mockImplementation(
                () =>
                    new Promise((_, reject) =>
                        setTimeout(() => reject(new ConnectError('unreachable', Code.Unavailable)), 1_000),
                    ),
            );
        const view = render(pageTree('#general'));
        // Past the page's debounced mount,
        // so the read is on its way when the page is left.
        await advance(300);
        expect(read, 'the page has started its read').toHaveBeenCalled();

        view.rerender(pageTree('#general', false));
        await advance(2_000);

        expect(screen.queryByText(/unreachable/)).toBeNull();
    });

    test('a page left before it starts loading reads nothing', async () => {
        rstest.useFakeTimers();
        Object.assign(window, { SYSTEM: deckSystemWire() });
        store.boot();
        Reflect.deleteProperty(window, 'SYSTEM');
        const read = rstest.spyOn(pb.rpc.config, 'getGeneralSettingsData').mockResolvedValue(current);
        const view = render(pageTree('#general'));
        await advance(50);

        view.rerender(pageTree('#general', false));
        await advance(1_000);

        expect(read).not.toHaveBeenCalled();
    });

    test('two saves whose reads back both fail report the failure once', async () => {
        rstest.useFakeTimers();
        Object.assign(window, { SYSTEM: deckSystemWire() });
        store.boot();
        Reflect.deleteProperty(window, 'SYSTEM');
        let reads = 0;
        rstest.spyOn(pb.rpc.config, 'getGeneralSettingsData').mockImplementation((_req, opts) => {
            reads += 1;
            if (reads === 1) return Promise.resolve(current);
            return new Promise((_, reject) => {
                const timer = setTimeout(() => reject(new ConnectError('unreachable', Code.Unavailable)), 500);
                opts?.signal?.addEventListener('abort', () => {
                    clearTimeout(timer);
                    reject(opts.signal?.reason);
                });
            });
        });
        registerMocks(pb.services.ConfigurationService, {
            setDateFormat: () => ({}),
            setNumberFormat: () => ({}),
        });
        renderPage('#general');
        await advance(300);

        // The second save's read back overtakes the first's while it is still on its way.
        fireEvent.click(screen.getByText('DD.MM.YYYY'));
        await advance(0);
        fireEvent.click(screen.getByText('M/D/YYYY'));
        await advance(100);
        fireEvent.click(screen.getByText('1 234 567,89'));
        await advance(0);
        fireEvent.click(screen.getByText('1,234,567.89'));
        await advance(2_000);

        expect(reads, 'each save read the settings back').toBe(3);
        expect(screen.getAllByText(/unreachable/)).toHaveLength(1);
    });

    test('leaving the page while a save is read back still updates the formats, as the store owns the read', async () => {
        rstest.useFakeTimers();
        Object.assign(window, { SYSTEM: deckSystemWire() });
        store.boot();
        Reflect.deleteProperty(window, 'SYSTEM');
        let held = current;
        registerMocks(pb.services.ConfigurationService, {
            getGeneralSettingsData: ({ conf }) => {
                // Only the read after the save is slow,
                // so the page can be left while it is on its way.
                if (held !== current) conf({ delay: 1_000 });
                return held;
            },
            setDateFormat: () => {
                held = pb.create(pb.GeneralSettingsDataResponseSchema, {
                    ...current,
                    dateFormat: pb.DateFormat.M_D_YYYY_SLASH,
                });
                return {};
            },
        });
        const page = renderPage('#general');
        await advance(300);
        fireEvent.click(screen.getByText('DD.MM.YYYY'));
        await advance(0);
        fireEvent.click(screen.getByText('M/D/YYYY'));
        await advance(100);

        page.unmount();
        await advance(2_000);

        expect(store.formats.date).toBe(pb.DateFormat.M_D_YYYY_SLASH);
    });

    test('a save that fails still reads what the device holds into the formats', async () => {
        rstest.useFakeTimers();
        Object.assign(window, { SYSTEM: deckSystemWire() });
        store.boot();
        Reflect.deleteProperty(window, 'SYSTEM');
        let held = current;
        registerMocks(pb.services.ConfigurationService, {
            getGeneralSettingsData: () => held,
            setDateFormat: () => {
                // The device took it, but the answer was lost on the way back.
                held = pb.create(pb.GeneralSettingsDataResponseSchema, {
                    ...current,
                    dateFormat: pb.DateFormat.M_D_YYYY_SLASH,
                });
                throw new ConnectError('the link dropped', Code.Unavailable);
            },
        });

        await pick('DD.MM.YYYY', 'M/D/YYYY');

        expect(store.formats.date).toBe(pb.DateFormat.M_D_YYYY_SLASH);
    });
});

describe('Settings language picker', () => {
    afterEach(() => {
        rstest.restoreAllMocks();
        Object.assign(window, { SYSTEM: deckSystemWire() });
        store.boot();
        Reflect.deleteProperty(window, 'SYSTEM');
    });

    test('a language the device saved but the page could not load asks for a reload', async () => {
        rstest.useFakeTimers();
        Object.assign(window, { SYSTEM: { ...deckSystemWire(), i18n: true } });
        store.boot();
        registerMocks(pb.services.ConfigurationService, {
            getGeneralSettingsData: () => pb.create(pb.GeneralSettingsDataResponseSchema, { language: 'en-GB' }),
            setLanguage: () => ({}),
        });
        registerMocks(pb.services.LanguageService, {
            listLanguages: () => ({
                languages: [
                    pb.create(pb.LanguageInfoSchema, { tag: 'en-GB', nativeName: 'English (UK)' }),
                    pb.create(pb.LanguageInfoSchema, { tag: 'cs', nativeName: 'Čeština' }),
                ],
            }),
            getWebCatalog: () => {
                throw new ConnectError('mock: catalog unavailable', Code.Unavailable);
            },
        });
        rstest.spyOn(console, 'warn').mockImplementation(() => {});

        renderPage('#general');
        await advance(300);
        fireEvent.click(screen.getByText('English (UK)'));
        await advance(0);
        fireEvent.click(screen.getByText('Čeština'));
        await advance(300);

        expect(screen.queryByText('Language saved; reload the page to see it')).not.toBeNull();
        expect(screen.queryByText('Language changed')).toBeNull();
    });

    test('a language saved here is read into the formats without a reload', async () => {
        rstest.useFakeTimers();
        Object.assign(window, { SYSTEM: { ...deckSystemWire(), i18n: true } });
        store.boot();
        let language = 'en-GB';
        registerMocks(pb.services.ConfigurationService, {
            getGeneralSettingsData: () => pb.create(pb.GeneralSettingsDataResponseSchema, { language }),
            setLanguage: ({ req }) => {
                language = req.language;
                return {};
            },
        });
        registerMocks(pb.services.LanguageService, {
            listLanguages: () => ({
                languages: [
                    pb.create(pb.LanguageInfoSchema, { tag: 'en-GB', nativeName: 'English (UK)' }),
                    pb.create(pb.LanguageInfoSchema, { tag: 'en-US', nativeName: 'English (US)' }),
                ],
            }),
            getWebCatalog: () => ({ messages: {} }),
        });

        renderPage('#general');
        await advance(300);
        fireEvent.click(screen.getByText('English (UK)'));
        await advance(0);
        fireEvent.click(screen.getByText('English (US)'));
        await advance(300);

        expect(store.formats.language).toBe('en-US');
    });

    // The device leaves the language out once it no longer offers the one it is set to.
    function readWithoutLanguage({ readDelay = 0, listFails = false } = {}) {
        Object.assign(window, { SYSTEM: { ...deckSystemWire(), i18n: true } });
        store.boot();
        const setLanguage = rstest.fn((): never => {
            throw new ConnectError('mock: not saved', Code.Unavailable);
        });
        registerMocks(pb.services.ConfigurationService, {
            getGeneralSettingsData: ({ conf }) => {
                conf({ delay: readDelay });
                return pb.create(pb.GeneralSettingsDataResponseSchema, {});
            },
            setLanguage,
        });
        registerMocks(pb.services.LanguageService, {
            listLanguages: () => {
                if (listFails) throw new ConnectError('mock: no list', Code.Unavailable);
                return {
                    languages: [
                        pb.create(pb.LanguageInfoSchema, { tag: 'en-GB', nativeName: 'English (UK)' }),
                        pb.create(pb.LanguageInfoSchema, { tag: 'zh', nativeName: '简体中文' }),
                    ],
                };
            },
        });
        return { setLanguage };
    }

    test('a language the device no longer offers shows as no longer available', async () => {
        rstest.useFakeTimers();
        readWithoutLanguage();

        renderPage('#general');
        await advance(300);

        expect(screen.getByText('Language no longer available')).toBeTruthy();
    });

    test('a language not read yet does not show as no longer available', async () => {
        rstest.useFakeTimers();
        readWithoutLanguage({ readDelay: 1_000 });

        renderPage('#general');
        await advance(300);
        fireEvent.click(screen.getByRole('combobox', { name: 'Language' }));
        await advance(0);

        expect(
            screen.getAllByRole('option').map(x => x.textContent),
            'the list has loaded',
        ).toEqual(['English (UK)', '简体中文']);
        expect(screen.queryByText('Language no longer available')).toBeNull();
    });

    test('a language list that failed to load does not call the language unavailable', async () => {
        rstest.useFakeTimers();
        readWithoutLanguage({ listFails: true });

        renderPage('#general');
        await advance(300);

        expect(screen.getByRole('combobox', { name: 'Language' })).toBeTruthy();
        expect(screen.queryByText('Language no longer available')).toBeNull();
    });

    test('a pick that fails to save leaves the language no longer available', async () => {
        rstest.useFakeTimers();
        const { setLanguage } = readWithoutLanguage();

        renderPage('#general');
        await advance(300);
        fireEvent.click(screen.getByRole('combobox', { name: 'Language' }));
        await advance(0);
        fireEvent.click(screen.getByText('简体中文'));
        await advance(300);

        expect(setLanguage).toHaveBeenCalled();
        expect(screen.getByText('Language no longer available')).toBeTruthy();
    });
});

describe('Settings display', () => {
    test.each([
        [0, 'Never'],
        [30, '30 secs'],
        [300, '5 min'],
    ])('a screen auto-off of %i seconds goes through the catalog', async (seconds, english) => {
        rstest.useFakeTimers();
        store.setHardwareCapabilities(deckCapabilities());
        registerMocks(pb.services.ConfigurationService, {
            getDisplaySettings: () =>
                pb.create(pb.DisplaySettingsResponseSchema, {
                    nightmodeEnabled: true,
                    nightmodeScreenOffTimeoutSecs: seconds,
                }),
        });
        renderPage('#display', pseudoIntl);
        await advance(300);

        const timeout = document.querySelector<HTMLElement>('[id$="night-screen-off-timeout"]');
        expect(timeout, 'the screen auto-off choice is rendered').not.toBeNull();
        expect(timeout?.textContent).not.toContain(english);
    });

    test('a read that loses the device reports it in the catalog wording', async () => {
        rstest.useFakeTimers();
        store.setHardwareCapabilities(deckCapabilities());
        registerMocks(pb.services.ConfigurationService, {
            getDisplaySettings: () => {
                throw proto.lostConnection();
            },
        });
        renderPage('#display');
        await advance(300);

        expect(screen.getByText('Failed to load display settings!')).toBeTruthy();
        expect(screen.queryByText(/Failed to fetch/)).toBeNull();
    });

    test.each([
        ['lost', 'drops', 0, false],
        ['still valid', 'shows', 1, true],
    ])(
        'a read the device refuses, its session %s, %s the failure toast',
        async (_session, _outcome, toasts, stillValid) => {
            rstest.useFakeTimers();
            store.setHardwareCapabilities(deckCapabilities());
            registerMocks(pb.services.ConfigurationService, {
                getDisplaySettings: () => {
                    throw new ConnectError('no session', Code.Unauthenticated);
                },
            });
            const recheckSession = rstest
                .spyOn(store, 'recheckSession')
                .mockImplementation(async () => toast.releaseErrors(stillValid));
            renderPage('#display');
            await advance(300);

            expect(recheckSession).toHaveBeenCalledTimes(1);
            expect(screen.queryAllByText('Failed to load display settings!')).toHaveLength(toasts);
        },
    );
});

describe('Settings system information', () => {
    const prague = pb.create(pb.TimezoneSchema, { id: 'Europe/Prague', label: 'Prague', offset: '+02:00' });
    const london = pb.create(pb.TimezoneSchema, { id: 'Europe/London', label: 'London', offset: '+01:00' });

    // Fails the timezone read numbered `failingRead`, and hands back a count of the reads.
    function answerTimezones(failingRead?: number): () => number {
        let reads = 0;
        registerMocks(pb.services.SystemService, {
            getTimezone: () => {
                reads += 1;
                if (reads === failingRead) throw proto.lostConnection();
                return { timezone: prague };
            },
            getTimezoneList: () => ({ timezones: [prague, london] }),
            setTimezone: () => pb.create(pb.EmptySchema),
        });
        return () => reads;
    }

    async function pick(label: RegExp): Promise<void> {
        fireEvent.click(screen.getByRole('combobox', { name: 'Timezone' }));
        await advance(0);
        fireEvent.click(screen.getByRole('option', { name: label }));
        await advance(300);
    }

    test('a re-read that succeeds clears the failure of the one before', async () => {
        rstest.useFakeTimers();
        installMocks(() => (async function* () {})());
        const reads = answerTimezones(2);
        renderPage('#general');
        await advance(300);

        await pick(/London/);
        expect(screen.getByText('Failed to load the system information!'), 'the first re-read failed').toBeTruthy();

        await pick(/Prague/);
        expect(reads()).toBe(3);
        expect(screen.queryByText('Failed to load the system information!')).toBeNull();
    });

    // Settles a packages update, whose metadata re-read follows.
    async function updatePackages(mockMore?: () => void): Promise<void> {
        installMocks(() =>
            (async function* () {
                yield pkgPhase(pb.PackageUpgradePhase.ACTIVATING);
                yield finished;
            })(),
        );
        mockMore?.();
        renderPage('#updates');
        await advance(300);
        fireEvent.click(startButton());
        await advance(13_000);
        expect(screen.getByText('Packages updated')).toBeTruthy();
    }

    async function openGeneral(): Promise<void> {
        fireEvent.click(screen.getByRole('button', { name: 'General' }));
        await advance(300);
    }

    test('a full re-read that succeeds clears a failed re-read of the installed versions', async () => {
        rstest.useFakeTimers();
        metadataFailsAfterFirstRead = true;
        await updatePackages(() => answerTimezones());
        expect(screen.getByText('mock: metadata unavailable'), 'the versions re-read failed').toBeTruthy();

        metadataFailsAfterFirstRead = false;
        await openGeneral();
        await pick(/London/);

        expect(screen.queryByText('mock: metadata unavailable')).toBeNull();
    });

    test('a full re-read that fails replaces a failed re-read of the installed versions', async () => {
        rstest.useFakeTimers();
        metadataFailsAfterFirstRead = true;
        await updatePackages(() => answerTimezones(2));
        expect(screen.getByText('mock: metadata unavailable'), 'the versions re-read failed').toBeTruthy();

        metadataFailsAfterFirstRead = false;
        await openGeneral();
        await pick(/London/);

        expect(screen.getByText('Failed to load the system information!')).toBeTruthy();
        expect(screen.queryByText('mock: metadata unavailable')).toBeNull();
    });

    test('a full re-read retires a re-read of the installed versions still on its way', async () => {
        rstest.useFakeTimers();
        let reads = 0;
        await updatePackages(() => {
            answerTimezones();
            // The re-read after the update is the second, and answers older versions only after the full read.
            registerMocks(pb.services.MetadataService, {
                getMetadata: ({ conf }) => {
                    reads += 1;
                    if (reads === 2) conf({ delay: 60_000 });
                    const packagesVersion = reads === 2 ? '2026.09.18-old' : '2026.10.19-new';
                    return pb.create(pb.MetadataSchema, { version: '26.02', packagesVersion });
                },
            });
        });

        expect(reads, 'the re-read is on its way').toBe(2);
        await openGeneral();
        await pick(/London/);
        await advance(70_000);
        fireEvent.click(screen.getByRole('button', { name: 'Upgrades' }));
        await advance(300);

        expect(reads, 'the full read asked for the metadata again').toBe(3);
        expect(screen.getByText('2026.10.19-new')).toBeTruthy();
        expect(screen.queryByText('2026.09.18-old')).toBeNull();
    });
});

describe('Settings security', () => {
    test('a failed password read is read again on retry', async () => {
        rstest.useFakeTimers();
        installMocks(() => (async function* () {})());
        registerMocks(pb.services.AuthenticationService, { isAuthenticated: () => ({ value: true }) });
        registerMocks(pb.services.SystemService, { hasPassword: () => ({ value: false }) });
        rstest.spyOn(store, 'loadFormats').mockResolvedValue();
        renderPage('#security');
        await advance(300);

        const error = screen.getByRole('alertdialog', { name: 'Failed to check whether a password is set!' });
        fireEvent.click(within(error).getByRole('button', { name: 'Retry' }));
        await advance(300);

        expect(screen.getByRole('button', { name: 'Create Password' })).toBeTruthy();
    });
});
