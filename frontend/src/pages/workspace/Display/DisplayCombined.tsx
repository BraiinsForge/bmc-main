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

import { Component, type ReactElement, useEffect } from 'react';
import { Helmet } from '@dr.pogodin/react-helmet';
import { type IntlShape, useIntl } from 'react-intl';
import { debounce, cloneDeep } from 'es-toolkit';
import { useParams, useNavigate, type NavigateFunction } from 'react-router';

// Libs
import * as fn from './fn';
import type { FormifiedParams, FormifiedValue, ParamsFormErrors } from './fn';
import { getID } from './const';
import { toast } from '@/lib/toast';
import { delay, serial } from '@/lib/async';
import { setState } from '@/lib/react';
import { uploads } from '@/lib/uploads';

// App
import * as pb from '@/proto';
import type { Capabilities } from '@/lib/system';
import { useStore } from '@/store';
import { URLS } from '@/constants';
import AppContext, { type AppContextType } from '@/context';

// Components
import * as Comp from './components';
import { ButtonGroup, Button } from '@/components';
import { ChevronLeft as IconChevronLeft } from '@carbon/react/icons';

// Styles
import css from './DisplayCombined.scss';

type OpenDialogKind = null | 'scene-select' | 'manifest';

type CombinedSize = Exclude<pb.WidgetSize, pb.WidgetSize.UNSPECIFIED>;

interface ManifestFormState {
    manifest: null | pb.WidgetManifest;
    widgetID: string;
    params: FormifiedParams;
    errors: null | ParamsFormErrors;
    size: pb.WidgetSize;
    sizeOptions: CombinedSize[];
    position: pb.WidgetPosition;
    // What the widget looked like when the dialog opened: what a cancel restores,
    // and — since a size change relocates the widget — what a resize fits around.
    undo: {
        // As the server sent them: the form's reading can refuse or reshape a stored value.
        params: pb.FieldValues;
        size: pb.WidgetSize;
        position: pb.WidgetPosition;
        credentialBindings: Record<string, string>;
    };
    isNewWidget: boolean;
    editedBindings?: Record<string, string>;
    /** A preview left for the device since the dialog opened, so Cancel has something to restore. */
    previewWritten: boolean;
}

const noUndo = (): ManifestFormState['undo'] => ({
    params: pb.create(pb.FieldValuesSchema),
    size: pb.WidgetSize.UNSPECIFIED,
    position: pb.create(pb.WidgetPositionSchema),
    credentialBindings: {},
});

interface Props {
    navigate: NavigateFunction;
    intl: IntlShape;
    sceneId: string;
    hardwareCapabilities: Capabilities;
}

interface State {
    isLoading: boolean;
    previewRejected: boolean;

    manifestWidgets: pb.WidgetManifest[];
    manifestLookup: pb.ManifestLookup;
    manifestsLoading: boolean;
    scene: null | pb.Scene;
    runningWidgets: null | { count: number; max: number };
    timezones: pb.Timezone[];
    accounts: null | pb.Account[];
    credentialTypes: pb.CredentialTypeLookup;

    openDialogKind: OpenDialogKind;
    addPosition: null | pb.WidgetPosition;
    manifestForm: ManifestFormState;
}

const getInitialState = (): State => ({
    isLoading: false,
    previewRejected: false,
    manifestWidgets: [],
    manifestLookup: new Map(),
    manifestsLoading: false,
    scene: null,
    runningWidgets: null,
    timezones: [],
    accounts: null,
    credentialTypes: new Map(),
    openDialogKind: null,
    addPosition: null,
    manifestForm: {
        manifest: null,
        widgetID: '',
        params: {},
        errors: null,
        size: pb.WidgetSize.SMALL,
        sizeOptions: [],
        position: pb.create(pb.WidgetPositionSchema),
        undo: noUndo(),
        isNewWidget: false,
        previewWritten: false,
    },
});

// A saved widget is no longer the dialog's to undo,
// so its session fields are dropped.
//
// `manifest` and the bindings on show stay, or the modal
// would change or vanish instead of animating closed.
const endedManifestSession = (form: ManifestFormState): ManifestFormState => ({
    ...form,
    widgetID: '',
    isNewWidget: false,
    undo: { ...noUndo(), credentialBindings: form.undo.credentialBindings },
});

const $ = getID('combined').get;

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

    static contextType = AppContext;
    declare context: AppContextType;

    get #txt() {
        const { formatMessage } = this.props.intl;
        return {
            title: formatMessage({ defaultMessage: 'Edit Combined Scene' }),
        };
    }

    #stopUploadsWatch: () => void = () => {};
    #previewHeld = false;

    componentDidMount() {
        void this.#loadScene();
        void this.#previewOpen();
        void this.#loadManifestWidgets();
        void this.#loadTimezones();
        void this.#loadAccounts();
        void this.#loadCredentialTypes();
        this.#stopUploadsWatch = uploads.subscribe(() => {
            // Only a preview the uploads held back: any other notification would write the widget with nothing changed.
            if (this.#previewHeld && this.state.openDialogKind === 'manifest') void this.#livePreviewWidget();
        });
    }
    componentWillUnmount() {
        this.#stopUploadsWatch();
        pb.abort.all(this);
        this.#livePreviewWidget.cancel();
        this.#loadSceneDebounced.cancel();
    }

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
            // Silently ignore — manifest widgets are optional
            this.setState({ manifestsLoading: false });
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
            toast.error(
                pb.collectAllErrorsAsFormattedList(
                    $,
                    formatMessage({ defaultMessage: 'Failed to load credential types!' }),
                ),
            );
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

    private abortLoadScene = pb.abort.get();
    #loadScene = async (): Promise<void | pb.Scene> => {
        const { sceneId, intl } = this.props;
        await setState(this, { isLoading: true });

        try {
            const { signal } = this.abortLoadScene.replace();
            const { scene, runningWidgetCount, maxRunningWidgetCount } = await pb.rpc.scenes.getScene(
                { value: sceneId },
                { signal },
            );

            this.setState({
                isLoading: false,
                scene: scene || null,
                runningWidgets: { count: runningWidgetCount, max: maxRunningWidgetCount },
            });
            return scene;
        } catch ($) {
            if (pb.abort.is($)) return;

            toast.error(
                pb.collectAllErrorsAsFormattedList($, intl.formatMessage({ defaultMessage: 'Failed to load scene!' })),
            );
        }
    };
    #loadSceneDebounced = debounce(this.#loadScene, 200);

    private abortPreview = pb.abort.get();
    #previewOpen = async (): Promise<void> => {
        const { sceneId, intl } = this.props;
        let previewAccepted = false;

        try {
            const { signal } = this.abortPreview.replace();
            const stream = pb.rpc.scenes.previewScene({ value: sceneId }, { signal });
            for await (const _ of stream) {
                console.log('💗 Scene preview ping');
                if (!previewAccepted) {
                    previewAccepted = true;
                    this.#loadSceneDebounced();
                }
            }
        } catch ($) {
            if (pb.abort.is($)) return;
            const msg = fn.runningWidgetLimitErrorMessage(intl, $);
            if (msg) {
                this.setState({ previewRejected: true }, this.#goBack);
                toast.error(msg);
                return;
            }
            if (!previewAccepted) this.setState({ previewRejected: true }, this.#goBack);
            toast.error(intl.formatMessage({ defaultMessage: 'Display preview connection lost!' }));
        }
    };

    #handleMove: Comp.CombinedSceneViewProps['onWidgetMove'] = async (
        source: pb.Widget,
        target: pb.Widget,
    ): Promise<void> => {
        const { sceneId } = this.props;
        const { formatMessage } = this.props.intl;
        const scene = cloneDeep(this.state.scene);

        if (scene?.kind.case !== 'combined') {
            toast.error(formatMessage({ defaultMessage: 'Invalid state, cannot move widget without combined scene!' }));
            return;
        }
        const widgets = scene.kind.value.widgets;

        // Widget keeps all of its original attributes,
        // but gets a new position from the target slot
        const targetWidgetState: pb.Widget = { ...source, position: target.position };

        // First try positive update
        const canonicalInsertPosition = fn.getWidgetInsertionSlot(widgets, targetWidgetState);

        // If we did not find an insertion slot,
        // there is no point in continuing…
        if (!canonicalInsertPosition) {
            toast.error(formatMessage({ defaultMessage: 'Invalid state, widget seems not to fit!' }));
            return;
        }

        // otherwise update the new widget state with canonical position
        // and do an optimistic update…
        targetWidgetState.position = canonicalInsertPosition;
        this.setState({
            scene: {
                ...scene,
                kind: {
                    case: 'combined',
                    value: {
                        $typeName: 'braiins.bmc.web.Scene.Combined',
                        widgets: widgets
                            // Drop the source widget…
                            .filter(x => x.id !== source.id)
                            // Override the target widget by the updated source
                            .map(x => (x.id === target.id ? targetWidgetState : x)),
                    },
                },
            },
        });

        // send the update to the server
        try {
            await this.#sceneWrite(options =>
                pb.rpc.scenes.updateWidget(
                    {
                        sceneId,
                        id: targetWidgetState.id,
                        size: targetWidgetState.size,
                        position: targetWidgetState.position,
                    },
                    options,
                ),
            );
        } catch ($) {
            if (pb.abort.is($)) return;

            toast.error(
                pb.collectAllErrorsAsFormattedList($, formatMessage({ defaultMessage: 'Failed to update widget!' })),
            );
        }

        this.#loadSceneDebounced();
    };

    // Unknown capacity is not a full one: until the first load answers, adding stays open.
    get #atCapacity(): boolean {
        const { runningWidgets } = this.state;
        if (runningWidgets === null || runningWidgets.max <= 0) return false;
        return runningWidgets.count >= runningWidgets.max;
    }

    #handleAdd = (position: pb.WidgetPosition): void => {
        this.setState({ openDialogKind: 'scene-select', addPosition: position }, () => {
            void this.#loadManifestWidgets();
        });
    };

    /**
     * Sizes the user can pick for a combined-scene widget: the geometry fit at
     * the slot intersected with what the widget's manifest declares it supports.
     */
    #computeSizeOptions(
        manifest: pb.WidgetManifest,
        slot: { id: string; position: pb.WidgetPosition },
    ): CombinedSize[] {
        const scene = this.state.scene;
        const widgets = scene?.kind.case === 'combined' ? scene.kind.value.widgets : [];
        const cellFits = fn.getValidWidgetSizes(widgets, slot);
        return cellFits.filter(sz => manifest.supportedSizes.includes(sz)) as CombinedSize[];
    }

    #handleEdit: Comp.CombinedSceneViewProps['onWidgetEdit'] = (id: string): void => {
        const { formatMessage } = this.props.intl;
        const scene = this.state.scene;
        if (scene?.kind.case !== 'combined') {
            toast.error(formatMessage({ defaultMessage: 'Invalid state, cannot edit widget without combined scene!' }));
            return;
        }

        const widget = scene.kind.value.widgets.find(x => x.id === id);
        if (!widget) {
            toast.error(formatMessage({ defaultMessage: 'Invalid state, widget data not found!' }));
            return;
        }

        const manifest = this.state.manifestLookup.get(widget.config?.widgetUid ?? '');
        if (!manifest) {
            toast.error(formatMessage({ defaultMessage: 'Unknown widget type — no matching manifest installed.' }));
            return;
        }

        const params = fn.widgetParamsToFormifiedState(manifest, widget.config?.params);
        const bindings = widget.config?.credentialBindings?.bindings ?? {};
        const position = widget.position ?? pb.create(pb.WidgetPositionSchema);
        const sizeOptions = this.#computeSizeOptions(manifest, { id, position });

        this.setState({
            openDialogKind: 'manifest',
            manifestForm: {
                manifest,
                widgetID: id,
                params,
                errors: null,
                size: widget.size,
                sizeOptions,
                position,
                undo: {
                    params: widget.config?.params ?? pb.create(pb.FieldValuesSchema),
                    size: widget.size,
                    position,
                    credentialBindings: { ...bindings },
                },
                isNewWidget: false,
                previewWritten: false,
            },
        });
    };

    #handleRemove: Comp.CombinedSceneViewProps['onWidgetRemove'] = async (widgetId: string): Promise<void> => {
        const { sceneId } = this.props;

        try {
            // Optimistic update first
            this.setState(s => {
                if (!s.scene) return s;

                const kind = s.scene.kind;
                if (kind?.case !== 'combined') return s;

                kind.value.widgets = kind.value.widgets.filter(x => x.id !== widgetId);

                return {
                    ...s,
                    scene: { ...s.scene, kind },
                };
            });

            await this.#sceneWrite(options => pb.rpc.scenes.removeWidget({ id: widgetId, sceneId }, options));
        } catch ($) {
            if (pb.abort.is($)) return;
            const fallback = this.props.intl.formatMessage({ defaultMessage: 'Failed to remove widget!' });
            toast.error(pb.collectAllErrorsAsFormattedList($, fallback));
        }

        this.#loadSceneDebounced();
    };

    #handleManifestWidgetAdd = async (manifest: pb.WidgetManifest): Promise<void> => {
        const { sceneId, intl } = this.props;
        const { formatMessage } = intl;
        const { addPosition } = this.state;

        const position = addPosition ?? pb.create(pb.WidgetPositionSchema);
        const sizeOptions = this.#computeSizeOptions(manifest, { id: '', position });

        if (sizeOptions.length === 0) {
            toast.error(formatMessage({ defaultMessage: 'This widget has no size that fits this cell.' }));
            return;
        }

        const size = sizeOptions[0];
        const widgets = this.state.scene?.kind.case === 'combined' ? this.state.scene.kind.value.widgets : [];
        const canonicalPosition = fn.getWidgetInsertionSlot(widgets, { id: '', size, position }) ?? position;

        let newWidgetId: string;
        try {
            // No client abort signal here, so Canceled is the server refusing like any other code.
            ({ value: newWidgetId } = await this.#sceneWrite(options =>
                pb.rpc.scenes.addWidget(
                    {
                        sceneId,
                        position: canonicalPosition,
                        size,
                        config: {
                            widgetUid: manifest.uid,
                            params: pb.create(pb.FieldValuesSchema, { fields: {} }),
                        },
                    },
                    options,
                ),
            ));
        } catch ($) {
            let msg = fn.runningWidgetLimitErrorMessage(intl, $);
            msg ||= pb.collectAllErrorsAsFormattedList($, formatMessage({ defaultMessage: 'Failed to add widget!' }));
            toast.error(msg);
            return;
        }

        // The widget exists from here, so the editor has to open against the placement
        // the server actually chose — a guess would only earn a refusal from the next update.
        // A missing scene means the load already reported itself, or a newer one replaced it.
        const scene = await this.#loadScene();
        if (!scene) return;

        const widget =
            scene.kind.case === 'combined' ? scene.kind.value.widgets.find(w => w.id === newWidgetId) : undefined;
        if (!widget) {
            toast.error(formatMessage({ defaultMessage: 'Widget added, but its settings could not be opened.' }));
            return;
        }

        const resolvedPosition = widget.position ?? canonicalPosition;
        this.setState({
            openDialogKind: 'manifest',
            manifestForm: {
                manifest,
                widgetID: newWidgetId,
                params: fn.widgetParamsToFormifiedState(manifest, widget.config?.params),
                errors: null,
                size: widget.size,
                sizeOptions,
                position: resolvedPosition,
                // Nothing to restore on a widget that did not exist a moment ago;
                // only the slot it went into, for a resize to fit around.
                undo: { ...noUndo(), position: resolvedPosition },
                isNewWidget: true,
                previewWritten: false,
            },
        });
    };

    #credentialBindingsFor(write: fn.CredentialBindingsWrite) {
        const { manifest, undo, editedBindings } = this.state.manifestForm;
        if (!manifest) return undefined;
        return fn.credentialBindingsFor(write, {
            manifest,
            accounts: this.state.accounts ?? [],
            original: undo.credentialBindings,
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
        this.#livePreviewWidget.cancel();
        this.#previewHeld = false;
    }

    #livePreviewWidget = debounce(async (): Promise<void> => {
        const { sceneId } = this.props;
        const { widgetID, position, size, params, manifest, editedBindings } = this.state.manifestForm;
        if (!widgetID || !manifest) return;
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
        const isCurrent = (form: typeof this.state.manifestForm) =>
            form.params === params &&
            form.editedBindings === editedBindings &&
            form.size === size &&
            form.position === position;
        const paramsStruct = built.value;
        const credentialBindings = this.#credentialBindingsFor('preview');
        this.#noteWriteSent();
        try {
            await this.#sceneWrite(options =>
                pb.rpc.scenes.updateWidget(
                    { id: widgetID, sceneId, position, size, params: paramsStruct, credentialBindings },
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
            const clear = s.manifestForm.errors && isCurrent(s.manifestForm);
            const manifestForm = clear ? { ...s.manifestForm, errors: null } : s.manifestForm;
            if (s.scene?.kind.case !== 'combined') return { ...s, manifestForm };
            const widgets = s.scene.kind.value.widgets.map(w =>
                w.id === widgetID
                    ? { ...w, size, position, config: w.config ? { ...w.config, params: paramsStruct } : w.config }
                    : w,
            );
            return {
                ...s,
                manifestForm,
                scene: {
                    ...s.scene,
                    kind: {
                        case: 'combined',
                        value: { $typeName: 'braiins.bmc.web.Scene.Combined', widgets },
                    },
                },
            };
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
            () => this.#livePreviewWidget(),
        );
    };

    #handleCredentialBindingChange = (slotKey: string, accountId: string): void => {
        this.setState(
            s => {
                const editedBindings = { ...(s.manifestForm.editedBindings ?? s.manifestForm.undo.credentialBindings) };
                if (accountId) editedBindings[slotKey] = accountId;
                else delete editedBindings[slotKey];
                const errors = fn.clearSlotError(s.manifestForm.errors, slotKey);
                return { manifestForm: { ...s.manifestForm, editedBindings, errors } };
            },
            () => this.#livePreviewWidget(),
        );
    };

    #handleManifestSizeChange = (size: pb.WidgetSize): void => {
        if (this.state.manifestForm.size === size) return;

        const { widgetID, undo, position } = this.state.manifestForm;
        const scene = this.state.scene;
        const widgets = scene?.kind.case === 'combined' ? scene.kind.value.widgets : [];
        const canonicalPosition =
            fn.getWidgetInsertionSlot(widgets, { id: widgetID, size, position: undo.position }) ??
            fn.getWidgetInsertionSlot(widgets, { id: widgetID, size, position }) ??
            position;

        this.setState(
            s => ({
                manifestForm: {
                    ...s.manifestForm,
                    size,
                    position: canonicalPosition,
                    errors: fn.clearGlobalErrors(s.manifestForm.errors),
                },
            }),
            () => this.#livePreviewWidget(),
        );
    };

    #handleManifestFormDone = async (): Promise<void> => {
        const { sceneId } = this.props;
        const { manifestForm } = this.state;
        const { manifest, widgetID, params, size, position, editedBindings } = manifestForm;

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
            this.#stopPreview();
            await this.#sceneWrite(async options =>
                pb.rpc.scenes.updateWidget(
                    {
                        id: widgetID,
                        sceneId,
                        position,
                        size,
                        params: built.value,
                        credentialBindings: await this.#withoutDeletedAccounts(credentialBindings, options),
                    },
                    options,
                ),
            );

            toast.success(formatMessage({ defaultMessage: 'Widget updated!' }));
            this.setState(s => ({
                openDialogKind: null,
                addPosition: null,
                manifestForm: endedManifestSession(s.manifestForm),
            }));
            this.#loadSceneDebounced();
        } catch ($) {
            if (pb.abort.is($)) return;
            const { formatMessage } = this.props.intl;
            const errors = fn.mapManifestUpdateError($);
            // Values the user changed since would wear the old ones' errors, though the toast still says it failed.
            this.setState(s => {
                const form = s.manifestForm;
                const sent =
                    form.params === params &&
                    form.editedBindings === editedBindings &&
                    form.size === size &&
                    form.position === position;
                return sent ? { manifestForm: { ...form, errors } } : null;
            });

            const notices = fn.saveNotices(errors, manifest);
            if (notices.length || !fn.hasFieldErrors(errors, manifest)) {
                const fallback = formatMessage({ defaultMessage: 'Failed to update widget!' });
                toast.error(pb.renderFieldErrorsAsList(notices) || fallback);
            }
        }
    };

    #goBack = (): void => {
        this.props.navigate(URLS.pages.display.list);
    };

    // The picker opens no session, so closing it must not run session cleanup.
    #pickerClose = (): void => {
        this.setState({ openDialogKind: null, addPosition: null });
    };

    #openDialogCancel = async (): Promise<void> => {
        const { formatMessage } = this.props.intl;
        const { widgetID, undo, isNewWidget, manifest, previewWritten } = this.state.manifestForm;
        this.setState({ openDialogKind: null, addPosition: null });
        if (!widgetID) return;
        this.#stopPreview();

        if (isNewWidget) {
            try {
                await this.#sceneWrite(options =>
                    pb.rpc.scenes.removeWidget({ id: widgetID, sceneId: this.props.sceneId }, options),
                );
                this.#loadSceneDebounced();
            } catch ($) {
                if (pb.abort.is($)) return;
                toast.error(
                    pb.collectAllErrorsAsFormattedList(
                        $,
                        formatMessage({ defaultMessage: 'Failed to remove widget!' }),
                    ),
                );
            }
            return;
        }

        if (!manifest || !previewWritten) return;
        const credentialBindings = this.#credentialBindingsFor('cancel');
        try {
            await this.#sceneWrite(async options =>
                pb.rpc.scenes.updateWidget(
                    {
                        id: widgetID,
                        sceneId: this.props.sceneId,
                        position: undo.position,
                        size: undo.size,
                        params: fn.fitStoredParams(this.props.intl, manifest, undo.params),
                        credentialBindings: await this.#withoutDeletedAccounts(credentialBindings, options),
                    },
                    options,
                ),
            );
            this.#loadSceneDebounced();
        } catch ($) {
            if (pb.abort.is($)) return;
            toast.error(
                pb.collectAllErrorsAsFormattedList($, formatMessage({ defaultMessage: 'Failed to revert widget!' })),
            );
        }
    };

    #delete = async (): Promise<void> => {
        const { intl } = this.props;

        const { scene } = this.state;
        if (!scene) {
            toast.error(intl.formatMessage({ defaultMessage: 'Unknown scene!' }));
            return;
        }

        // Let the user confirm
        const answer: boolean = await this.context.confirm({
            size: 'sm',
            danger: true,
            title: intl.formatMessage({ defaultMessage: 'Delete Scene' }),
            message: intl.formatMessage({ defaultMessage: 'Are you sure you want to delete this scene?' }),
            confirmLabel: intl.formatMessage({ defaultMessage: 'Delete' }),
            cancelLabel: intl.formatMessage({ defaultMessage: 'Cancel' }),
        });
        if (!answer) return;

        try {
            // First we have to stop the preview, because
            // otherwise the backend won't let us delete it
            this.abortPreview.replace();

            // Since the abort is not blocking and/or immediate,
            // we have to wait a bit before backends gets the message
            await delay(600);

            // Now we can delete the scene
            await this.#sceneWrite(options => pb.rpc.scenes.removeScene({ value: scene?.id }, options));
            toast.success(intl.formatMessage({ defaultMessage: 'Scene deleted!' }));
            this.#goBack();
        } catch ($) {
            const fallback = intl.formatMessage({ defaultMessage: 'Failed to delete scene with an unknown error!' });
            toast.error(pb.collectAllErrorsAsFormattedList($, fallback));
        }
    };

    render() {
        if (this.state.previewRejected) return null;

        const { intl } = this.props;
        const { scene, openDialogKind, manifestForm, manifestWidgets, addPosition, runningWidgets } = this.state;

        const widgets: pb.Widget[] = scene?.kind.case === 'combined' ? scene.kind.value.widgets : [];
        const manifests = this.state.manifestLookup;

        // When adding, hide widgets whose supported sizes don't intersect what fits at the chosen cell.
        const pickerWidgets = addPosition
            ? manifestWidgets.filter(m => this.#computeSizeOptions(m, { id: '', position: addPosition }).length > 0)
            : manifestWidgets;

        return (
            <CombinedEditorCapabilityGate capabilities={this.props.hardwareCapabilities}>
                <div className={css.root}>
                    <Helmet title={this.#txt.title} />
                    <header className={css.header}>
                        <div className={css.headerLeft}>
                            <Button
                                id={$('go-back')}
                                size="md"
                                kind="secondary"
                                onClick={this.#goBack}
                                title={intl.formatMessage({ defaultMessage: 'Back to Scenes List' })}
                                hasIconOnly
                                renderIcon={IconChevronLeft}
                                tooltipAlignment="start"
                                tooltipPosition="bottom"
                            />
                            <h1 className={css.title} children={this.#txt.title} />
                        </div>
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
                    </header>

                    {runningWidgets ? (
                        <Comp.CapacityWarning className={css.capacityWarning} {...runningWidgets} />
                    ) : null}

                    <main className={css.main}>
                        <p
                            className={css.explainer}
                            children={intl.formatMessage({
                                defaultMessage:
                                    "Drag and drop widgets to organize your screen layout. You'll see a live preview on your device as you make changes. Changes are saved automatically.",
                            })}
                        />

                        <Comp.CombinedSceneView
                            widgets={widgets}
                            manifests={manifests}
                            onWidgetMove={this.#handleMove}
                            onWidgetAdd={this.#handleAdd}
                            onWidgetEdit={this.#handleEdit}
                            onWidgetRemove={this.#handleRemove}
                            addDisabled={this.#atCapacity}
                        />
                        <ButtonGroup spaced className={css.footer}>
                            <Button
                                id={$('done')}
                                children={intl.formatMessage({ defaultMessage: 'Done' })}
                                onClick={this.#goBack}
                            />
                            <Button
                                id={$('delete')}
                                kind="secondary"
                                children={intl.formatMessage({ defaultMessage: 'Delete Scene' })}
                                onClick={this.#delete}
                            />
                        </ButtonGroup>
                    </main>

                    <Comp.FormSceneSelect
                        isOpen={openDialogKind === 'scene-select'}
                        onClose={this.#pickerClose}
                        onManifestSelection={this.#handleManifestWidgetAdd}
                        manifestWidgets={pickerWidgets}
                        isLoading={this.state.manifestsLoading}
                    />

                    <Comp.FormWidgetManifest
                        isOpen={openDialogKind === 'manifest'}
                        onSave={this.#handleManifestFormDone}
                        onCancel={this.#openDialogCancel}
                        manifest={manifestForm.manifest}
                        params={manifestForm.params}
                        errors={manifestForm.errors}
                        onParamChange={this.#handleManifestParamChange}
                        timezones={this.state.timezones}
                        size={manifestForm.size}
                        sizeOptions={manifestForm.sizeOptions}
                        onSizeChange={this.#handleManifestSizeChange}
                        accounts={this.state.accounts}
                        credentialTypes={this.state.credentialTypes}
                        credentialBindings={manifestForm.editedBindings ?? manifestForm.undo.credentialBindings}
                        onCredentialBindingChange={this.#handleCredentialBindingChange}
                    />
                </div>
            </CombinedEditorCapabilityGate>
        );
    }
}

export function CombinedEditorCapabilityGate(props: {
    capabilities: Capabilities;
    children: ReactElement;
}): null | ReactElement {
    const navigate = useNavigate();
    const target = fn.combinedEditorRedirectTarget(props.capabilities);

    useEffect(() => {
        if (target !== null) navigate(target, { replace: true });
    }, [navigate, target]);

    if (target !== null) return null;
    return props.children;
}

export default function DisplayCombined() {
    const intl = useIntl();
    const { id } = useParams();
    const navigate = useNavigate();
    const hardwareCapabilities = useStore(x => x.state.hardwareCapabilities);
    return <View intl={intl} sceneId={id ?? ''} navigate={navigate} hardwareCapabilities={hardwareCapabilities} />;
}
