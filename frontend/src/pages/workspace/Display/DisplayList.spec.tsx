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
import { act, cleanup, fireEvent, render, screen, waitFor, within } from '@testing-library/react/pure';
import { Code, ConnectError } from '@connectrpc/connect';
import { MemoryRouter } from 'react-router';
import { IntlProvider } from 'react-intl';
import { HelmetProvider } from '@dr.pogodin/react-helmet';

import DisplayList from './DisplayList';
import * as pb from '@/proto';
import { store } from '@/store';
import { deckCapabilities } from './capabilities.fixture';
import { mocks, setRequestLanguage } from '@/proto/transport';
import { SOURCE_LOCALE } from '@/lib/intl';
import { proto } from '@/mocks/proto';
import type { ServiceMocks } from '@/lib/proto';
import { deferred } from '@/lib/async';
import { unloadGuard } from '@/lib/dom';
import { FakeXhr, installFakeXhr } from '@/lib/fakeXhr';
import { uploads } from '@/lib/uploads';
import { Toaster, toast } from '@/lib/toast';
import { badRequest, paramDef } from './fn/test-helpers';
import { URLS } from '@/constants';

// `mocks.service` wants every method typed; at runtime it only registers what we
// pass. This lets us register a typed subset.
type AnyService = Parameters<typeof mocks.service>[0];
function registerMocks<S extends AnyService>(service: S, methods: Partial<ServiceMocks<S>>): void {
    mocks.service(service, methods as ServiceMocks<S>);
}

// One Clone button per row, id `display-comp-scene-overview-row-<sceneId>-clone`.
// Used to count rows and read back each row's scene id.
const ROW_ID_PREFIX = 'display-comp-scene-overview-row-';
const ROW_ID_SUFFIX = '-clone';
const LIMIT_ERROR = 'running widget limit exceeded: 56 running, operation would activate 1, maximum 56';
const LIMIT_MESSAGE = 'Running widget limit reached.';

function rowSceneIds(container: HTMLElement): string[] {
    const sel = `[id^="${ROW_ID_PREFIX}"][id$="${ROW_ID_SUFFIX}"]`;
    return [...container.querySelectorAll<HTMLElement>(sel)].map(el =>
        el.id.slice(ROW_ID_PREFIX.length, -ROW_ID_SUFFIX.length),
    );
}

function makeScene(id: string): pb.Scene {
    return pb.create(pb.SceneSchema, { id, enabled: true, cycleDurationSec: 30 });
}

function elementById(id: string): HTMLElement {
    const el = document.getElementById(id);
    if (!el) throw new Error(`#${id} not rendered`);
    return el;
}

// Backend scene store stand-in; the cloneScene mock inserts one fresh scene next
// to the source, like the real backend.
let server: pb.Scene[] = [];
let cloneSeq = 0;

function installMocks(): void {
    mocks.clear();

    registerMocks(pb.services.SceneManagementService, {
        getScenes: () => ({
            scenes: server.map(s => ({ ...s })),
            runningWidgetCount: 1,
            maxRunningWidgetCount: 56,
        }),
        cloneScene: ({ req }) => {
            const srcId = req.value;
            const idx = server.findIndex(s => s.id === srcId);
            cloneSeq += 1;
            const base = idx >= 0 ? server[idx] : server[0];
            const copy = makeScene(`${srcId}_c${cloneSeq}`);
            copy.enabled = base.enabled;
            server.splice((idx >= 0 ? idx : server.length - 1) + 1, 0, copy);
            return { value: copy.id };
        },
        updateWidget: () => ({}),
        getSceneCycling: () => ({}),
        getAvailableWidgets: () => ({ widgets: [] }),
    });

    store.setHardwareCapabilities(deckCapabilities({ combinedScenesSupported: false }));

    registerMocks(pb.services.SystemService, {
        getTimezoneList: () => ({ timezones: [] }),
    });
}

function renderPage() {
    return render(
        <HelmetProvider>
            <IntlProvider locale="en">
                <MemoryRouter>
                    <DisplayList />
                    <Toaster />
                </MemoryRouter>
            </IntlProvider>
        </HelmetProvider>,
    );
}

// Advance fake timers and flush the RPC/debounce promise chain inside act().
async function flush(ms = 10): Promise<void> {
    await act(async () => {
        await rstest.advanceTimersByTimeAsync(ms);
    });
}

function clickFirstClone(container: HTMLElement): void {
    const btn = container.querySelector<HTMLElement>(`[id^="${ROW_ID_PREFIX}"][id$="${ROW_ID_SUFFIX}"]`);
    if (!btn) throw new Error('no clone button rendered');
    fireEvent.click(btn);
}

beforeEach(() => {
    rstest.useFakeTimers();
    cloneSeq = 0;
    server = [makeScene('A')];
    installMocks();
});

afterEach(() => {
    cleanup();
    mocks.clear();
    rstest.useRealTimers();
    store.setHardwareCapabilities(null);
});

describe('screen cycling transition effect', () => {
    const CYCLE_MENU_ID = 'display-list-cycle-form-menu';
    const EFFECT_DROPDOWN_ID = 'display-list-cycle-transition-effect';
    const CYCLE_ACTIVE_ID = 'display-list-cycle-active';

    let saved: pb.SceneCycling[];

    beforeEach(() => {
        saved = [];
        registerMocks(pb.services.SceneManagementService, {
            getSceneCycling: () => ({
                sceneCycling: pb.create(pb.SceneCyclingSchema, {
                    automaticCyclingEnabled: true,
                    automaticCyclingDefaultDurationSec: 30,
                    transition: pb.SceneCyclingTransition.SLIDE,
                }),
            }),
            setSceneCycling: ({ req }) => {
                if (req.sceneCycling) saved.push(req.sceneCycling);
                return {};
            },
        });
    });

    // Open the screen-cycling overflow menu and return the effect dropdown's
    // toggle button (Carbon puts the given id on the ListBox wrapper).
    async function openCyclingForm(): Promise<HTMLElement> {
        const trigger = document.getElementById(CYCLE_MENU_ID);
        if (!trigger) throw new Error('cycling menu trigger not rendered');
        fireEvent.click(trigger);
        await flush(50);
        const toggle = document.querySelector<HTMLElement>(`#${EFFECT_DROPDOWN_ID} button`);
        if (!toggle) throw new Error('transition effect dropdown not rendered');
        return toggle;
    }

    function effectOptions(): HTMLElement[] {
        return [...document.querySelectorAll<HTMLElement>('[role="option"]')];
    }

    test('the form keeps its controls through the re-render a change brings', async () => {
        renderPage();
        await flush();
        await openCyclingForm();
        const cycling = document.getElementById(CYCLE_ACTIVE_ID);
        if (!cycling) throw new Error('cycling switch not rendered');

        fireEvent.click(cycling);
        await flush();

        expect(saved, 'the change re-rendered the page').toHaveLength(1);
        expect(document.getElementById(CYCLE_ACTIVE_ID)).toBe(cycling);
    });

    test('the selector shows the effect loaded from the backend', async () => {
        renderPage();
        await flush();

        const toggle = await openCyclingForm();

        expect(toggle.textContent).toContain('Slide');
    });

    test('the selector offers Slide, Fade and None in that order', async () => {
        renderPage();
        await flush();

        const toggle = await openCyclingForm();
        fireEvent.click(toggle);

        expect(effectOptions().map(el => el.textContent?.trim())).toEqual(['Slide', 'Fade', 'None']);
    });

    test('choosing None submits it with the other cycling settings intact', async () => {
        renderPage();
        await flush();

        const toggle = await openCyclingForm();
        fireEvent.click(toggle);
        const none = effectOptions().find(el => el.textContent?.includes('None'));
        if (!none) throw new Error('None option not rendered');
        fireEvent.click(none);
        await flush();

        expect(saved).toEqual([
            expect.objectContaining({
                transition: pb.SceneCyclingTransition.NONE,
                automaticCyclingEnabled: true,
                automaticCyclingDefaultDurationSec: 30,
            }),
        ]);
    });
});

describe('DisplayList scene clone (BDK-527)', () => {
    test('cloning a scene never renders two rows for the same scene id', async () => {
        const { container } = renderPage();
        await flush();

        expect(rowSceneIds(container)).toEqual(['A']);

        clickFirstClone(container);

        // Optimistic update applied: must not render two rows with the same id.
        const ids = rowSceneIds(container);
        expect(new Set(ids).size).toBe(ids.length);
    });

    test('a clone settles to the backend scene list with a unique id', async () => {
        // Real timers: the debounced reload that swaps the placeholder for the real
        // scene is a genuine ~1s wait, awkward to model with fake timers here.
        rstest.useRealTimers();

        const { container } = renderPage();
        await waitFor(() => expect(rowSceneIds(container)).toEqual(['A']));

        clickFirstClone(container);

        // After the reload, rows mirror the backend exactly — original + the one
        // real clone, distinct ids, no leftover placeholder or duplicate.
        await waitFor(() => expect(rowSceneIds(container)).toEqual(server.map(s => s.id)), { timeout: 2_000 });
        const ids = rowSceneIds(container);
        expect(ids.length).toBe(2);
        expect(new Set(ids).size).toBe(ids.length);
    });

    test('while a clone settles, the whole list locks', async () => {
        const { container } = renderPage();
        await flush();
        expect(rowSceneIds(container)).toEqual(['A']);

        clickFirstClone(container);

        const optimisticId = rowSceneIds(container).find(id => id.startsWith('__bmc-optimistic-clone__'));
        expect(optimisticId).toBeTruthy();

        const cloneBtn = (sceneId: string) =>
            container.querySelector<HTMLButtonElement>(`[id="${ROW_ID_PREFIX}${sceneId}${ROW_ID_SUFFIX}"]`);

        // Both the placeholder and the existing source row are locked until reload.
        expect(cloneBtn(optimisticId as string)?.disabled).toBe(true);
        expect(cloneBtn('A')?.disabled).toBe(true);
    });

    test('a rejected clone removes its optimistic row immediately', async () => {
        registerMocks(pb.services.SceneManagementService, {
            cloneScene: () => {
                throw new ConnectError(LIMIT_ERROR, Code.ResourceExhausted);
            },
        });
        const { container } = renderPage();
        await flush();

        clickFirstClone(container);
        await flush();

        expect(rowSceneIds(container)).toEqual(['A']);
        expect(document.body.textContent).toContain(LIMIT_MESSAGE);
    });
});

describe('running widget limit', () => {
    test('disabling a scene updates the toggle before the request settles', async () => {
        let resolveUpdate: () => void = () => undefined;
        registerMocks(pb.services.SceneManagementService, {
            updateScene: () =>
                new Promise(resolve => {
                    resolveUpdate = () => resolve({});
                }),
        });
        renderPage();
        await flush();

        const toggle = document.getElementById(`${ROW_ID_PREFIX}A-enabled`);
        if (!toggle) throw new Error('scene toggle not rendered');
        expect(toggle.getAttribute('aria-checked')).toBe('true');

        fireEvent.click(toggle);

        expect(toggle.getAttribute('aria-checked')).toBe('false');
        resolveUpdate();
        await flush();
    });

    test('a rejected enable leaves the scene disabled and explains the running widget limit', async () => {
        server[0].enabled = false;
        registerMocks(pb.services.SceneManagementService, {
            updateScene: () => {
                throw new ConnectError(LIMIT_ERROR, Code.ResourceExhausted);
            },
        });
        renderPage();
        await flush();

        const toggle = document.getElementById(`${ROW_ID_PREFIX}A-enabled`);
        if (!toggle) throw new Error('scene toggle not rendered');
        expect(toggle.getAttribute('aria-checked')).toBe('false');

        fireEvent.click(toggle);
        await flush();

        expect(toggle.getAttribute('aria-checked')).toBe('false');
        expect(document.body.textContent).toContain(LIMIT_MESSAGE);
    });

    test('a rejected fullscreen add does not open the widget editor and explains the running widget limit', async () => {
        const manifest = pb.create(pb.WidgetManifestSchema, {
            uid: 'clock',
            name: 'Clock',
            supportedSizes: [pb.WidgetSize.FULL],
        });
        registerMocks(pb.services.SceneManagementService, {
            getAvailableWidgets: () => ({ widgets: [manifest] }),
            addFullscreenScene: () => {
                throw new ConnectError(LIMIT_ERROR, Code.ResourceExhausted);
            },
        });
        renderPage();
        await flush();

        fireEvent.click(screen.getByRole('button', { name: 'Add New' }));
        fireEvent.click(screen.getByRole('menuitem', { name: 'Full Screen' }));
        await flush();
        fireEvent.click(screen.getByRole('button', { name: 'Clock' }));
        await flush();

        expect(screen.queryByRole('dialog', { name: 'Configure Widget' })).toBeNull();
        expect(document.body.textContent).toContain(LIMIT_MESSAGE);
    });

    test('a rejected new fullscreen preview removes the created scene', async () => {
        const manifest = pb.create(pb.WidgetManifestSchema, {
            uid: 'clock',
            name: 'Clock',
            supportedSizes: [pb.WidgetSize.FULL],
        });
        const created = pb.create(pb.SceneSchema, {
            id: 'B',
            enabled: false,
            kind: {
                case: 'fullscreen',
                value: pb.create(pb.Scene_FullscreenSchema, {
                    widget: pb.create(pb.WidgetSchema, {
                        id: 'widget-b',
                        config: pb.create(pb.WidgetConfigSchema, { widgetUid: manifest.uid }),
                    }),
                }),
            },
        });
        registerMocks(pb.services.SceneManagementService, {
            getAvailableWidgets: () => ({ widgets: [manifest] }),
            addFullscreenScene: () => {
                server.push(created);
                return { value: created.id };
            },
            getScene: () => ({ scene: created, runningWidgetCount: 56, maxRunningWidgetCount: 56 }),
            removeScene: ({ req }) => {
                server = server.filter(scene => scene.id !== req.value);
                return {};
            },
            previewScene: () =>
                (async function* () {
                    yield* [];
                    throw new ConnectError(LIMIT_ERROR, Code.ResourceExhausted);
                })(),
        });
        renderPage();
        await flush();

        fireEvent.click(screen.getByRole('button', { name: 'Add New' }));
        fireEvent.click(screen.getByRole('menuitem', { name: 'Full Screen' }));
        await flush();
        fireEvent.click(screen.getByRole('button', { name: 'Clock' }));
        await flush();
        await flush();

        expect(server.some(scene => scene.id === created.id)).toBe(false);
        expect(screen.queryByRole('dialog', { name: 'Configure Widget' })).toBeNull();
        expect(document.body.textContent).toContain(LIMIT_MESSAGE);
    });

    test('a failed new-scene cleanup reports only the cleanup failure', async () => {
        const manifest = pb.create(pb.WidgetManifestSchema, {
            uid: 'clock',
            name: 'Clock',
            supportedSizes: [pb.WidgetSize.FULL],
        });
        const created = pb.create(pb.SceneSchema, {
            id: 'B',
            enabled: false,
            kind: {
                case: 'fullscreen',
                value: pb.create(pb.Scene_FullscreenSchema, {
                    widget: pb.create(pb.WidgetSchema, {
                        id: 'widget-b',
                        config: pb.create(pb.WidgetConfigSchema, { widgetUid: manifest.uid }),
                    }),
                }),
            },
        });
        registerMocks(pb.services.SceneManagementService, {
            getAvailableWidgets: () => ({ widgets: [manifest] }),
            addFullscreenScene: () => ({ value: created.id }),
            getScene: () => ({ scene: created, runningWidgetCount: 56, maxRunningWidgetCount: 56 }),
            removeScene: () => {
                throw new ConnectError('cleanup failed', Code.Internal);
            },
            previewScene: () =>
                (async function* () {
                    yield* [];
                    throw new ConnectError(LIMIT_ERROR, Code.ResourceExhausted);
                })(),
        });
        renderPage();
        await flush();

        fireEvent.click(screen.getByRole('button', { name: 'Add New' }));
        fireEvent.click(screen.getByRole('menuitem', { name: 'Full Screen' }));
        await flush();
        fireEvent.click(screen.getByRole('button', { name: 'Clock' }));
        await flush();
        await flush();

        expect(document.body.textContent).toContain('cleanup failed');
        expect(document.body.textContent).not.toContain(LIMIT_MESSAGE);
    });

    test('a server-cancelled existing-scene revert reports only the revert failure', async () => {
        const manifest = pb.create(pb.WidgetManifestSchema, {
            uid: 'clock',
            name: 'Clock',
            supportedSizes: [pb.WidgetSize.FULL],
            params: [paramDef('paramInteger', 'count')],
        });
        server[0] = pb.create(pb.SceneSchema, {
            id: 'A',
            enabled: false,
            kind: {
                case: 'fullscreen',
                value: pb.create(pb.Scene_FullscreenSchema, {
                    widget: pb.create(pb.WidgetSchema, {
                        id: 'widget-a',
                        config: pb.create(pb.WidgetConfigSchema, {
                            widgetUid: manifest.uid,
                            params: { fields: { count: { kind: { case: 'integerValue', value: 7 } } } },
                        }),
                    }),
                }),
            },
        });
        const streamDropped = deferred<void>();
        let writes = 0;
        registerMocks(pb.services.SceneManagementService, {
            getAvailableWidgets: () => ({ widgets: [manifest] }),
            updateWidget: () => {
                writes += 1;
                if (writes > 1) throw new ConnectError('revert cancelled', Code.Canceled);
                return {};
            },
            previewScene: () => ({
                [Symbol.asyncIterator]: () => ({
                    next: async () => {
                        await streamDropped;
                        throw new ConnectError('connection lost', Code.Unavailable);
                    },
                }),
            }),
        });
        const { container } = renderPage();
        await flush();

        const edit = container.querySelector<HTMLButtonElement>(`#${ROW_ID_PREFIX}A-edit`);
        if (!edit) throw new Error('scene edit button not rendered');
        fireEvent.click(edit);
        await flush();
        // Only a preview sent to the device leaves Cancel something to revert.
        fireEvent.change(elementById('display-comp-manifest-form-param-count'), { target: { value: '8' } });
        await flush(300);
        streamDropped.resolve();
        await flush();

        expect(writes).toBe(2);
        expect(document.body.textContent).toContain('revert cancelled');
        expect(document.body.textContent).not.toContain('Display preview connection lost!');
    });

    test('a rejected fullscreen preview explains the running widget limit', async () => {
        const manifest = pb.create(pb.WidgetManifestSchema, {
            uid: 'clock',
            name: 'Clock',
            supportedSizes: [pb.WidgetSize.FULL],
        });
        server[0] = pb.create(pb.SceneSchema, {
            id: 'A',
            enabled: false,
            kind: {
                case: 'fullscreen',
                value: pb.create(pb.Scene_FullscreenSchema, {
                    widget: pb.create(pb.WidgetSchema, {
                        id: 'widget-a',
                        config: pb.create(pb.WidgetConfigSchema, { widgetUid: manifest.uid }),
                    }),
                }),
            },
        });
        registerMocks(pb.services.SceneManagementService, {
            getAvailableWidgets: () => ({ widgets: [manifest] }),
            previewScene: () =>
                (async function* () {
                    yield* [];
                    throw new ConnectError(LIMIT_ERROR, Code.ResourceExhausted);
                })(),
        });
        const { container } = renderPage();
        await flush();

        const edit = container.querySelector<HTMLButtonElement>(`#${ROW_ID_PREFIX}A-edit`);
        if (!edit) throw new Error('scene edit button not rendered');
        fireEvent.click(edit);
        await flush();

        expect(screen.queryByRole('dialog', { name: 'Configure Widget' })).toBeNull();
        expect(document.body.textContent).toContain(LIMIT_MESSAGE);
    });

    test('a preview connection failure after admission keeps the editor open', async () => {
        const manifest = pb.create(pb.WidgetManifestSchema, {
            uid: 'clock',
            name: 'Clock',
            supportedSizes: [pb.WidgetSize.FULL],
        });
        server[0] = pb.create(pb.SceneSchema, {
            id: 'A',
            enabled: false,
            kind: {
                case: 'fullscreen',
                value: pb.create(pb.Scene_FullscreenSchema, {
                    widget: pb.create(pb.WidgetSchema, {
                        id: 'widget-a',
                        config: pb.create(pb.WidgetConfigSchema, { widgetUid: manifest.uid }),
                    }),
                }),
            },
        });
        registerMocks(pb.services.SceneManagementService, {
            getAvailableWidgets: () => ({ widgets: [manifest] }),
            previewScene: () =>
                (async function* () {
                    yield pb.create(pb.EmptySchema);
                    throw new ConnectError('connection lost', Code.Unavailable);
                })(),
        });
        const { container } = renderPage();
        await flush();

        const edit = container.querySelector<HTMLButtonElement>(`#${ROW_ID_PREFIX}A-edit`);
        if (!edit) throw new Error('scene edit button not rendered');
        fireEvent.click(edit);
        await flush();

        expect(screen.getByRole('dialog', { name: 'Configure Widget' })).toBeTruthy();
        expect(document.body.textContent).toContain('Display preview connection lost!');
    });
});

test('shows running widget capacity reported by the backend', async () => {
    renderPage();
    await flush();

    expect(screen.getByText('Running widgets: 1 / 56')).toBeTruthy();
});

test("names a scene's drag handle and buttons after the scene", async () => {
    server = [pb.create(pb.SceneSchema, { id: 'C', enabled: true, kind: { case: 'combined', value: {} } })];
    renderPage();
    await flush();

    for (const action of ['Move', 'Clone', 'Delete', 'Edit']) {
        expect(screen.getByRole('button', { name: `${action} Combined Scene` })).toBeTruthy();
    }
});

test('adding a combined scene announces a scene, not a widget', async () => {
    store.setHardwareCapabilities(deckCapabilities({ combinedScenesSupported: true }));
    registerMocks(pb.services.SceneManagementService, {
        addCombinedScene: () => ({ value: 'C' }),
    });
    renderPage();
    await flush();

    fireEvent.click(screen.getByRole('button', { name: 'Add New' }));
    fireEvent.click(screen.getByRole('menuitem', { name: 'Combined Scene' }));
    await flush();

    expect(document.body.textContent).toContain('Combined Scene Added');
    expect(document.body.textContent).not.toContain('Display Widget Added');
});

describe('scene write timeouts', () => {
    test('a timed-out clone tells the user it timed out', async () => {
        registerMocks(pb.services.SceneManagementService, {
            cloneScene: () => {
                throw new ConnectError('deadline exceeded', Code.DeadlineExceeded);
            },
        });
        const { container } = renderPage();
        await flush();

        clickFirstClone(container);
        await flush();

        expect(document.body.textContent).toContain("The device didn't answer in time.");
    });
});

describe('list actions in quick succession', () => {
    test('deletes queued behind one still in flight all reach the device', async () => {
        server = [makeScene('A'), makeScene('B'), makeScene('C')];
        const firstHeld = deferred<void>();
        const received: string[] = [];
        registerMocks(pb.services.SceneManagementService, {
            removeScene: ({ req, signal }) => {
                // Like `fetch`, which never sends a request whose signal is already aborted.
                if (signal.aborted) throw new ConnectError('aborted', Code.Canceled);
                received.push(req.value);
                return req.value === 'A' ? firstHeld.then(() => ({})) : {};
            },
        });
        renderPage();
        await flush();

        for (const id of ['A', 'B', 'C']) {
            fireEvent.click(elementById(`${ROW_ID_PREFIX}${id}-delete`));
            await flush();
        }
        firstHeld.resolve();
        await flush();

        expect(received).toEqual(['A', 'B', 'C']);
    });
});

describe('dialog session lifecycle', () => {
    // Spelled out rather than composed with `getID`, so a change
    // to the id scheme fails here instead of being silently followed.
    const PICKER_MODAL_ID = 'display-comp-scene-select-kind-modal';
    const MANIFEST_DONE_ID = 'display-comp-manifest-form-done';
    const MANIFEST_MODAL_ID = 'display-comp-manifest-form-dialog';
    const COUNT_INPUT_ID = 'display-comp-manifest-form-param-count';

    // Carbon keeps both dialogs mounted and toggles `is-visible`,
    // so presence in the DOM says nothing about which one is open.
    function modalIsOpen(id: string): boolean {
        return document.getElementById(id)?.classList.contains('is-visible') ?? false;
    }

    function openFullscreenPicker(): void {
        fireEvent.click(screen.getByRole('button', { name: 'Add New' }));
        fireEvent.click(screen.getByRole('menuitem', { name: 'Full Screen' }));
    }

    function closePicker(): void {
        const modal = document.getElementById(PICKER_MODAL_ID);
        if (!modal) throw new Error('widget picker not rendered');
        fireEvent.click(within(modal).getByRole('button', { name: /close/i }));
    }

    function closeManifestEditor(): void {
        fireEvent.click(within(elementById(MANIFEST_MODAL_ID)).getByRole('button', { name: /close/i }));
    }

    test('cancelling a newly added fullscreen scene removes it again', async () => {
        const manifest = pb.create(pb.WidgetManifestSchema, {
            uid: 'clock',
            name: 'Clock',
            supportedSizes: [pb.WidgetSize.FULL],
        });
        const created = pb.create(pb.SceneSchema, {
            id: 'B',
            enabled: true,
            kind: {
                case: 'fullscreen',
                value: pb.create(pb.Scene_FullscreenSchema, {
                    widget: pb.create(pb.WidgetSchema, {
                        id: 'widget-b',
                        config: pb.create(pb.WidgetConfigSchema, { widgetUid: manifest.uid }),
                    }),
                }),
            },
        });
        const removedSceneIds: string[] = [];
        registerMocks(pb.services.SceneManagementService, {
            getAvailableWidgets: () => ({ widgets: [manifest] }),
            addFullscreenScene: () => {
                server.push(created);
                return { value: created.id };
            },
            getScene: () => ({ scene: created, runningWidgetCount: 2, maxRunningWidgetCount: 56 }),
            removeScene: ({ req }) => {
                removedSceneIds.push(req.value);
                server = server.filter(scene => scene.id !== req.value);
                return {};
            },
            previewScene: () => (async function* () {})(),
        });

        renderPage();
        await flush();

        openFullscreenPicker();
        await flush();
        fireEvent.click(screen.getByRole('button', { name: 'Clock' }));
        await flush();
        closeManifestEditor();
        await flush();

        expect(removedSceneIds).toEqual([created.id]);
        expect(server.some(scene => scene.id === created.id)).toBe(false);
    });

    test('cancelling a newly added fullscreen scene removes it only after a preview still in flight', async () => {
        const counted = pb.create(pb.WidgetManifestSchema, {
            uid: 'clock',
            name: 'Clock',
            supportedSizes: [pb.WidgetSize.FULL],
            params: [paramDef('paramInteger', 'count')],
        });
        const created = pb.create(pb.SceneSchema, {
            id: 'B',
            enabled: true,
            kind: {
                case: 'fullscreen',
                value: pb.create(pb.Scene_FullscreenSchema, {
                    widget: pb.create(pb.WidgetSchema, {
                        id: 'widget-b',
                        config: pb.create(pb.WidgetConfigSchema, { widgetUid: counted.uid }),
                    }),
                }),
            },
        });
        const previewHeld = deferred<void>();
        const applied: string[] = [];
        registerMocks(pb.services.SceneManagementService, {
            getAvailableWidgets: () => ({ widgets: [counted] }),
            addFullscreenScene: () => {
                server.push(created);
                return { value: created.id };
            },
            getScene: () => ({ scene: created, runningWidgetCount: 2, maxRunningWidgetCount: 56 }),
            updateWidget: async () => {
                await previewHeld;
                applied.push('update');
                return {};
            },
            removeScene: ({ req }) => {
                applied.push('remove');
                server = server.filter(scene => scene.id !== req.value);
                return {};
            },
            previewScene: () => (async function* () {})(),
        });

        renderPage();
        await flush();

        openFullscreenPicker();
        await flush();
        fireEvent.click(screen.getByRole('button', { name: 'Clock' }));
        await flush();
        fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '8' } });
        await flush(300);
        closeManifestEditor();
        await flush();
        previewHeld.resolve();
        await flush();

        expect(applied).toEqual(['update', 'remove']);
    });

    test('closing the picker after saving a fullscreen scene leaves that scene in place', async () => {
        const manifest = pb.create(pb.WidgetManifestSchema, {
            uid: 'clock',
            name: 'Clock',
            supportedSizes: [pb.WidgetSize.FULL],
        });
        const created = pb.create(pb.SceneSchema, {
            id: 'B',
            enabled: true,
            kind: {
                case: 'fullscreen',
                value: pb.create(pb.Scene_FullscreenSchema, {
                    widget: pb.create(pb.WidgetSchema, {
                        id: 'widget-b',
                        config: pb.create(pb.WidgetConfigSchema, { widgetUid: manifest.uid }),
                    }),
                }),
            },
        });
        const removedSceneIds: string[] = [];
        registerMocks(pb.services.SceneManagementService, {
            getAvailableWidgets: () => ({ widgets: [manifest] }),
            addFullscreenScene: () => {
                server.push(created);
                return { value: created.id };
            },
            getScene: () => ({ scene: created, runningWidgetCount: 2, maxRunningWidgetCount: 56 }),
            updateWidget: () => ({}),
            removeScene: ({ req }) => {
                removedSceneIds.push(req.value);
                server = server.filter(scene => scene.id !== req.value);
                return {};
            },
            previewScene: () => (async function* () {})(),
        });

        renderPage();
        await flush();

        openFullscreenPicker();
        await flush();
        fireEvent.click(screen.getByRole('button', { name: 'Clock' }));
        await flush();
        fireEvent.click(elementById(MANIFEST_DONE_ID));
        await flush();

        openFullscreenPicker();
        await flush();
        expect(modalIsOpen(PICKER_MODAL_ID)).toBe(true);
        closePicker();
        await flush();

        expect(removedSceneIds).toEqual([]);
        expect(server.some(scene => scene.id === created.id)).toBe(true);
    });

    // The scene is created before its widget is read back, so one
    // that resolves without a widget has already taken a running slot.
    test('a fullscreen add whose scene resolves without a widget leaves no orphan', async () => {
        const manifest = pb.create(pb.WidgetManifestSchema, {
            uid: 'clock',
            name: 'Clock',
            supportedSizes: [pb.WidgetSize.FULL],
        });
        const widgetless = pb.create(pb.SceneSchema, {
            id: 'B',
            enabled: true,
            kind: { case: 'fullscreen', value: pb.create(pb.Scene_FullscreenSchema, {}) },
        });
        const removedSceneIds: string[] = [];
        registerMocks(pb.services.SceneManagementService, {
            getAvailableWidgets: () => ({ widgets: [manifest] }),
            addFullscreenScene: () => {
                server.push(widgetless);
                return { value: widgetless.id };
            },
            getScene: () => ({ scene: widgetless, runningWidgetCount: 2, maxRunningWidgetCount: 56 }),
            removeScene: ({ req }) => {
                removedSceneIds.push(req.value);
                server = server.filter(scene => scene.id !== req.value);
                return {};
            },
            previewScene: () => (async function* () {})(),
        });

        renderPage();
        await flush();

        openFullscreenPicker();
        await flush();
        fireEvent.click(screen.getByRole('button', { name: 'Clock' }));
        await flush();

        expect(removedSceneIds).toEqual([widgetless.id]);
        expect(document.body.textContent).toContain('Failed to add manifest widget!');
        expect(document.body.textContent).not.toContain('successfully added');
    });

    test('a fullscreen add whose scene cannot be read back leaves no orphan', async () => {
        const manifest = pb.create(pb.WidgetManifestSchema, {
            uid: 'clock',
            name: 'Clock',
            supportedSizes: [pb.WidgetSize.FULL],
        });
        const created = pb.create(pb.SceneSchema, {
            id: 'B',
            enabled: true,
            kind: {
                case: 'fullscreen',
                value: pb.create(pb.Scene_FullscreenSchema, {
                    widget: pb.create(pb.WidgetSchema, {
                        id: 'widget-b',
                        config: pb.create(pb.WidgetConfigSchema, { widgetUid: manifest.uid }),
                    }),
                }),
            },
        });
        const removedSceneIds: string[] = [];
        registerMocks(pb.services.SceneManagementService, {
            getAvailableWidgets: () => ({ widgets: [manifest] }),
            addFullscreenScene: () => {
                server.push(created);
                return { value: created.id };
            },
            getScene: () => {
                throw new ConnectError('connection lost', Code.Unavailable);
            },
            removeScene: ({ req }) => {
                removedSceneIds.push(req.value);
                server = server.filter(scene => scene.id !== req.value);
                return {};
            },
            previewScene: () => (async function* () {})(),
        });

        renderPage();
        await flush();

        openFullscreenPicker();
        await flush();
        fireEvent.click(screen.getByRole('button', { name: 'Clock' }));
        await flush();

        expect(removedSceneIds).toEqual([created.id]);
        expect(document.body.textContent).not.toContain('successfully added');
    });

    // Nothing here passes a client abort signal, so a Canceled code is the server
    // refusing rather than us walking away, and it has to clean up like any other.
    test('a scene read-back cancelled by the server still leaves no orphan', async () => {
        const manifest = pb.create(pb.WidgetManifestSchema, {
            uid: 'clock',
            name: 'Clock',
            supportedSizes: [pb.WidgetSize.FULL],
        });
        const created = pb.create(pb.SceneSchema, {
            id: 'B',
            enabled: true,
            kind: {
                case: 'fullscreen',
                value: pb.create(pb.Scene_FullscreenSchema, {
                    widget: pb.create(pb.WidgetSchema, {
                        id: 'widget-b',
                        config: pb.create(pb.WidgetConfigSchema, { widgetUid: manifest.uid }),
                    }),
                }),
            },
        });
        const removedSceneIds: string[] = [];
        registerMocks(pb.services.SceneManagementService, {
            getAvailableWidgets: () => ({ widgets: [manifest] }),
            addFullscreenScene: () => {
                server.push(created);
                return { value: created.id };
            },
            getScene: () => {
                throw new ConnectError('server cancelled the read-back', Code.Canceled);
            },
            removeScene: ({ req }) => {
                removedSceneIds.push(req.value);
                server = server.filter(scene => scene.id !== req.value);
                return {};
            },
            previewScene: () => (async function* () {})(),
        });

        renderPage();
        await flush();

        openFullscreenPicker();
        await flush();
        fireEvent.click(screen.getByRole('button', { name: 'Clock' }));
        await flush();

        expect(removedSceneIds).toEqual([created.id]);
        expect(document.body.textContent).toContain('server cancelled the read-back');
    });

    describe('editing a placed scene', () => {
        type UpdateWidgetMock = ServiceMocks<typeof pb.services.SceneManagementService>['updateWidget'];

        const pooled = pb.create(pb.WidgetManifestSchema, {
            uid: 'pool-stats',
            name: 'Pool Stats',
            supportedSizes: [pb.WidgetSize.FULL],
            params: [paramDef('paramInteger', 'count'), paramDef('paramFile', 'photo', true)],
            credentials: [
                pb.create(pb.CredentialSlotDefinitionSchema, { key: 'pool', typeId: 'braiins-pool', label: 'Pool' }),
            ],
        });

        let restoreXhr: () => void;
        beforeEach(() => {
            restoreXhr = installFakeXhr();
        });
        afterEach(() => {
            uploads.clear();
            restoreXhr();
        });

        function mockServer(
            updateWidget: UpdateWidgetMock,
            bindings: Record<string, string> = { pool: 'pool-a' },
        ): void {
            server = [
                pb.create(pb.SceneSchema, {
                    id: 'S',
                    enabled: true,
                    kind: {
                        case: 'fullscreen',
                        value: {
                            widget: {
                                id: 'widget-s',
                                size: pb.WidgetSize.FULL,
                                config: {
                                    widgetUid: pooled.uid,
                                    params: { fields: { count: { kind: { case: 'integerValue', value: 7 } } } },
                                    credentialBindings: { bindings },
                                },
                            },
                        },
                    },
                }),
            ];
            registerMocks(pb.services.SceneManagementService, {
                getAvailableWidgets: () => ({ widgets: [pooled] }),
                previewScene: () => (async function* () {})(),
                updateWidget,
            });
            registerMocks(pb.services.AccountManagementService, {
                getAllAccounts: () => ({
                    accounts: ['a', 'b'].map(x =>
                        pb.create(pb.AccountSchema, {
                            id: `pool-${x}`,
                            name: `Pool ${x.toUpperCase()}`,
                            typeId: 'braiins-pool',
                        }),
                    ),
                }),
            });
        }

        function recordUpdates(): pb.UpdateWidgetRequest[] {
            const updates: pb.UpdateWidgetRequest[] = [];
            mockServer(({ req }) => {
                updates.push(req);
                return {};
            });
            return updates;
        }

        async function openEditor(): Promise<void> {
            renderPage();
            await flush();
            fireEvent.click(elementById('display-comp-scene-overview-row-S-edit'));
            await flush();
        }

        function pickAccount(name: string): void {
            fireEvent.click(within(elementById(MANIFEST_MODAL_ID)).getByRole('combobox'));
            const option = [...document.querySelectorAll<HTMLElement>('[role="option"]')].find(o =>
                o.textContent?.includes(name),
            );
            if (!option) throw new Error(`${name} not offered`);
            fireEvent.click(option);
        }

        async function openEditorAndPick(name: string): Promise<void> {
            await openEditor();
            pickAccount(name);
            await flush(300);
        }

        test('an edit that never touches an account leaves the bindings to the server', async () => {
            const updates: pb.UpdateWidgetRequest[] = [];
            mockServer(({ req }) => {
                updates.push(req);
                return {};
            });

            await openEditor();
            fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '8' } });
            await flush(300);
            closeManifestEditor();
            await flush();

            expect(updates.map(u => u.credentialBindings)).toEqual([undefined, undefined]);
        });

        test('closing an untouched edit writes nothing to restore', async () => {
            const updates: pb.UpdateWidgetRequest[] = [];
            mockServer(({ req }) => {
                updates.push(req);
                return {};
            });

            await openEditor();
            closeManifestEditor();
            await flush();

            expect(updates).toEqual([]);
        });

        test('a Done that timed out still leaves Cancel its restore', async () => {
            const updates: pb.UpdateWidgetRequest[] = [];
            mockServer(({ req }) => {
                updates.push(req);
                if (updates.length === 1) throw new ConnectError('deadline exceeded', Code.DeadlineExceeded);
                return {};
            });

            await openEditor();
            fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '8' } });
            // Before the preview's debounce runs, so Done's is the only write.
            fireEvent.click(elementById(MANIFEST_DONE_ID));
            await flush();
            closeManifestEditor();
            await flush();

            expect(updates.map(u => u.params?.fields.count?.kind.value)).toEqual([8, 7]);
        });

        test('a reopened editor carries nothing over from the last session', async () => {
            const listed = pb.create(pb.WidgetManifestSchema, {
                uid: 'ticker',
                name: 'Ticker',
                supportedSizes: [pb.WidgetSize.FULL],
                params: [
                    paramDef('paramArray', 'symbols', false, {
                        items: { kind: { case: 'paramString', value: {} } },
                        maxItems: 3,
                    }),
                ],
            });
            const symbols = ['A', 'B'].map(value =>
                pb.create(pb.FieldValueSchema, { kind: { case: 'stringValue', value } }),
            );
            server = [
                pb.create(pb.SceneSchema, {
                    id: 'S',
                    enabled: true,
                    kind: {
                        case: 'fullscreen',
                        value: {
                            widget: {
                                id: 'widget-s',
                                size: pb.WidgetSize.FULL,
                                config: {
                                    widgetUid: listed.uid,
                                    params: {
                                        fields: { symbols: { kind: { case: 'listValue', value: { items: symbols } } } },
                                    },
                                },
                            },
                        },
                    },
                }),
            ];
            registerMocks(pb.services.SceneManagementService, {
                getAvailableWidgets: () => ({ widgets: [listed] }),
                previewScene: () => (async function* () {})(),
                updateWidget: () => ({}),
            });
            const announcements = () =>
                [...document.querySelectorAll('[id^="DndLiveRegion"]')].map(r => r.textContent).filter(Boolean);

            await openEditor();
            const handle = screen.getByRole('button', { name: 'Move K, item 1' });
            handle.focus();
            fireEvent.keyDown(handle, { code: 'Space' });
            await flush();
            fireEvent.keyDown(handle, { code: 'Space' });
            await flush();
            expect(announcements()).not.toEqual([]);

            closeManifestEditor();
            await flush();
            fireEvent.click(elementById('display-comp-scene-overview-row-S-edit'));
            await flush();

            expect(announcements()).toEqual([]);
        });

        test('Done lands after a preview still in flight', async () => {
            const previewHeld = deferred<void>();
            const applied: Array<string | undefined> = [];
            mockServer(async ({ req }) => {
                const pool = req.credentialBindings?.bindings.pool;
                if (pool === 'pool-b') await previewHeld;
                applied.push(pool);
                return {};
            });

            await openEditorAndPick('Pool B');
            pickAccount('Pool A');
            fireEvent.click(elementById(MANIFEST_DONE_ID));
            await flush();
            previewHeld.resolve();
            await flush();

            expect(applied).toEqual(['pool-b', 'pool-a']);
        });

        test("a preview's late error stays off a form edited since", async () => {
            const firstHeld = deferred<void>();
            mockServer(async ({ req }) => {
                if (req.params?.fields.count?.kind.value === 8) {
                    await firstHeld;
                    throw badRequest('params["count"]', 'Must be at most 5');
                }
                return {};
            });

            await openEditor();
            fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '8' } });
            await flush(300);
            fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '3' } });
            firstHeld.resolve();
            await flush();

            expect(screen.queryByText('Must be at most 5')).toBeNull();
        });

        test("a preview's late success keeps the errors of a form edited since", async () => {
            const firstHeld = deferred<void>();
            mockServer(async ({ req }) => {
                if (req.params?.fields.count?.kind.value === 8) await firstHeld;
                return {};
            });

            await openEditor();
            fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '8' } });
            await flush(300);
            fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '' } });
            firstHeld.resolve();
            await flush();

            expect(screen.queryByText('Missing value!')).not.toBeNull();
        });

        test("a preview's refusal of a field shows under it, without a toast", async () => {
            const showError = rstest.spyOn(toast, 'error');
            const refusalHeld = deferred<void>();
            mockServer(async ({ req }) => {
                if (req.params?.fields.count?.kind.value === 8) {
                    await refusalHeld;
                    throw badRequest('params["count"]', 'Must be at most 5');
                }
                return {};
            });
            try {
                await openEditor();
                fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '8' } });
                await flush(300);
                // GrpcMockInterceptor hands the page a pending reply
                // on a setTimeout; fail it once the page holds it.
                await flush();
                refusalHeld.resolve();
                await flush();

                expect(screen.queryByText('Must be at most 5')).not.toBeNull();
                const toasted = showError.mock.calls.map(([message]) => String(message));
                const refusal = /Bad request|Must be at most 5|Failed to update widget!/;
                expect(toasted.filter(m => refusal.test(m))).toEqual([]);
            } finally {
                showError.mockRestore();
            }
        });

        test("a preview's refusal of a setting the form does not draw still says something", async () => {
            const showError = rstest.spyOn(toast, 'error');
            const refusalHeld = deferred<void>();
            mockServer(async ({ req }) => {
                if (req.params?.fields.count?.kind.value === 8) {
                    await refusalHeld;
                    throw badRequest('params["retired"]', 'Unknown setting!');
                }
                return {};
            });
            try {
                await openEditor();
                fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '8' } });
                await flush(300);
                await flush();
                refusalHeld.resolve();
                await flush();

                expect(showError).toHaveBeenCalledWith('- Bad request\n- Unknown setting!');
            } finally {
                showError.mockRestore();
            }
        });

        test('rebinding a refused slot frees Done before the device answers again', async () => {
            const secondHeld = deferred<void>();
            let writes = 0;
            mockServer(async () => {
                writes += 1;
                if (writes === 1) throw badRequest('credential_bindings["pool"]', 'Account not found');
                await secondHeld;
                return {};
            });
            const done = () =>
                within(elementById(MANIFEST_MODAL_ID)).getByRole<HTMLButtonElement>('button', { name: 'Done' });
            try {
                await openEditorAndPick('Pool B');
                await flush();
                expect(done().disabled).toBe(true);

                pickAccount('Pool A');
                expect(done().disabled).toBe(false);
            } finally {
                secondHeld.resolve();
                await flush();
            }
        });

        test("an earlier write's refusal stays out once its slot is rebound", async () => {
            const firstHeld = deferred<void>();
            const laterHeld = deferred<void>();
            let writes = 0;
            mockServer(async () => {
                writes += 1;
                if (writes === 1) {
                    await firstHeld;
                    throw badRequest('credential_bindings["pool"]', 'Account not found');
                }
                await laterHeld;
                return {};
            });
            const done = () =>
                within(elementById(MANIFEST_MODAL_ID)).getByRole<HTMLButtonElement>('button', { name: 'Done' });
            try {
                await openEditorAndPick('Pool B');
                await flush();
                pickAccount('Pool A');
                firstHeld.resolve();
                await flush();

                expect(screen.queryByText('Account not found')).toBeNull();
                expect(done().disabled).toBe(false);
            } finally {
                laterHeld.resolve();
                await flush();
            }
        });

        test('a refused save leaves alone a field corrected while it waited, and still says it failed', async () => {
            const showError = rstest.spyOn(toast, 'error');
            const saveHeld = deferred<void>();
            let writes = 0;
            mockServer(async () => {
                writes += 1;
                if (writes === 1) {
                    await saveHeld;
                    throw badRequest('params["count"]', 'Must be at most 5');
                }
                return {};
            });
            try {
                await openEditor();
                fireEvent.click(within(elementById(MANIFEST_MODAL_ID)).getByRole('button', { name: 'Done' }));
                await flush();
                fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '3' } });
                saveHeld.resolve();
                await flush();

                expect(screen.queryByText('Must be at most 5')).toBeNull();
                expect(showError).toHaveBeenCalledWith('Bad request');
            } finally {
                showError.mockRestore();
            }
        });

        test('a refused save says so even beside a field error', async () => {
            const showError = rstest.spyOn(toast, 'error');
            mockServer(() => {
                throw badRequest('params["count"]', 'Must be at most 5');
            });
            try {
                await openEditor();
                fireEvent.click(within(elementById(MANIFEST_MODAL_ID)).getByRole('button', { name: 'Done' }));
                await flush();
                await flush();

                expect(screen.queryByText('Must be at most 5')).not.toBeNull();
                expect(showError).toHaveBeenCalledWith('Bad request');
            } finally {
                showError.mockRestore();
            }
        });

        test("a preview's refusal beside a field error still shows what no field can", async () => {
            const showError = rstest.spyOn(toast, 'error');
            const refusalHeld = deferred<void>();
            mockServer(async ({ req }) => {
                if (req.params?.fields.count?.kind.value === 8) {
                    await refusalHeld;
                    throw badRequest('params["count"]', 'Must be at most 5', ['size', 'Unsupported size']);
                }
                return {};
            });
            try {
                await openEditor();
                fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '8' } });
                await flush(300);
                await flush();
                refusalHeld.resolve();
                await flush();

                expect(screen.queryByText('Must be at most 5')).not.toBeNull();
                expect(showError).toHaveBeenCalledWith('Unsupported size');
            } finally {
                showError.mockRestore();
            }
        });

        test('a preview that loses the device says so in the page’s words', async () => {
            const showError = rstest.spyOn(toast, 'error');
            mockServer(({ req }) => {
                if (req.params?.fields.count?.kind.value === 8) {
                    throw proto.lostConnection();
                }
                return {};
            });
            try {
                await openEditor();
                fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '8' } });
                await flush(300);
                await flush();

                expect(showError).toHaveBeenCalledWith('Failed to update widget!');
                expect(screen.queryByText(/Failed to fetch/)).toBeNull();
            } finally {
                showError.mockRestore();
            }
        });

        test('until the accounts load, the picker says so instead of judging the binding', async () => {
            mockServer(() => ({}));
            const accountsHeld = deferred<void>();
            registerMocks(pb.services.AccountManagementService, {
                getAllAccounts: () => accountsHeld.then(() => ({ accounts: [] })),
            });

            await openEditor();
            expect(document.body.textContent).toContain('Accounts not loaded');

            accountsHeld.resolve();
            await flush();
            expect(document.body.textContent).not.toContain('Accounts not loaded');
        });

        test('Done leaves untouched bindings to the server', async () => {
            const updates: pb.UpdateWidgetRequest[] = [];
            mockServer(({ req }) => {
                updates.push(req);
                return {};
            });

            await openEditor();
            fireEvent.click(elementById(MANIFEST_DONE_ID));
            await flush();

            expect(updates.map(u => u.credentialBindings)).toEqual([undefined]);
        });

        test('picking an account previews it on the widget', async () => {
            const updates: pb.UpdateWidgetRequest[] = [];
            mockServer(({ req }) => {
                updates.push(req);
                return {};
            });

            await openEditorAndPick('Pool B');

            expect(updates.map(u => u.credentialBindings?.bindings)).toEqual([{ pool: 'pool-b' }]);
        });

        test('a binding to a slot the widget dropped leaves preview and Cancel working without it', async () => {
            const updates: pb.UpdateWidgetRequest[] = [];
            mockServer(
                ({ req }) => {
                    updates.push(req);
                    return {};
                },
                { pool: 'pool-a', retired: 'pool-a' },
            );

            await openEditorAndPick('Pool B');
            closeManifestEditor();
            await flush();

            expect(updates.map(u => u.credentialBindings?.bindings)).toEqual([{ pool: 'pool-b' }, { pool: 'pool-a' }]);
        });

        test('Cancel leaves out an original account deleted while the dialog was open', async () => {
            const updates: pb.UpdateWidgetRequest[] = [];
            mockServer(({ req }) => {
                updates.push(req);
                return {};
            });

            await openEditorAndPick('Pool B');
            registerMocks(pb.services.AccountManagementService, {
                getAllAccounts: () => ({
                    accounts: [pb.create(pb.AccountSchema, { id: 'pool-b', name: 'Pool B', typeId: 'braiins-pool' })],
                }),
            });
            closeManifestEditor();
            await flush();

            expect(updates.at(-1)?.credentialBindings?.bindings).toEqual({});
        });

        test('Done leaves out an account deleted while the dialog was open', async () => {
            const updates: pb.UpdateWidgetRequest[] = [];
            mockServer(({ req }) => {
                updates.push(req);
                return {};
            });

            await openEditorAndPick('Pool B');
            registerMocks(pb.services.AccountManagementService, {
                getAllAccounts: () => ({
                    accounts: [pb.create(pb.AccountSchema, { id: 'pool-a', name: 'Pool A', typeId: 'braiins-pool' })],
                }),
            });
            fireEvent.click(elementById(MANIFEST_DONE_ID));
            await flush();

            expect(updates.at(-1)?.credentialBindings?.bindings).toEqual({});
        });

        test('Cancel restores the account the scene opened with', async () => {
            const updates: pb.UpdateWidgetRequest[] = [];
            mockServer(({ req }) => {
                updates.push(req);
                return {};
            });

            await openEditorAndPick('Pool B');
            closeManifestEditor();
            await flush();

            expect(updates.at(-1)?.credentialBindings?.bindings).toEqual({ pool: 'pool-a' });
        });

        // The server stores an empty list item that the form refuses to send,
        // so re-encoding the form could not reproduce what the scene opened with.
        test('Cancel restores stored params the form could not send back', async () => {
            const listed = pb.create(pb.WidgetManifestSchema, {
                uid: 'ticker',
                name: 'Ticker',
                supportedSizes: [pb.WidgetSize.FULL],
                params: [
                    paramDef('paramArray', 'symbols', false, {
                        items: { kind: { case: 'paramString', value: {} } },
                        maxItems: 3,
                    }),
                ],
            });
            const stored = pb.create(pb.FieldValuesSchema, {
                fields: {
                    symbols: {
                        kind: { case: 'listValue', value: { items: [{ kind: { case: 'stringValue', value: '' } }] } },
                    },
                },
            });
            server = [
                pb.create(pb.SceneSchema, {
                    id: 'S',
                    enabled: true,
                    kind: {
                        case: 'fullscreen',
                        value: {
                            widget: {
                                id: 'widget-s',
                                size: pb.WidgetSize.FULL,
                                config: { widgetUid: listed.uid, params: stored },
                            },
                        },
                    },
                }),
            ];
            const updates: pb.UpdateWidgetRequest[] = [];
            registerMocks(pb.services.SceneManagementService, {
                getAvailableWidgets: () => ({ widgets: [listed] }),
                previewScene: () => (async function* () {})(),
                updateWidget: ({ req }) => {
                    updates.push(req);
                    return {};
                },
            });

            await openEditor();
            // Only a preview sent to the device leaves Cancel something to restore.
            fireEvent.change(screen.getByLabelText('K, item 1'), { target: { value: 'BTC' } });
            await flush(300);
            closeManifestEditor();
            await flush();

            expect(updates).toHaveLength(2);
            expect(updates[1].params).toEqual(stored);
        });

        // The server applies the slow preview last unless Cancel waits its turn.
        test('a scene cloned right after Cancel waits for the writes before it', async () => {
            const previewHeld = deferred<void>();
            const applied: string[] = [];
            mockServer(async ({ req }) => {
                const kind = req.params?.fields.count?.kind;
                const count = kind?.case === 'integerValue' ? kind.value : undefined;
                if (count === 8) await previewHeld;
                applied.push(`update ${count}`);
                return {};
            });
            registerMocks(pb.services.SceneManagementService, {
                cloneScene: () => {
                    applied.push('clone');
                    return { value: 'S_c1' };
                },
            });

            await openEditor();
            fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '8' } });
            await flush(300);
            closeManifestEditor();
            await flush();
            fireEvent.click(elementById('display-comp-scene-overview-row-S-clone'));
            await flush();
            previewHeld.resolve();
            await flush();

            expect(applied).toEqual(['update 8', 'update 7', 'clone']);
        });

        test('Cancel lands after a preview still in flight', async () => {
            const previewHeld = deferred<void>();
            const applied: Record<string, string>[] = [];
            mockServer(async ({ req }) => {
                const bindings = req.credentialBindings?.bindings ?? {};
                if (bindings.pool === 'pool-b') await previewHeld;
                applied.push(bindings);
                return {};
            });

            await openEditorAndPick('Pool B');
            closeManifestEditor();
            await flush();
            previewHeld.resolve();
            await flush();

            expect(applied).toEqual([{ pool: 'pool-b' }, { pool: 'pool-a' }]);
        });

        test('a live preview waits while a picture uploads, then sends once it is stored', async () => {
            const updates = recordUpdates();
            await openEditor();
            uploads.start('a'.repeat(64), new Blob(['jpeg']));

            fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '8' } });
            await flush(300);
            expect(updates).toHaveLength(0);

            FakeXhr.sent[0].respond(204);
            await flush(300);
            expect(updates).toHaveLength(1);
        });

        test('a preview held back by an upload ends with its dialog, and an untouched reopened one writes nothing as an upload settles', async () => {
            const updates = recordUpdates();
            await openEditor();
            uploads.start('a'.repeat(64), new Blob(['jpeg']));
            fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '8' } });
            await flush(300);
            // The upload settles and Done lands before the re-run preview's debounce.
            FakeXhr.sent[0].respond(204);
            await flush();
            fireEvent.click(within(elementById(MANIFEST_MODAL_ID)).getByRole('button', { name: 'Done' }));
            await flush();
            const written = updates.length;

            fireEvent.click(elementById('display-comp-scene-overview-row-S-edit'));
            await flush();
            uploads.start('b'.repeat(64), new Blob(['jpeg']));
            FakeXhr.sent[1].respond(204);
            await flush(300);
            closeManifestEditor();
            await flush();

            expect(updates).toHaveLength(written);
        });

        test('a change the closed dialog’s form sends after Cancel writes nothing', async () => {
            const updates = recordUpdates();
            await openEditor();
            closeManifestEditor();
            await flush();

            // Stands in for a picture read or uploaded after the close: the form stays mounted for its animation.
            fireEvent.change(elementById(COUNT_INPUT_ID), { target: { value: '8' } });
            await flush(300);

            expect(updates).toEqual([]);
        });
    });
});

describe('the add control at capacity', () => {
    const SLOTS_FULL_TITLE = 'All widget slots are in use';

    function addNewButton(): HTMLElement {
        return screen.getByRole('button', { name: 'Add New' });
    }

    function atCapacity(count: number, max: number): void {
        registerMocks(pb.services.SceneManagementService, {
            getScenes: () => ({
                scenes: server.map(s => ({ ...s })),
                runningWidgetCount: count,
                maxRunningWidgetCount: max,
            }),
        });
    }

    test('a full device explains the state and offers no way to add', async () => {
        atCapacity(56, 56);
        renderPage();
        await flush();

        expect(document.body.textContent).toContain(SLOTS_FULL_TITLE);
        expect(addNewButton().hasAttribute('disabled')).toBe(true);
    });

    test('a device with room left says nothing and stays addable', async () => {
        atCapacity(55, 56);
        renderPage();
        await flush();

        expect(document.body.textContent).not.toContain(SLOTS_FULL_TITLE);
        expect(addNewButton().hasAttribute('disabled')).toBe(false);
    });

    // Zero is what a missing `max_running_widget_count` decodes to,
    // and an unknown limit must not read as a reached one.
    test('an absent limit leaves the page usable', async () => {
        atCapacity(0, 0);
        renderPage();
        await flush();

        expect(document.body.textContent).not.toContain(SLOTS_FULL_TITLE);
        expect(addNewButton().hasAttribute('disabled')).toBe(false);
    });
});

describe('widget package upload', () => {
    const OPEN_ID = 'display-list-install-widget-package';
    const MODAL_ID = 'display-list-install-widget-package-modal';
    const INPUT_ID = `${MODAL_ID}-file-input`;
    const INSTALL_LABEL = 'Accept the Risk and Install';
    const REAL_FETCH = globalThis.fetch;
    const INSTALLED = { package_name: 'widget-hello', display_name: 'Hello', version: '1.2.0', outcome: 'installed' };

    // The RPC transport shares global fetch, so only the upload URL is intercepted.
    function stubUpload(status: number, body: unknown): ReturnType<typeof rstest.fn> {
        const upload = rstest.fn(async (_init?: RequestInit) => new Response(JSON.stringify(body), { status }));
        globalThis.fetch = ((input: RequestInfo | URL, init?: RequestInit) =>
            input === URLS.api.installWidgetPackage
                ? upload(init)
                : REAL_FETCH(input, init)) as typeof globalThis.fetch;
        return upload;
    }

    function installButton(): HTMLElement {
        return within(elementById(MODAL_ID)).getByRole('button', { name: INSTALL_LABEL });
    }

    async function openAndPick(file: File): Promise<void> {
        fireEvent.click(elementById(OPEN_ID));
        await flush();
        fireEvent.change(elementById(INPUT_ID), { target: { files: [file] } });
        await flush();
    }

    async function choose(file: File): Promise<void> {
        await openAndPick(file);
        fireEvent.click(installButton());
        await flush();
    }

    afterEach(() => {
        globalThis.fetch = REAL_FETCH;
        rstest.restoreAllMocks();
        setRequestLanguage(SOURCE_LOCALE);
    });

    test('the Install Widget button states the third-party risk before anything is chosen', async () => {
        renderPage();
        await flush();

        fireEvent.click(elementById(OPEN_ID));
        await flush();

        const modal = elementById(MODAL_ID);
        expect(modal.textContent).toContain('not checked by Braiins Forge');
        expect(modal.textContent).toContain('Upload the widget as a .nar archive');
        expect(modal.querySelector('a')?.getAttribute('href')).toBe(URLS.external.bmcMainRepository);
        expect(installButton().hasAttribute('disabled')).toBe(true);
    });

    test('a boser-managed device offers no widget install', async () => {
        store.setHardwareCapabilities(deckCapabilities({ combinedScenesSupported: false, boserManaged: true }));
        renderPage();
        await flush();

        expect(document.getElementById(OPEN_ID)).toBeNull();
    });

    test('a file that is not a .nar archive cannot be installed', async () => {
        const upload = stubUpload(200, INSTALLED);
        renderPage();
        await flush();

        await openAndPick(new File(['zip'], 'hello.zip'));

        expect(installButton().hasAttribute('disabled')).toBe(true);
        expect(upload).not.toHaveBeenCalled();
    });

    test('cancelling the dialog uploads nothing and forgets the file', async () => {
        const upload = stubUpload(200, INSTALLED);
        renderPage();
        await flush();

        await openAndPick(new File(['nar'], 'hello.nar'));
        fireEvent.click(within(elementById(MODAL_ID)).getByRole('button', { name: 'Cancel' }));
        await flush();

        expect(document.getElementById(MODAL_ID)).toBeNull();
        expect(upload).not.toHaveBeenCalled();

        fireEvent.click(elementById(OPEN_ID));
        await flush();
        expect(installButton().hasAttribute('disabled')).toBe(true);
    });

    test('an accepted package is announced and the widget list is reloaded', async () => {
        const getAvailableWidgets = rstest.fn(() => ({ widgets: [] }));
        registerMocks(pb.services.SceneManagementService, { getAvailableWidgets });
        const upload = stubUpload(200, INSTALLED);
        renderPage();
        await flush();
        const loadsBefore = getAvailableWidgets.mock.calls.length;

        const file = new File(['nar'], 'hello.nar');
        await choose(file);
        await flush();

        expect(upload).toHaveBeenCalledWith(
            expect.objectContaining({
                method: 'POST',
                body: file,
                headers: {
                    'Content-Type': 'application/x-nix-archive',
                    'Accept-Language': SOURCE_LOCALE,
                },
            }),
        );
        expect(document.body.textContent).toContain('Hello 1.2.0 can now be added to a scene.');
        expect(getAvailableWidgets.mock.calls.length).toBe(loadsBefore + 1);
    });

    test('a package-controlled display name is shown as text, not markup', async () => {
        stubUpload(200, { ...INSTALLED, display_name: '<a href="https://example.invalid">Hello</a>' });
        renderPage();
        await flush();

        await choose(new File(['nar'], 'hello.nar'));
        await flush();

        expect(document.body.textContent).toContain(
            '<a href="https://example.invalid">Hello</a> 1.2.0 can now be added',
        );
        expect(document.querySelector('a[href="https://example.invalid"]')).toBeNull();
    });

    test('an upgrade names the version it replaced', async () => {
        stubUpload(200, { ...INSTALLED, outcome: 'replaced', previous_version: '1.1.0' });
        renderPage();
        await flush();

        await choose(new File(['nar'], 'hello.nar'));
        await flush();

        expect(document.body.textContent).toContain('Hello was upgraded from 1.1.0 to 1.2.0.');
    });

    test('a success answer of an unexpected shape still reports the install and reloads the list', async () => {
        const getAvailableWidgets = rstest.fn(() => ({ widgets: [] }));
        registerMocks(pb.services.SceneManagementService, { getAvailableWidgets });
        stubUpload(200, { ...INSTALLED, outcome: 'replaced' });
        renderPage();
        await flush();
        const loadsBefore = getAvailableWidgets.mock.calls.length;

        await choose(new File(['nar'], 'hello.nar'));
        await flush();

        expect(document.body.textContent).toContain('The widget package was installed.');
        expect(document.body.textContent).not.toContain('Failed to install');
        expect(getAvailableWidgets.mock.calls.length).toBe(loadsBefore + 1);
    });

    test('a rebuilt package at the same version is reported as reinstalled', async () => {
        stubUpload(200, { ...INSTALLED, outcome: 'reinstalled' });
        renderPage();
        await flush();

        await choose(new File(['nar'], 'hello.nar'));
        await flush();

        expect(document.body.textContent).toContain('Hello 1.2.0 was reinstalled.');
    });

    test('a repeat of the installed package is reported as already installed', async () => {
        stubUpload(200, { ...INSTALLED, outcome: 'already_installed' });
        renderPage();
        await flush();

        await choose(new File(['nar'], 'hello.nar'));
        await flush();

        expect(document.body.textContent).toContain('Hello 1.2.0 was already installed.');
    });

    test('leaving the page while an install runs asks first', async () => {
        const answer = deferred<Response>();
        globalThis.fetch = ((input: RequestInfo | URL, init?: RequestInit) =>
            input === URLS.api.installWidgetPackage ? answer : REAL_FETCH(input, init)) as typeof globalThis.fetch;
        const leave = (): boolean => !window.dispatchEvent(new Event('beforeunload', { cancelable: true }));
        renderPage();
        await flush();

        await choose(new File(['nar'], 'hello.nar'));
        await flush();
        expect(leave()).toBe(true);

        await answer.resolve(new Response(JSON.stringify(INSTALLED), { status: 200 }));
        await flush();
        expect(leave()).toBe(false);
    });

    test('the dialog shows the install in progress and cannot be dismissed until it answers', async () => {
        const answer = deferred<Response>();
        globalThis.fetch = ((input: RequestInfo | URL, init?: RequestInit) =>
            input === URLS.api.installWidgetPackage ? answer : REAL_FETCH(input, init)) as typeof globalThis.fetch;
        renderPage();
        await flush();

        await choose(new File(['nar'], 'hello.nar'));
        await flush();

        const modal = elementById(MODAL_ID);
        expect(modal.textContent).toContain('Installing…');
        expect(within(modal).getByRole('button', { name: 'Cancel' }).hasAttribute('disabled')).toBe(true);
        fireEvent.click(within(modal).getByRole('button', { name: /close/i }));
        fireEvent.keyDown(modal, { key: 'Escape' });
        await flush();
        expect(document.getElementById(MODAL_ID)).not.toBeNull();

        await answer.resolve(new Response(JSON.stringify(INSTALLED), { status: 200 }));
        await flush();

        expect(document.getElementById(MODAL_ID)).toBeNull();
        expect(document.body.textContent).toContain('Hello 1.2.0 can now be added to a scene.');
    });

    test('an install the device does not answer in time may still finish', async () => {
        const deadline = new AbortController();
        const timeout = rstest.spyOn(AbortSignal, 'timeout').mockReturnValue(deadline.signal);
        globalThis.fetch = ((input: RequestInfo | URL, init?: RequestInit) =>
            input === URLS.api.installWidgetPackage
                ? new Promise<Response>((_, reject) => {
                      init?.signal?.addEventListener('abort', () => reject(init.signal?.reason));
                  })
                : REAL_FETCH(input, init)) as typeof globalThis.fetch;
        try {
            renderPage();
            await flush();

            await choose(new File(['nar'], 'slow.nar'));
            await flush();
            deadline.abort(new DOMException('signal timed out', 'TimeoutError'));
            await flush();

            expect(document.body.textContent).toContain('The install may still finish');
            expect(document.getElementById(MODAL_ID)).toBeNull();
        } finally {
            timeout.mockRestore();
        }
    });

    test('the upload asks for its errors in the language the page speaks', async () => {
        setRequestLanguage('en-XA');
        const upload = stubUpload(400, { error: 'refused' });
        renderPage();
        await flush();

        await choose(new File(['nar'], 'broken.nar'));
        await flush();

        const [init] = upload.mock.lastCall ?? [];
        expect((init as RequestInit).headers).toMatchObject({ 'Accept-Language': 'en-XA' });
    });

    test('a rejected package shows the backend reason and leaves the list alone', async () => {
        const getAvailableWidgets = rstest.fn(() => ({ widgets: [] }));
        registerMocks(pb.services.SceneManagementService, { getAvailableWidgets });
        stubUpload(400, { error: 'manifest.json is invalid: missing field `name`' });
        renderPage();
        await flush();
        const loadsBefore = getAvailableWidgets.mock.calls.length;

        await choose(new File(['nar'], 'broken.nar'));
        await flush();

        expect(document.body.textContent).toContain('manifest.json is invalid: missing field `name`');
        expect(getAvailableWidgets.mock.calls.length).toBe(loadsBefore);
    });

    /** The device answering the session check the upload's 401 provokes. */
    function answerSessionCheck(isAuthenticated: boolean): ReturnType<typeof rstest.fn> {
        const check = rstest.fn(() => ({ value: isAuthenticated }));
        registerMocks(pb.services.AuthenticationService, { isAuthenticated: check });
        registerMocks(pb.services.SystemService, {
            getTimezoneList: () => ({ timezones: [] }),
            hasPassword: () => ({ value: true }),
        });
        rstest.spyOn(store, 'loadFormats').mockResolvedValue();
        return check;
    }

    test('an expired session is checked again and, found lost, raises no toast', async () => {
        const check = answerSessionCheck(false);
        stubUpload(401, { error: 'no session' });
        renderPage();
        await flush();

        await choose(new File(['nar'], 'hello.nar'));
        await flush();

        expect(check).toHaveBeenCalledTimes(1);
        expect(document.body.textContent).not.toContain('no session');
    });

    test('a 401 closes the dialog before the session check answers', async () => {
        registerMocks(pb.services.AuthenticationService, {
            isAuthenticated: ({ conf }) => {
                conf({ delay: 30 });
                return { value: false };
            },
        });
        stubUpload(401, { error: 'no session' });
        renderPage();
        await flush();

        await choose(new File(['nar'], 'hello.nar'));
        await flush();
        expect(document.getElementById(MODAL_ID), 'closed while the check is pending').toBeNull();
        expect(unloadGuard.isEnabled, 'nothing to guard while the check is pending').toBe(false);

        // The check answers, so no recheck outlives the test.
        await flush(30);
    });

    test('a second upload begun while the check runs keeps its dialog', async () => {
        registerMocks(pb.services.AuthenticationService, {
            isAuthenticated: ({ conf }) => {
                conf({ delay: 300 });
                return { value: false };
            },
        });
        // The first upload is refused at once; the second hangs until the test lets it finish.
        const secondUpload = deferred<Response>();
        let uploads = 0;
        globalThis.fetch = ((input: RequestInfo | URL, init?: RequestInit) => {
            if (input !== URLS.api.installWidgetPackage) return REAL_FETCH(input, init);
            uploads += 1;
            return uploads === 1
                ? Promise.resolve(new Response(JSON.stringify({ error: 'no session' }), { status: 401 }))
                : secondUpload;
        }) as typeof globalThis.fetch;
        renderPage();
        await flush();

        await choose(new File(['nar'], 'hello.nar'));
        await flush();
        expect(document.getElementById(MODAL_ID), 'the first upload closed its dialog').toBeNull();
        await choose(new File(['nar'], 'again.nar'));
        const sessionBefore = store.state.sessionInfo;
        await flush(300);

        expect(uploads).toBe(2);
        expect(store.state.sessionInfo, 'the check has answered').not.toBe(sessionBefore);
        expect(document.getElementById(MODAL_ID), 'the second upload is still installing').not.toBeNull();
        expect(elementById(MODAL_ID).textContent).toContain('Installing…');

        await secondUpload.resolve(new Response(JSON.stringify({}), { status: 200 }));
        await flush();
        expect(document.getElementById(MODAL_ID)).toBeNull();
    });

    test('a session another tab renewed shows the failed install', async () => {
        answerSessionCheck(true);
        stubUpload(401, {});
        renderPage();
        await flush();

        await choose(new File(['nar'], 'hello.nar'));
        await flush();

        expect(document.body.textContent).toContain('Failed to install the widget package!');
    });

    test('a backend reason quoting markup is shown as text', async () => {
        stubUpload(400, { error: 'package path <img src=x onerror=alert(1)> is invalid' });
        renderPage();
        await flush();

        await choose(new File(['nar'], 'broken.nar'));
        await flush();

        expect(document.body.textContent).toContain('package path <img src=x onerror=alert(1)> is invalid');
        expect(document.querySelector('img[src="x"]')).toBeNull();
    });

    test('a rejection reason stays up long enough to read', async () => {
        const showError = rstest.spyOn(toast, 'error');
        stubUpload(400, { error: 'manifest.json is invalid: missing field `name`' });
        try {
            renderPage();
            await flush();

            await choose(new File(['nar'], 'broken.nar'));
            await flush();

            const [, extra] = showError.mock.lastCall ?? [];
            expect(extra?.duration).toBeGreaterThan(3);
        } finally {
            showError.mockRestore();
        }
    });

    test('a body without a string reason falls back to the generic message', async () => {
        stubUpload(400, { error: { nested: 'object' } });
        renderPage();
        await flush();

        await choose(new File(['nar'], 'broken.nar'));
        await flush();

        expect(document.body.textContent).toContain('Failed to install the widget package!');
    });
});
