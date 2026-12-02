// Copyright (C) 2025  Braiins Systems s.r.o.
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

import { Component, createRef, Fragment, type ReactElement } from 'react';
import { debounce, escape, isPlainObject, once } from 'es-toolkit';
import { Helmet } from '@dr.pogodin/react-helmet';
import { type IntlShape, useIntl } from 'react-intl';
import { type NavigateFunction, useNavigate } from 'react-router';

// Libs
import * as fn from './fn';
import type { FormifiedParams, FormifiedValue, ParamsFormErrors } from './fn';
import { getID } from './const';
import { toast } from '@/lib/toast';
import { serial } from '@/lib/async';
import { listenDocumentEvent, unloadGuard } from '@/lib/dom';
import { setState, stopEventPropagation } from '@/lib/react';
import { Form, type iField } from '@/lib/form';
import { assertUnreachable } from '@/lib/ts';
import { uploads } from '@/lib/uploads';

// App
import * as pb from '@/proto';
import { getRequestLanguage } from '@/proto/transport';
import type { Capabilities } from '@/lib/system';
import { widgetPackageInstallable } from '@/lib/capabilities';
import { store, useStore } from '@/store';
import { URLS } from '@/constants';
import AppContext, { type AppContextType } from '@/context';

// Components
import { Button, Dropdown, OverflowMenu, Toggle } from '@/components';
import { MenuButton, MenuItem, Layer } from '@carbon/react';
import {
    CarouselHorizontal as IconCycle,
    ChevronDown as IconChevronDown,
    ChevronUp as IconChevronUp,
    Upload as IconUpload,
    type CarbonIconType,
} from '@carbon/react/icons';
import * as Comp from './components';

// Styles
import css from './DisplayList.scss';

const $ = getID('list').get;

// Monotonic source of unique ids for optimistic clone placeholders.
let optimisticCloneSeq = 0;

// The backend accepts no other type: one outside the CORS safelist makes a
// cross-site page preflight, which the device never answers.
const WIDGET_PACKAGE_CONTENT_TYPE = 'application/x-nix-archive';

// Comfortably past the backend's upload deadline and profile-lock wait;
// the build and activation after them have no bound of their own.
const INSTALL_WIDGET_PACKAGE_TIMEOUT_MS = 8 * 60 * 1000;
// Install failures explain themselves in a sentence or two,
// which the default 3 s takes away before it is read.
const INSTALL_WIDGET_PACKAGE_ERROR_SECONDS = 10;

type InstalledWidgetPackage = { display_name: string; version: string } & (
    | { outcome: 'installed' | 'reinstalled' | 'already_installed' }
    | { outcome: 'replaced'; previous_version: string }
);

function installedWidgetPackage(body: unknown): InstalledWidgetPackage | null {
    if (!isPlainObject(body)) return null;
    const { display_name, version, outcome, previous_version } = body;
    if (typeof display_name !== 'string' || typeof version !== 'string') return null;
    switch (outcome) {
        case 'installed':
        case 'reinstalled':
        case 'already_installed':
            return { display_name, version, outcome };
        case 'replaced':
            return typeof previous_version === 'string' ? { display_name, version, outcome, previous_version } : null;
        default:
            return null;
    }
}

// Once the device has the whole upload it installs regardless,
// so the dialog stays up while installing and a timeout is not a failure.
type PackageDialog = 'closed' | 'open' | 'installing';

type OpenDialogKind = null | 'scene-select' | 'manifest';

enum DialogCloseResult {
    Closed = 'closed',
    CleanupFailed = 'cleanup-failed',
}

interface ManifestFormState {
    manifest: null | pb.WidgetManifest;
    sceneID: string;
    widgetID: string;
    params: FormifiedParams;
    errors: null | ParamsFormErrors;
    isNewScene: boolean;
    // As the server sent them: the form's reading can refuse or reshape a stored value.
    originalParams: pb.FieldValues;
    originalCredentialBindings: Record<string, string>;
    editedBindings?: Record<string, string>;
    /** A preview left for the device since the dialog opened, so Cancel has something to restore. */
    previewWritten: boolean;
}

interface Props {
    intl: IntlShape;
    navigate: NavigateFunction;
    hardwareCapabilities: Capabilities;
}

interface State {
    isLoading: boolean;

    scenes: pb.Scene[];
    runningWidgets: null | { count: number; max: number };
    manifestWidgets: pb.WidgetManifest[];
    manifestLookup: pb.ManifestLookup;
    manifestsLoading: boolean;
    packageDialog: PackageDialog;
    timezones: pb.Timezone[];
    accounts: null | pb.Account[];
    credentialTypes: pb.CredentialTypeLookup;

    cycle: {
        isOpen: boolean;
        isMenuFlipped: boolean;
        isActive: boolean;
        defaultDurationSeconds: number;
        effect: pb.SceneCyclingTransition;
    };

    openDialogKind: OpenDialogKind;
    manifestForm: ManifestFormState;
}

const getInitialState = (): State => ({
    isLoading: false,

    scenes: [],
    runningWidgets: null,
    manifestWidgets: [],
    manifestLookup: new Map(),
    manifestsLoading: false,
    packageDialog: 'closed',
    timezones: [],
    accounts: null,
    credentialTypes: new Map(),

    cycle: {
        isOpen: false,
        isMenuFlipped: true,
        isActive: true,
        defaultDurationSeconds: 0,
        effect: pb.SceneCyclingTransition.SLIDE,
    },

    openDialogKind: null,
    manifestForm: {
        manifest: null,
        sceneID: '',
        widgetID: '',
        params: {},
        errors: null,
        isNewScene: false,
        originalParams: pb.create(pb.FieldValuesSchema),
        originalCredentialBindings: {},
        previewWritten: false,
    },
});

// A saved scene is no longer the dialog's to undo, so its session fields are dropped.
// `manifest` stays, or the modal would vanish instead of animating closed.
const endedManifestSession = (form: ManifestFormState): ManifestFormState => ({
    ...form,
    sceneID: '',
    widgetID: '',
    isNewScene: false,
    originalParams: pb.create(pb.FieldValuesSchema),
});

class View extends Component<Props, State> {
    readonly state = getInitialState();

    // Every scene write queues here, so none can overtake
    // a preview, Done or Cancel still in flight.
    #sceneWrites = serial();
    #sceneWrite<T>(call: (options: { timeoutMs: number }) => Promise<T>): Promise<T> {
        return this.#sceneWrites(async () => {
            try {
                return await call({ timeoutMs: fn.SCENE_WRITE_TIMEOUT_MS });
            } catch ($) {
                throw fn.explainTimeout(this.props.intl, $);
            }
        });
    }

    #cyclePopOverRef = createRef<null | HTMLDivElement>();
    #windowClickHandle = (e: PointerEvent): void => {
        const { cycle } = this.state;
        const clickTarget = e.target as HTMLElement;
        const catchTarget = this.#cyclePopOverRef.current as Maybe<HTMLElement>;

        if (!cycle.isOpen) return;
        if (!clickTarget || !catchTarget) return;
        if (catchTarget.contains(clickTarget)) return;

        this.#cycleDialogClose();
    };
    #windowClickUnsubscribe = (): void => {};
    #stopUploadsWatch: () => void = () => {};
    #previewHeld = false;

    componentDidMount() {
        const { unsubscribe } = listenDocumentEvent({ name: 'click', handler: this.#windowClickHandle });
        this.#windowClickUnsubscribe = unsubscribe;
        if (this.#headerRef.current) this.#headerResize.observe(this.#headerRef.current);
        void this.#loadMetadata();
        void this.#loadScenes();
        void this.#loadManifestWidgets();
        void this.#loadTimezones();
        void this.#loadAccounts();
        void this.#loadCredentialTypes();
        this.#stopUploadsWatch = uploads.subscribe(() => {
            // Only a preview the uploads held back: any other notification would write the widget with nothing changed.
            if (this.#previewHeld && this.state.openDialogKind === 'manifest') void this.#liveUpdateWidget();
        });
    }
    componentWillUnmount() {
        this.#windowClickUnsubscribe();
        this.#stopUploadsWatch();
        this.#headerResize.disconnect();
        pb.abort.all(this);

        // Every debounce this page owns, or it fires into a component that is gone:
        // the scene reload is a second long and outlives a quick navigation easily.
        this.#liveUpdateWidget.cancel();
        this.#loadScenesDebounced.cancel();
        this.#notifySuccessDebounced.cancel();
        this.#sceneListSetDurationSubmit.cancel();
    }

    #notifySuccessDebounced = debounce(toast.success, 1e3);
    #notifySceneAdded = () => {
        const { formatMessage } = this.props.intl;
        toast.success(formatMessage({ defaultMessage: 'Display widget has been successfully added.' }), {
            title: formatMessage({ defaultMessage: 'Display Widget Added' }),
        });
    };

    private abortLoadMetadata = pb.abort.get();
    #loadMetadata = async (): Promise<void> => {
        const { formatMessage } = this.props.intl;

        try {
            const { signal } = this.abortLoadMetadata.replace();
            const { sceneCycling } = await pb.rpc.scenes.getSceneCycling({}, { signal });
            this.setState(s => ({
                cycle: {
                    ...s.cycle,
                    effect: sceneCycling?.transition ?? s.cycle.effect,
                    isActive: sceneCycling?.automaticCyclingEnabled ?? s.cycle.isActive,
                    defaultDurationSeconds: sceneCycling?.automaticCyclingDefaultDurationSec ?? 0,
                },
            }));
        } catch ($) {
            if (pb.abort.is($)) return;
            const fallback = formatMessage({ defaultMessage: 'Failed to load scene cycling settings!' });
            toast.error(pb.collectAllErrorsAsFormattedList($, fallback));
        }
    };

    private abortLoadAccounts = pb.abort.get();
    #loadAccounts = async (options?: { timeoutMs: number }): Promise<void | pb.Account[]> => {
        const { formatMessage } = this.props.intl;

        try {
            const { signal } = this.abortLoadAccounts.replace();
            const { accounts } = await pb.rpc.accounts.getAllAccounts({}, { ...options, signal });
            this.setState({ accounts });
            return accounts;
        } catch ($) {
            if (pb.abort.is($)) return;
            const fallback = formatMessage({ defaultMessage: 'Failed to load accounts!' });
            toast.error(pb.collectAllErrorsAsFormattedList(fn.explainTimeout(this.props.intl, $), fallback));
        }
    };

    private abortLoadCredentialTypes = pb.abort.get();
    #loadCredentialTypes = async (): Promise<void> => {
        const { formatMessage } = this.props.intl;

        try {
            const { signal } = this.abortLoadCredentialTypes.replace();
            const { credentialTypes } = await pb.rpc.credentials.getCredentialTypes({}, { signal });
            this.setState({ credentialTypes: new Map(credentialTypes.map(t => [t.id, t])) });
        } catch ($) {
            if (pb.abort.is($)) return;
            const fallback = formatMessage({ defaultMessage: 'Failed to load credential types!' });
            toast.error(pb.collectAllErrorsAsFormattedList($, fallback));
        }
    };

    private abortManifestWidgetsLoad = pb.abort.get();
    #loadManifestWidgets = async (): Promise<void> => {
        this.setState({ manifestsLoading: true });
        try {
            const { signal } = this.abortManifestWidgetsLoad.replace();
            const { widgets: manifestWidgets } = await pb.rpc.scenes.getAvailableWidgets({}, { signal });
            const manifestLookup: pb.ManifestLookup = new Map(manifestWidgets.map(m => [m.uid, m]));
            this.setState({ manifestWidgets, manifestLookup, manifestsLoading: false });
        } catch ($) {
            if (pb.abort.is($)) return;
            this.setState({ manifestsLoading: false });
        }
    };

    private abortLoadTimezones = pb.abort.get();
    #loadTimezones = async (): Promise<void> => {
        try {
            const { signal } = this.abortLoadTimezones.replace();
            const { timezones } = await pb.rpc.sys.getTimezoneList({}, { signal });
            this.setState({ timezones });
        } catch ($) {
            if (pb.abort.is($)) return;
            // Non-fatal: timezone-typed params will fall back to an empty picker.
        }
    };

    private abortLoadScenes = pb.abort.get();
    #loadScenes = async (): Promise<pb.Scene[]> => {
        await setState(this, { isLoading: true });

        try {
            const { signal } = this.abortLoadScenes.replace();
            const { scenes, runningWidgetCount, maxRunningWidgetCount } = await pb.rpc.scenes.getScenes({}, { signal });
            this.setState({
                isLoading: false,
                scenes,
                runningWidgets: { count: runningWidgetCount, max: maxRunningWidgetCount },
            });
            return scenes;
        } catch ($) {
            if (pb.abort.is($)) return [];
        }

        return [];
    };
    #loadScenesDebounced = debounce(this.#loadScenes, 1e3);

    static contextType = AppContext;
    declare context: AppContextType;
    get #txt() {
        const { formatMessage } = this.props.intl;
        return {
            title: formatMessage({ defaultMessage: 'Display Widgets' }),
            on: formatMessage({ defaultMessage: 'On' }),
            off: formatMessage({ defaultMessage: 'Off' }),
            addNew: formatMessage({ defaultMessage: 'Add New' }),
            installPackage: formatMessage({ defaultMessage: 'Install Widget' }),
        };
    }

    // Unknown capacity is not a full one: until the first load answers, adding stays open.
    get #atCapacity(): boolean {
        const { runningWidgets } = this.state;
        if (runningWidgets === null || runningWidgets.max <= 0) return false;
        return runningWidgets.count >= runningWidgets.max;
    }

    // Carbon 1.115 keeps the first onRequestClose for Escape (its effect depends on `open` only),
    // so the dialog hiding its close button does not stop Escape.
    #closePackageModal = (): void => {
        if (this.state.packageDialog === 'open') this.setState({ packageDialog: 'closed' });
    };
    #installWidgetPackage = async (file: File): Promise<void> => {
        const { formatMessage } = this.props.intl;
        this.setState({ packageDialog: 'installing' });
        const releaseUnloadGuard = unloadGuard.enable();

        // A dialog opened after this upload's is not this one's to close.
        const settle = once((): void => {
            releaseUnloadGuard();
            this.setState({ packageDialog: 'closed' });
        });

        try {
            const response = await fetch(URLS.api.installWidgetPackage, {
                method: 'POST',
                headers: {
                    'Content-Type': WIDGET_PACKAGE_CONTENT_TYPE,
                    'Accept-Language': getRequestLanguage(),
                },
                body: file,
                credentials: 'same-origin',
                signal: AbortSignal.timeout(INSTALL_WIDGET_PACKAGE_TIMEOUT_MS),
            });
            const body: unknown = await response.json().catch(() => null);

            if (response.status === 401) {
                // The upload is over, so nothing waits on the session check with the dialog up.
                settle();

                // A lost session leaves the page;
                // a renewed one shows the failure below.
                await store.recheckSession();
                if (!store.state.sessionInfo.isAuthenticated) return;
            }
            if (!response.ok) {
                // Toast messages are rendered as HTML; the reason can quote package-controlled text.
                const error = isPlainObject(body) && typeof body.error === 'string' ? escape(body.error) : '';
                toast.error(error || formatMessage({ defaultMessage: 'Failed to install the widget package!' }), {
                    duration: INSTALL_WIDGET_PACKAGE_ERROR_SECONDS,
                });
                return;
            }

            const installed = installedWidgetPackage(body);
            toast.success(
                installed
                    ? this.#packageInstalledMessage(installed)
                    : formatMessage({ defaultMessage: 'The widget package was installed.' }),
                { title: formatMessage({ defaultMessage: 'Widget Package Installed' }) },
            );
            void this.#loadManifestWidgets();
        } catch (error) {
            const timedOut = error instanceof DOMException && error.name === 'TimeoutError';
            toast.error(
                timedOut
                    ? formatMessage({
                          defaultMessage:
                              'The device did not answer in time. The install may still finish; check the widget list in a moment.',
                      })
                    : formatMessage({ defaultMessage: 'Failed to install the widget package!' }),
                { duration: INSTALL_WIDGET_PACKAGE_ERROR_SECONDS },
            );
        } finally {
            settle();
        }
    };
    #packageInstalledMessage(installed: InstalledWidgetPackage): string {
        const { formatMessage } = this.props.intl;
        // The message is rendered as HTML and these values come from the package.
        const name = escape(installed.display_name);
        const version = escape(installed.version);
        const { outcome } = installed;
        switch (outcome) {
            case 'installed':
                return formatMessage(
                    { defaultMessage: '{name} {version} can now be added to a scene.' },
                    { name, version },
                );
            case 'replaced':
                return formatMessage(
                    { defaultMessage: '{name} was upgraded from {previous} to {version}.' },
                    { name, version, previous: escape(installed.previous_version) },
                );
            case 'reinstalled':
                return formatMessage({ defaultMessage: '{name} {version} was reinstalled.' }, { name, version });
            case 'already_installed':
                return formatMessage({ defaultMessage: '{name} {version} was already installed.' }, { name, version });
            default:
                return assertUnreachable(outcome, 'widget install outcome');
        }
    }

    #sceneAddChooseKind = (): void => {
        this.setState({ openDialogKind: 'scene-select' }, () => {
            void this.#loadManifestWidgets();
        });
    };

    // A scene outlives the add that created it, holding a running
    // widget slot, so whatever fails afterwards has to take it back down.
    #discardOrphanScene = async (sceneID: null | string): Promise<void> => {
        if (!sceneID) return;
        const { formatMessage } = this.props.intl;

        try {
            await this.#sceneWrite(options => pb.rpc.scenes.removeScene({ value: sceneID }, options));
            this.#loadScenesDebounced();
        } catch ($) {
            toast.error(
                pb.collectAllErrorsAsFormattedList($, formatMessage({ defaultMessage: 'Failed to remove scene!' })),
            );
        }
    };

    #sceneAddFullscreenManifest = async (manifest: pb.WidgetManifest): Promise<void> => {
        const { formatMessage } = this.props.intl;

        // The scene is created before its widget can be read back,
        // so this handler owns it until the dialog takes over.
        let orphanSceneID: null | string = null;

        try {
            const { value: sceneID } = await this.#sceneWrite(options =>
                pb.rpc.scenes.addFullscreenScene(
                    {
                        config: {
                            widgetUid: manifest.uid,
                            params: pb.create(pb.FieldValuesSchema, { fields: {} }),
                        },
                    },
                    options,
                ),
            );
            orphanSceneID = sceneID;

            const { scene } = await pb.rpc.scenes.getScene({ value: sceneID });
            const widget = scene?.kind.case === 'fullscreen' ? scene.kind.value.widget : undefined;

            if (!widget) {
                this.setState({ openDialogKind: null });
                toast.error(formatMessage({ defaultMessage: 'Failed to add manifest widget!' }));
                await this.#discardOrphanScene(orphanSceneID);
                return;
            }

            this.#notifySceneAdded();

            const params = fn.widgetParamsToFormifiedState(manifest, widget.config?.params);

            // Cancelling the dialog runs its own `isNewScene` cleanup from here on.
            orphanSceneID = null;
            this.setState(
                {
                    openDialogKind: 'manifest',
                    manifestForm: {
                        manifest,
                        sceneID,
                        widgetID: widget.id,
                        params,
                        errors: null,
                        isNewScene: true,
                        originalParams: pb.create(pb.FieldValuesSchema),
                        originalCredentialBindings: {},
                        previewWritten: false,
                    },
                },
                () => this.#previewOpen(sceneID),
            );
            this.#loadScenesDebounced();
        } catch ($) {
            // Neither call above carries a client abort signal,
            // so Canceled is a server failure to be shown and cleaned up like any other.
            let msg = fn.runningWidgetLimitErrorMessage(this.props.intl, $);
            msg ||= pb.collectAllErrorsAsFormattedList(
                $,
                formatMessage({ defaultMessage: 'Failed to add manifest widget!' }),
            );

            this.setState({ openDialogKind: null });
            toast.error(msg);
            await this.#discardOrphanScene(orphanSceneID);
        }
    };

    #sceneAddCombined = async (): Promise<void> => {
        const { navigate, intl } = this.props;

        try {
            const response = await this.#sceneWrite(options => pb.rpc.scenes.addCombinedScene({}, options));
            navigate(URLS.pages.display.combined.getHref(response.value), { replace: false });
            toast.success(
                intl.formatMessage({
                    defaultMessage: 'Combined scene has been successfully added.',
                    description: 'Toast message after adding a new, still empty combined scene to the display',
                }),
                {
                    title: intl.formatMessage({
                        defaultMessage: 'Combined Scene Added',
                        description: 'Toast title after adding a new, still empty combined scene to the display',
                    }),
                },
            );
        } catch ($) {
            toast.error(
                pb.collectAllErrorsAsFormattedList($, intl.formatMessage({ defaultMessage: 'Failed to add scene!' })),
            );
        }
    };

    // The picker opens no session, so closing it must not run session cleanup.
    #pickerClose = (): void => {
        this.setState({ openDialogKind: null });
    };

    #openDialogCancel = async (): Promise<DialogCloseResult> => {
        const { formatMessage } = this.props.intl;
        const { manifestForm } = this.state;
        const { sceneID, widgetID, manifest, originalParams, isNewScene, previewWritten } = manifestForm;
        this.#stopPreview();
        this.abortPreview.abort();
        this.#loadScenesDebounced();
        this.setState({ openDialogKind: null });

        // Cleanup has no client abort signal, so Canceled is a server failure that must be shown.
        if (isNewScene && sceneID) {
            try {
                await this.#sceneWrite(options => pb.rpc.scenes.removeScene({ value: sceneID }, options));
                this.#loadScenesDebounced();
            } catch ($) {
                toast.error(
                    pb.collectAllErrorsAsFormattedList($, formatMessage({ defaultMessage: 'Failed to remove scene!' })),
                );
                return DialogCloseResult.CleanupFailed;
            }
            return DialogCloseResult.Closed;
        }

        if (!manifest || !widgetID || !sceneID || !previewWritten) return DialogCloseResult.Closed;
        const credentialBindings = this.#credentialBindingsFor('cancel');
        try {
            await this.#sceneWrite(async options =>
                pb.rpc.scenes.updateWidget(
                    {
                        id: widgetID,
                        sceneId: sceneID,
                        position: { row: 0, col: 0 },
                        size: pb.WidgetSize.FULL,
                        params: fn.fitStoredParams(this.props.intl, manifest, originalParams),
                        credentialBindings: await this.#withoutDeletedAccounts(credentialBindings, options),
                    },
                    options,
                ),
            );
        } catch ($) {
            toast.error(
                pb.collectAllErrorsAsFormattedList($, formatMessage({ defaultMessage: 'Failed to revert widget!' })),
            );
            return DialogCloseResult.CleanupFailed;
        }
        return DialogCloseResult.Closed;
    };

    private abortPreview = pb.abort.get();
    #previewOpen = async (sceneId: string): Promise<void> => {
        const { formatMessage } = this.props.intl;
        let previewAccepted = false;

        try {
            const { signal } = this.abortPreview.replace();
            const stream = pb.rpc.scenes.previewScene({ value: sceneId }, { signal });
            for await (const _ of stream) {
                console.log('💗 Scene preview ping');
                if (!previewAccepted) {
                    previewAccepted = true;
                    this.#loadScenesDebounced();
                }
            }
        } catch ($) {
            if (pb.abort.is($)) return;
            if (this.state.manifestForm.sceneID !== sceneId) return;
            const msg = fn.runningWidgetLimitErrorMessage(this.props.intl, $);
            if (msg) {
                const closeResult = await this.#openDialogCancel();
                if (closeResult === DialogCloseResult.CleanupFailed) return;
                toast.error(msg);
                return;
            }
            if (!previewAccepted) {
                const closeResult = await this.#openDialogCancel();
                if (closeResult === DialogCloseResult.CleanupFailed) return;
            }
            toast.error(formatMessage({ defaultMessage: 'Display preview connection lost!' }));
        }
    };

    #credentialBindingsFor(write: fn.CredentialBindingsWrite) {
        const { manifest, originalCredentialBindings, editedBindings } = this.state.manifestForm;
        if (!manifest) return undefined;
        return fn.credentialBindingsFor(write, {
            manifest,
            accounts: this.state.accounts ?? [],
            original: originalCredentialBindings,
            edited: editedBindings,
        });
    }

    // An account deleted since the dialog opened is already unbound on the server,
    // and naming it again would fail the whole write, so the list is re-synced first.
    async #withoutDeletedAccounts(
        update: undefined | { bindings: Record<string, string> },
        options: { timeoutMs: number },
    ) {
        if (!update) return undefined;
        const accounts = (await this.#loadAccounts(options)) ?? this.state.accounts;
        if (!accounts) return update;
        return { bindings: fn.withoutDeletedAccounts(update.bindings, accounts) };
    }

    /** Call before the send, not on success: an aborted or timed-out write may still land. */
    #noteWriteSent(): void {
        this.setState(s => ({ manifestForm: { ...s.manifestForm, previewWritten: true } }));
    }

    /** Drops the pending preview and the one the uploads held back. */
    #stopPreview(): void {
        this.#liveUpdateWidget.cancel();
        this.#previewHeld = false;
    }

    #liveUpdateWidget = debounce(async (): Promise<void> => {
        const { manifestForm } = this.state;
        const { manifest, sceneID, widgetID, params, editedBindings } = manifestForm;
        if (!manifest || !widgetID) return;
        // Held back, the preview runs again once the uploads settle.
        this.#previewHeld = fn.uploadsPending(manifest, params);
        if (this.#previewHeld) return;
        const built = fn.buildFieldValues(this.props.intl, manifest, params);
        if (!built.ok) {
            this.setState(s => ({
                manifestForm: { ...s.manifestForm, errors: fn.withLocalErrors(built.errors, s.manifestForm.errors) },
            }));
            return;
        }
        // A reply about values the user has since changed would judge what is no longer on screen.
        const isCurrent = (form: typeof manifestForm) =>
            form.params === params && form.editedBindings === editedBindings;
        const scene = this.#getScene(sceneID);
        const widget = scene?.kind.case === 'fullscreen' ? scene.kind.value.widget : undefined;
        const credentialBindings = this.#credentialBindingsFor('preview');
        this.#noteWriteSent();
        try {
            await this.#sceneWrite(options =>
                pb.rpc.scenes.updateWidget(
                    {
                        id: widgetID,
                        sceneId: sceneID,
                        position: widget?.position ?? pb.create(pb.WidgetPositionSchema),
                        size: widget?.size ?? pb.WidgetSize.FULL,
                        params: built.value,
                        credentialBindings,
                    },
                    options,
                ),
            );
        } catch ($) {
            if (pb.abort.is($)) return;
            if (!isCurrent(this.state.manifestForm)) return;
            const { formatMessage } = this.props.intl;
            const errors = fn.mapManifestUpdateError($);
            this.setState(s => ({ manifestForm: { ...s.manifestForm, errors } }));

            const notices = fn.formNotices(errors, manifest);
            // No fallback while a field says why, as it would repeat on every pause in the typing.
            if (notices.length || !fn.hasFieldErrors(errors, manifest)) {
                const fallback = formatMessage({ defaultMessage: 'Failed to update widget!' });
                toast.error(pb.renderFieldErrorsAsList(notices) || fallback);
            }
            return;
        }
        this.setState(s => {
            if (!s.manifestForm.errors || !isCurrent(s.manifestForm)) return null;
            return { manifestForm: { ...s.manifestForm, errors: null } };
        });
    }, 300);

    #handleManifestParamChange = (key: string, value: FormifiedValue): void => {
        // A picture read or uploaded after Cancel or Done arrives from a form that is closed but still mounted.
        if (this.state.openDialogKind !== 'manifest') return;
        this.setState(
            s => {
                const def = s.manifestForm.manifest?.params.find(p => p.key === key);
                const errors = def
                    ? fn.revalidateField(this.props.intl, s.manifestForm.errors, def, value)
                    : fn.clearFieldError(s.manifestForm.errors, key);
                return {
                    manifestForm: {
                        ...s.manifestForm,
                        params: { ...s.manifestForm.params, [key]: value },
                        errors,
                    },
                };
            },
            () => this.#liveUpdateWidget(),
        );
    };

    #handleCredentialBindingChange = (slotKey: string, accountId: string): void => {
        this.setState(
            s => {
                const editedBindings = {
                    ...(s.manifestForm.editedBindings ?? s.manifestForm.originalCredentialBindings),
                };
                if (accountId) editedBindings[slotKey] = accountId;
                else delete editedBindings[slotKey];
                const errors = fn.clearSlotError(s.manifestForm.errors, slotKey);
                return { manifestForm: { ...s.manifestForm, editedBindings, errors } };
            },
            () => this.#liveUpdateWidget(),
        );
    };

    #handleManifestFormDone = async (): Promise<void> => {
        const { manifestForm } = this.state;
        const { manifest, sceneID, widgetID, params, editedBindings } = manifestForm;
        this.#stopPreview();

        if (!manifest || !widgetID) {
            this.setState({ openDialogKind: null });
            return;
        }

        const built = fn.buildFieldValues(this.props.intl, manifest, params);
        if (!built.ok) {
            this.setState(s => ({
                manifestForm: { ...s.manifestForm, errors: fn.withLocalErrors(built.errors, s.manifestForm.errors) },
            }));
            return;
        }

        const credentialBindings = this.#credentialBindingsFor('done');
        this.#noteWriteSent();
        try {
            const { formatMessage } = this.props.intl;
            const scene = this.#getScene(sceneID);
            const widget = scene?.kind.case === 'fullscreen' ? scene.kind.value.widget : undefined;

            await this.#sceneWrite(async options =>
                pb.rpc.scenes.updateWidget(
                    {
                        id: widgetID,
                        sceneId: sceneID,
                        position: widget?.position ?? pb.create(pb.WidgetPositionSchema),
                        size: widget?.size ?? pb.WidgetSize.FULL,
                        params: built.value,
                        credentialBindings: await this.#withoutDeletedAccounts(credentialBindings, options),
                    },
                    options,
                ),
            );

            toast.success(formatMessage({ defaultMessage: 'Widget updated!' }));
            this.abortPreview.abort();
            this.setState(s => ({ openDialogKind: null, manifestForm: endedManifestSession(s.manifestForm) }));
            this.#loadScenesDebounced();
        } catch ($) {
            if (pb.abort.is($)) return;
            const { formatMessage } = this.props.intl;
            const errors = fn.mapManifestUpdateError($);
            // Values the user changed since would wear the old ones' errors, though the toast still says it failed.
            this.setState(s =>
                s.manifestForm.params === params && s.manifestForm.editedBindings === editedBindings
                    ? { manifestForm: { ...s.manifestForm, errors } }
                    : null,
            );

            const notices = fn.saveNotices(errors, manifest);
            if (notices.length || !fn.hasFieldErrors(errors, manifest)) {
                const fallback = formatMessage({ defaultMessage: 'Failed to update widget!' });
                toast.error(pb.renderFieldErrorsAsList(notices) || fallback);
            }
        }
    };

    #sceneAddRender = (): ReactElement => {
        const { openDialogKind } = this.state;

        const fullscreenWidgets = this.state.manifestWidgets.filter(m => m.supportedSizes.includes(pb.WidgetSize.FULL));

        return (
            <Fragment>
                <Comp.FormSceneSelect
                    isOpen={openDialogKind === 'scene-select'}
                    onClose={this.#pickerClose}
                    onManifestSelection={this.#sceneAddFullscreenManifest}
                    manifestWidgets={fullscreenWidgets}
                    isLoading={this.state.manifestsLoading}
                />

                <Comp.FormWidgetManifest
                    isOpen={openDialogKind === 'manifest'}
                    onSave={this.#handleManifestFormDone}
                    onCancel={this.#openDialogCancel}
                    manifest={this.state.manifestForm.manifest}
                    params={this.state.manifestForm.params}
                    errors={this.state.manifestForm.errors}
                    onParamChange={this.#handleManifestParamChange}
                    timezones={this.state.timezones}
                    accounts={this.state.accounts}
                    credentialTypes={this.state.credentialTypes}
                    credentialBindings={
                        this.state.manifestForm.editedBindings ?? this.state.manifestForm.originalCredentialBindings
                    }
                    onCredentialBindingChange={this.#handleCredentialBindingChange}
                />
            </Fragment>
        );
    };

    //
    // Scene list handlers
    //

    #getScene = (id: string): null | pb.Scene => {
        return this.state.scenes.find(x => x.id === id) ?? null;
    };

    #sceneListMove = async (
        scenes: pb.Scene[],
        move: {
            id: string;
            from: number;
            into: number;
        },
    ): Promise<void> => {
        const { formatMessage } = this.props.intl;

        try {
            // Optimistic update first
            this.setState({ scenes });

            await this.#sceneWrite(options =>
                pb.rpc.scenes.moveScene(
                    pb.create(pb.MoveSceneRequestSchema, {
                        id: move.id,
                        index: move.into,
                    }),
                    options,
                ),
            );
            toast.success(formatMessage({ defaultMessage: 'Widget moved!' }));
        } catch ($) {
            toast.error(
                pb.collectAllErrorsAsFormattedList($, formatMessage({ defaultMessage: 'Failed to move widget!' })),
            );
        }

        this.#loadScenesDebounced();
    };

    /**
     * This just stores the value to local state and fires of a debounced handler to submit to the backend.
     * This one is split off like that because this values can be changed very quickly by the user by clicking on +/- buttons.
     */
    #sceneListSetDurationLocal = async (id: string, value: string): Promise<void> => {
        const cycleDurationSec: undefined | number = value === '' ? undefined : Number.parseInt(value, 10);

        // Optimistic update first
        this.setState(s => ({ scenes: s.scenes.map(x => (x.id === id ? { ...x, cycleDurationSec } : x)) }));

        // Skip submit when the value violates the proto's >= 1 contract.
        // The input already flags this visually via Carbon's min=1 constraint;
        // no point spamming the backend with rejections.
        if (cycleDurationSec !== undefined && (Number.isNaN(cycleDurationSec) || cycleDurationSec < 1)) {
            return;
        }

        this.#sceneListSetDurationSubmit(id, cycleDurationSec);
    };
    #sceneListSetDurationSubmit = debounce(async (id: string, valueSeconds: undefined | number): Promise<void> => {
        const { formatMessage } = this.props.intl;

        try {
            const enabled: boolean = this.#getScene(id)?.enabled ?? true;
            await this.#sceneWrite(options =>
                pb.rpc.scenes.updateScene({ id, enabled, cycleDurationSec: valueSeconds }, options),
            );
            this.#notifySuccessDebounced(formatMessage({ defaultMessage: 'Widget duration updated!' }));
        } catch ($) {
            const fallback = formatMessage({ defaultMessage: 'Failed to update widget duration! Please try again!' });
            toast.error(pb.collectAllErrorsAsFormattedList($, fallback));
        }
    }, 500);

    #sceneListSetEnabled = async (id: string, value: boolean): Promise<void> => {
        const { formatMessage } = this.props.intl;

        if (!value) {
            this.setState(s => ({
                scenes: s.scenes.map(x => (x.id === id ? { ...x, enabled: false } : x)),
            }));
        }

        try {
            const cycleDurationSec = this.#getScene(id)?.cycleDurationSec;
            await this.#sceneWrite(options =>
                pb.rpc.scenes.updateScene(
                    {
                        id,
                        enabled: value,
                        // This has to be sent since the RPC does not accept partial updates.
                        // If it's undefined, it means that the default value will be used.
                        cycleDurationSec,
                    },
                    options,
                ),
            );
            this.setState(s => ({
                scenes: s.scenes.map(x => (x.id === id ? { ...x, enabled: value } : x)),
            }));
        } catch ($) {
            let msg = fn.runningWidgetLimitErrorMessage(this.props.intl, $);
            msg ||= pb.collectAllErrorsAsFormattedList(
                $,
                formatMessage({ defaultMessage: 'Failed to update widget state!' }),
            );
            toast.error(msg);
        }

        this.#loadScenesDebounced();
    };

    #sceneListDelete = async (id: string): Promise<void> => {
        const { formatMessage } = this.props.intl;

        try {
            // Optimistic update first
            this.setState(s => ({ scenes: s.scenes.filter(x => x.id !== id) }));

            await this.#sceneWrite(options => pb.rpc.scenes.removeScene({ value: id }, options));
            toast.success(formatMessage({ defaultMessage: 'Widget deleted!' }));
        } catch ($) {
            toast.error(
                pb.collectAllErrorsAsFormattedList($, formatMessage({ defaultMessage: 'Failed to delete widget!' })),
            );
        }

        this.#loadScenesDebounced();
    };

    #sceneListClone = async (id: string): Promise<void> => {
        const { formatMessage } = this.props.intl;

        // Placeholder clone with a unique id (computed out here to keep the
        // updater pure); the debounced reload swaps in the real scene.
        optimisticCloneSeq += 1;
        const optimisticId = pb.optimisticSceneId(optimisticCloneSeq);

        try {
            this.setState(s => {
                const res: pb.Scene[] = [];

                s.scenes.forEach(x => {
                    res.push(x);
                    if (x.id === id) res.push({ ...x, id: optimisticId });
                });

                return { scenes: res };
            });

            await this.#sceneWrite(options => pb.rpc.scenes.cloneScene({ value: id }, options));
            toast.success(formatMessage({ defaultMessage: 'Widget cloned!' }));
        } catch ($) {
            this.setState(s => ({ scenes: s.scenes.filter(scene => scene.id !== optimisticId) }));

            let msg = fn.runningWidgetLimitErrorMessage(this.props.intl, $);
            msg ||= pb.collectAllErrorsAsFormattedList(
                $,
                formatMessage({ defaultMessage: 'Failed to clone the widget!' }),
            );
            toast.error(msg);
        }

        this.#loadScenesDebounced();
    };

    #sceneListEdit = (id: string): void => {
        const { navigate } = this.props;
        const { formatMessage } = this.props.intl;
        const scene = this.#getScene(id);
        const kind = scene?.kind;

        switch (kind?.case) {
            case null:
            case undefined:
                return;

            case 'combined':
                navigate(URLS.pages.display.combined.getHref(id), { replace: false });
                return;

            case 'fullscreen': {
                const widget = kind.value.widget;
                const widgetUid = widget?.config?.widgetUid;
                if (!widgetUid) {
                    toast.error(formatMessage({ defaultMessage: 'Scene has no widget configured.' }));
                    return;
                }

                const manifest = this.state.manifestLookup.get(widgetUid);
                if (!manifest) {
                    toast.error(
                        formatMessage({ defaultMessage: 'Unknown widget type — no matching manifest installed.' }),
                    );
                    return;
                }

                const params = fn.widgetParamsToFormifiedState(manifest, widget.config?.params);
                const bindings = widget.config?.credentialBindings?.bindings ?? {};

                this.setState(
                    {
                        openDialogKind: 'manifest',
                        manifestForm: {
                            manifest,
                            sceneID: id,
                            widgetID: widget.id,
                            params,
                            errors: null,
                            isNewScene: false,
                            originalParams: widget.config?.params ?? pb.create(pb.FieldValuesSchema),
                            originalCredentialBindings: { ...bindings },
                            previewWritten: false,
                        },
                    },
                    () => this.#previewOpen(id),
                );
                return;
            }
        }
    };

    //
    // /Scene list handlers
    //

    //
    // Cycle Settings
    //

    #cycleDialogToggle = (open: boolean): void => this.setState(s => ({ cycle: { ...s.cycle, isOpen: open } }));
    #headerRef = createRef<HTMLElement>();
    // A header stacked into a column holds the menu at the start of the row,
    // where it unfolds rightwards rather than flipped to the left.
    #isMenuFlipped = (): boolean => {
        const header = this.#headerRef.current;
        return header === null || getComputedStyle(header).flexDirection !== 'column';
    };
    // The header restacks when the window crosses its breakpoint, an open menu included.
    #headerResize = new ResizeObserver(() => {
        const isMenuFlipped = this.#isMenuFlipped();
        if (isMenuFlipped !== this.state.cycle.isMenuFlipped) {
            this.setState(s => ({ cycle: { ...s.cycle, isMenuFlipped } }));
        }
    });
    #cycleDialogOpen = (): void => {
        this.setState(s => ({ cycle: { ...s.cycle, isOpen: true, isMenuFlipped: this.#isMenuFlipped() } }));
    };
    #cycleDialogClose = (): void => this.#cycleDialogToggle(false);

    private abortCycleSubmit = pb.abort.get();
    #cycleDialogSubmit = async (): Promise<void> => {
        const { formatMessage } = this.props.intl;
        const { cycle } = this.state;

        try {
            const { signal } = this.abortCycleSubmit.replace();
            await pb.rpc.scenes.setSceneCycling(
                pb.create(pb.SetSceneCyclingRequestSchema, {
                    sceneCycling: {
                        automaticCyclingEnabled: cycle.isActive,
                        automaticCyclingDefaultDurationSec: cycle.defaultDurationSeconds,
                        transition: cycle.effect,
                    },
                }),
                { signal },
            );
            toast.success(formatMessage({ defaultMessage: 'Widget cycling settings updated!' }));
        } catch ($) {
            if (pb.abort.is($)) return;

            const fallback = formatMessage({ defaultMessage: 'Failed to update widget cycling settings!' });
            toast.error(pb.collectAllErrorsAsFormattedList($, fallback));
        } finally {
            this.#loadScenesDebounced();
        }
    };

    #cycleChangeActive = (): void => {
        this.setState(s => ({ cycle: { ...s.cycle, isActive: !s.cycle.isActive } }), this.#cycleDialogSubmit);
    };
    #cycleChangeDuration = (value: number): void => {
        this.setState(s => ({ cycle: { ...s.cycle, defaultDurationSeconds: value } }), this.#cycleDialogSubmit);
    };
    #cycleChangeEffect = (value: pb.SceneCyclingTransition): void => {
        this.setState(s => ({ cycle: { ...s.cycle, effect: value } }), this.#cycleDialogSubmit);
    };

    //
    // /Cycle Settings
    //

    #headerRender = (): ReactElement => {
        const { intl } = this.props;
        const { formatMessage } = intl;

        const { cycle } = this.state;
        const txt = this.#txt;

        const cycleToggleText: string = formatMessage(
            { defaultMessage: 'Widget cycling: {status}' },
            { status: cycle.isActive ? txt.on : txt.off },
        );

        return (
            <div className={css.headerControls}>
                {widgetPackageInstallable(this.props.hardwareCapabilities) && (
                    <>
                        <Button
                            id={$('install-widget-package')}
                            kind="secondary"
                            renderIcon={IconUpload}
                            onClick={() => this.setState({ packageDialog: 'open' })}
                            children={txt.installPackage}
                        />
                        {/* Mounted per opening, so a cancelled pick does not come back. */}
                        {this.state.packageDialog !== 'closed' && (
                            <Comp.InstallWidgetPackageModal
                                id={$('install-widget-package-modal')}
                                installing={this.state.packageDialog === 'installing'}
                                onClose={this.#closePackageModal}
                                onInstall={this.#installWidgetPackage}
                            />
                        )}
                    </>
                )}

                <ScreenCyclingConfigForm
                    cycle={{ value: cycle.isActive, onChange: this.#cycleChangeActive }}
                    duration={{
                        value: cycle.defaultDurationSeconds,
                        onChange: this.#cycleChangeDuration,
                    }}
                    transitionEffect={{ value: cycle.effect, onChange: this.#cycleChangeEffect }}
                    render={x => {
                        return (
                            <div className={css.screenCycleButtonWrapper}>
                                <OverflowMenu
                                    id={$('cycle-form-menu')}
                                    menuOptionsClass={css.screenCycleMenu}
                                    flipped={cycle.isMenuFlipped}
                                    focusTrap={false}
                                    direction="bottom"
                                    // Sadly we cannot remove this one because we get only three options:
                                    // - leave it on default → "Options"
                                    // - supply our own text
                                    // - get an empty tooltip when giving it an empty string
                                    iconDescription={cycleToggleText}
                                    onOpen={this.#cycleDialogOpen}
                                    onClose={this.#cycleDialogClose}
                                    open={cycle.isOpen}
                                    renderIcon={() => {
                                        const ToggleIcon: CarbonIconType = cycle.isOpen
                                            ? IconChevronUp
                                            : IconChevronDown;

                                        return (
                                            <div className={css.screenCycleButtonContent}>
                                                <IconCycle />
                                                <span children={cycleToggleText} />
                                                <ToggleIcon className={css.chevron} />
                                            </div>
                                        );
                                    }}
                                    selectorPrimaryFocus="input,button,select"
                                    size="sm"
                                    children={<MenuPanel children={x.content} />}
                                />
                            </div>
                        );
                    }}
                />

                <MenuButton label={txt.addNew} kind="primary" id={$('add-scene')} disabled={this.#atCapacity}>
                    <MenuItem
                        id={$('add-fullscreen')}
                        label={formatMessage({ defaultMessage: 'Full Screen' })}
                        className={css.addMenuButton}
                        onClick={this.#sceneAddChooseKind}
                    />
                    <CombinedSceneMenuAction
                        id={$('add-combined')}
                        capabilities={this.props.hardwareCapabilities}
                        label={formatMessage({ defaultMessage: 'Combined Scene' })}
                        onClick={this.#sceneAddCombined}
                    />
                </MenuButton>
            </div>
        );
    };

    render() {
        const { intl } = this.props;
        const { scenes, cycle, runningWidgets } = this.state;

        return (
            <div className={css.root}>
                <Helmet title={this.#txt.title} />
                <header ref={this.#headerRef} className={css.header}>
                    <div className={css.headerLeft}>
                        <h1 className={css.title} children={this.#txt.title} />
                        <div
                            className={css.subtitle}
                            children={intl.formatMessage({
                                defaultMessage:
                                    'Configure the content displayed on your Deck. Enable, order, and set durations for each widget to control what’s shown.',
                            })}
                        />
                        {runningWidgets ? (
                            <div
                                id={$('capacity')}
                                className={css.capacity}
                                children={intl.formatMessage(
                                    { defaultMessage: 'Running widgets: {running} / {maximum}' },
                                    { running: runningWidgets.count, maximum: runningWidgets.max },
                                )}
                            />
                        ) : null}
                    </div>

                    {this.#headerRender()}
                </header>

                {runningWidgets ? <Comp.CapacityWarning className={css.capacityWarning} {...runningWidgets} /> : null}

                <main>
                    <Comp.SceneOverviewList
                        scenes={scenes}
                        manifests={this.state.manifestLookup}
                        onMove={this.#sceneListMove}
                        onEdit={this.#sceneListEdit}
                        onClone={this.#sceneListClone}
                        onDelete={this.#sceneListDelete}
                        onToggle={this.#sceneListSetEnabled}
                        onDurationChange={this.#sceneListSetDurationLocal}
                        cycleDefaultDuration={cycle.defaultDurationSeconds}
                        cycleEnabled={!!cycle.isActive}
                    />
                </main>

                {this.#sceneAddRender()}
            </div>
        );
    }
}

export function CombinedSceneMenuAction(props: {
    id?: string;
    capabilities: Capabilities;
    label: string;
    onClick: () => void;
}): null | ReactElement {
    if (!fn.combinedSceneAvailable(props.capabilities)) return null;
    return <MenuItem id={props.id} label={props.label} className={css.addMenuButton} onClick={props.onClick} />;
}

// `OverflowMenu` clones its child with menu-item props; taking only `children` drops them
// instead of letting `Layer` spread them onto its `div`.
function MenuPanel({ children }: { children: ReactNode }) {
    return <Layer level={1} children={children} />;
}

interface ScreenCyclingConfigFormProps {
    cycle: iField<boolean>;
    duration: iField<number>;
    transitionEffect: iField<pb.SceneCyclingTransition>;
    render(x: { title: string; content: ReactElement }): ReactElement;
}
function ScreenCyclingConfigForm(props: ScreenCyclingConfigFormProps): ReactElement {
    const { cycle, duration, transitionEffect, render } = props;
    const intl = useIntl();

    const { formatMessage } = intl;
    const txt = {
        enableCycling: formatMessage({ defaultMessage: 'Enable Screen Cycling' }),
        on: formatMessage({ defaultMessage: 'On' }),
        off: formatMessage({ defaultMessage: 'Off' }),

        defaultDuration: formatMessage({ defaultMessage: 'Default Display Duration' }),
        transitionEffect: formatMessage({ defaultMessage: 'Transition Effect' }),
        title: formatMessage({ defaultMessage: 'Screen Cycling' }),
    };

    const content = (
        <Form className={css.screenCycleForm} onClick={stopEventPropagation}>
            <Toggle
                id={$('cycle-active')}
                size="md"
                toggled={!!cycle.value}
                onToggle={cycle.onChange}
                labelText={txt.enableCycling}
                labelA={txt.off}
                labelB={txt.on}
            />

            <Dropdown<number>
                id={$('cycle-duration')}
                label={txt.defaultDuration}
                titleText={txt.defaultDuration}
                items={pb.sceneCycleDurationOptions}
                onChange={x => (x.selectedItem ? duration.onChange?.(x.selectedItem) : null)}
                selectedItem={duration.value ?? undefined}
                itemToString={x => pb.sceneCycleDurationToString(intl, x)}
                renderSelectedItem={x => pb.sceneCycleDurationToString(intl, x)}
            />

            <Dropdown<Exclude<pb.SceneCyclingTransition, 0>>
                id={$('cycle-transition-effect')}
                label={txt.transitionEffect}
                titleText={txt.transitionEffect}
                items={pb.sceneCyclingEffectOptions}
                onChange={x => (x.selectedItem ? transitionEffect.onChange?.(x.selectedItem) : null)}
                selectedItem={transitionEffect.value || undefined}
                itemToString={x => pb.sceneCyclingEffectToString(intl, x) ?? ''}
                renderSelectedItem={x => pb.sceneCyclingEffectToString(intl, x) ?? ''}
            />
        </Form>
    );

    return render({ title: txt.title, content });
}

export default function DisplayList() {
    const intl = useIntl();
    const navigate = useNavigate();
    const hardwareCapabilities = useStore(x => x.state.hardwareCapabilities);
    return <View intl={intl} navigate={navigate} hardwareCapabilities={hardwareCapabilities} />;
}
