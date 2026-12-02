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

import { type ReactElement, useEffect, useRef, useState } from 'react';
import { type IntlShape, useIntl } from 'react-intl';
import { Add as IconAdd, Close as IconClose, SubtractAlt as IconSubtract } from '@carbon/react/icons';

import { ACCEPTED_IMAGE_TYPES, type PreparedImage, prepareImage, type PrepareRefusal } from '@/lib/image';
import { type UploadRefusal, uploadUrl, uploads, useUploadState } from '@/lib/uploads';
import { assertUnreachable } from '@/lib/ts';
import { store } from '@/store';
import { Button } from '@/components/Button';
import { CarbonFormField } from '@/components/CarbonFormField';
import { FileDropZone } from '@/components/FileUploader';
import { InlineLoading } from '@/components/InlineLoading';
import type { ScalarValue } from './value';

import css from './FileField.scss';
import cn from 'clsx';

export function refusalText(intl: IntlShape, reason: UploadRefusal | PrepareRefusal): string {
    switch (reason) {
        case 'unsupported':
            return intl.formatMessage({
                defaultMessage: 'Not a picture the device can show. Use a JPEG or PNG.',
                description: 'Error under a widget picture the device or the browser could not read',
            });
        case 'too_large':
            return intl.formatMessage({
                defaultMessage: 'The picture is too large.',
                description: 'Error under a widget picture over the upload size limit',
            });
        case 'too_many_pixels':
            return intl.formatMessage({
                defaultMessage: 'The picture has too many pixels.',
                description: 'Error under a widget picture over the pixel limit the display can decode',
            });
        case 'blocked':
            return intl.formatMessage({
                defaultMessage:
                    'Your browser hides the picture from this page. Allow this site to read canvas data, then add the picture again.',
                description:
                    "Error under a widget picture the browser's fingerprinting protection kept the web app from resizing",
            });
        case 'no_space':
            return intl.formatMessage({
                defaultMessage: 'No space left on the device for pictures.',
                description: 'Error under a widget picture refused because the picture storage is full',
            });
        case 'bad_hash':
        case 'failed':
            return intl.formatMessage({
                defaultMessage: 'The picture could not be uploaded. Try again.',
                description: 'Error under a widget picture whose upload failed for no reason the user can fix',
            });
        case 'session':
            return intl.formatMessage({
                defaultMessage: 'Your session ended. Sign in and add the picture again.',
                description: 'Error under a widget picture whose upload was refused for an expired login',
            });
        default:
            return assertUnreachable(reason, 'upload refusal');
    }
}

function useObjectUrl(blob: undefined | Blob): undefined | string {
    const [url, setUrl] = useState<undefined | string>(undefined);
    useEffect(() => {
        if (!blob) return setUrl(undefined);
        const next = URL.createObjectURL(blob);
        setUrl(next);
        return () => URL.revokeObjectURL(next);
    }, [blob]);
    return url;
}

function storedHash(value: ScalarValue): null | string {
    return typeof value === 'string' && value !== '' ? value : null;
}

function letGo(held: { current: null | (() => void) }): void {
    held.current?.();
    held.current = null;
}

/** What to show for a stored picture and for a newer one still uploading in its place. */
function usePicture(hash: null | string, pending: null | string = null) {
    const current = useUploadState(hash);
    const next = useUploadState(pending);
    const uploading = next?.kind === 'uploading' ? next : current?.kind === 'uploading' ? current : undefined;
    const refused = next?.kind === 'refused' ? next : current?.kind === 'refused' ? current : undefined;
    const blobUrl = useObjectUrl(uploading?.blob);
    // The device shows only a stored picture: a refused one never got there, and an uploading one has not yet.
    const stored = current === undefined || current.kind === 'done';
    const thumbnail = blobUrl ?? (hash && stored ? uploadUrl(hash) : undefined);
    return { next, thumbnail, progress: uploading?.progress, refusal: refused?.reason };
}

function UploadProgress(props: { labelText: string; progress: undefined | number }) {
    const { labelText, progress } = props;
    const intl = useIntl();
    if (progress === undefined) return null;
    return (
        <progress
            className={css.progress}
            value={progress}
            aria-label={intl.formatMessage(
                {
                    defaultMessage: 'Uploading {field}',
                    description: 'Progress of a widget picture upload; field is the setting name',
                },
                { field: labelText },
            )}
        />
    );
}

function PreparingPicture() {
    const intl = useIntl();
    return (
        <div className={css.preparing}>
            <InlineLoading
                status="active"
                description={intl.formatMessage({
                    defaultMessage: 'Preparing the picture…',
                    description: 'Status of a widget picture setting while a picked picture is read and resized',
                })}
            />
        </div>
    );
}

function PicturePreview(props: {
    className?: string;
    labelText: string;
    thumbnail: undefined | string;
    progress: undefined | number;
}) {
    const { className, labelText, thumbnail, progress } = props;
    return (
        <div className={cn(css.preview, className)}>
            {thumbnail ? (
                <img className={css.thumbnail} src={thumbnail} alt={labelText} loading="lazy" />
            ) : (
                <div className={css.missing} />
            )}
            <UploadProgress labelText={labelText} progress={progress} />
        </div>
    );
}

/** A list row's picture: fixed once added, so another picture is a new row. */
export function RowPicture(props: { labelText: string; value: ScalarValue; error?: string | ReactElement }) {
    const { labelText, value, error } = props;
    const intl = useIntl();
    const { thumbnail, progress, refusal } = usePicture(storedHash(value));
    return (
        <CarbonFormField error={refusal ? refusalText(intl, refusal) : error}>
            <PicturePreview
                className={css.rowPreview}
                labelText={labelText}
                thumbnail={thumbnail}
                progress={progress}
            />
        </CarbonFormField>
    );
}

type PickState =
    | { kind: 'none' }
    | { kind: 'picked'; hash: string }
    // A file the browser could not read has no hash, so it cannot go through the uploads store.
    | { kind: 'unreadable' };
const NO_PICK: PickState = { kind: 'none' };

interface FileFieldProps {
    id: string;
    labelText: string;
    hideLabel?: boolean;
    helperText?: string;
    isOptional: boolean;
    value: ScalarValue;
    error?: string | ReactElement;
    onChange(value: ScalarValue): void;
}

/**
 * One picture: the picture once set, above a drop zone that picks it or another.
 * A pick is written only once uploaded, so a refused replacement leaves the previous picture in place.
 */
export function FileField(props: FileFieldProps) {
    const { id, labelText, hideLabel, helperText, isOptional, value, error, onChange } = props;
    const intl = useIntl();
    const hash = storedHash(value);
    const [pick, setPick] = useState(NO_PICK);
    const [preparing, setPreparing] = useState(false);
    const { next, thumbnail, progress, refusal } = usePicture(hash, pick.kind === 'picked' ? pick.hash : null);

    // The upload settles after an await; the change goes to whichever handler the field has by then.
    const onChangeRef = useRef(onChange);
    useEffect(() => {
        onChangeRef.current = onChange;
    });
    // Counts choices and removals, so an earlier pick still being read or uploaded cannot override a newer one.
    const turn = useRef(0);
    // A pick holds its upload until it is stored and handed up; replacing or removing it first stops the upload.
    const held = useRef<null | (() => void)>(null);
    useEffect(
        () => () => {
            // A pick still being read when the field goes would start an upload nothing lets go of.
            turn.current++;
            letGo(held);
        },
        [],
    );
    useEffect(() => {
        if (pick.kind !== 'picked' || next?.kind !== 'done') return;
        setPick(NO_PICK);
        onChangeRef.current(pick.hash);
        letGo(held);
    }, [pick, next]);

    const choose = async (files: File[]): Promise<void> => {
        const [file] = files;
        if (!file) return;
        const mine = ++turn.current;
        letGo(held);
        setPick(NO_PICK);
        setPreparing(true);
        // Read on a pick, not on render: a form rendered before boot() has no capabilities yet.
        const display = store.state.hardwareCapabilities.display;
        let prepared: PreparedImage;
        try {
            prepared = await uploads.preparing(prepareImage(file, display));
        } catch {
            if (mine === turn.current) setPick({ kind: 'unreadable' });
            return;
        } finally {
            if (mine === turn.current) setPreparing(false);
        }
        if (mine !== turn.current) return;
        if ('refused' in prepared) uploads.refuse(prepared.hash, prepared.refused);
        else {
            uploads.start(prepared.hash, prepared.blob);
            held.current = uploads.want(prepared.hash);
        }
        setPick({ kind: 'picked', hash: prepared.hash });
    };
    const remove = (): void => {
        turn.current++;
        letGo(held);
        setPick(NO_PICK);
        setPreparing(false);
        // The Remove button unmounts with the picture; the zone's button stays and takes the keyboard.
        document.getElementById(id)?.querySelector('button')?.focus();
        onChange(null);
    };

    const shownError =
        pick.kind === 'unreadable'
            ? intl.formatMessage({
                  defaultMessage: 'The picture could not be read. Pick it again.',
                  description: 'Error under a widget picture whose file the browser failed to read',
              })
            : refusal
              ? refusalText(intl, refusal)
              : error;
    const removeLabel = intl.formatMessage(
        {
            defaultMessage: 'Remove {field}',
            description: 'Button clearing a widget picture; field is the setting name',
        },
        { field: labelText },
    );
    const pickLabel = intl.formatMessage(
        {
            defaultMessage: 'Select a picture for {field}',
            description: 'Accessible name of the button choosing a widget picture; field is the setting name',
        },
        { field: labelText },
    );

    // A row's pictures sit side by side, so each is a box of one size, set or not, that a click or a drop fills.
    if (hideLabel) {
        return (
            <CarbonFormField helperText={helperText} error={shownError}>
                <div className={css.slot}>
                    <FileDropZone
                        id={id}
                        accept={ACCEPTED_IMAGE_TYPES}
                        invalid={!!shownError}
                        slot={
                            thumbnail ? (
                                <img className={css.thumbnail} src={thumbnail} alt="" loading="lazy" />
                            ) : (
                                <span className={css.slotPrompt}>
                                    <IconAdd />
                                    {intl.formatMessage({
                                        defaultMessage: 'Picture',
                                        description: 'Prompt in the empty box of a widget picture in a list row',
                                    })}
                                </span>
                            )
                        }
                        buttonLabel={
                            thumbnail
                                ? intl.formatMessage(
                                      {
                                          defaultMessage: 'Replace {field}',
                                          description:
                                              'Accessible name of a set widget picture in a list row, which picks another; field is the setting name',
                                      },
                                      { field: labelText },
                                  )
                                : pickLabel
                        }
                        onFiles={files => void choose(files)}
                    />
                    {thumbnail && isOptional ? (
                        <button
                            type="button"
                            id={`${id}-remove`}
                            className={css.slotRemove}
                            aria-label={removeLabel}
                            title={removeLabel}
                            onClick={remove}
                        >
                            <IconClose />
                        </button>
                    ) : null}
                    {preparing ? <PreparingPicture /> : null}
                    <UploadProgress labelText={labelText} progress={progress} />
                </div>
            </CarbonFormField>
        );
    }

    return (
        <CarbonFormField labelText={labelText} helperText={helperText} error={shownError}>
            <div className={cn(css.picture, thumbnail && isOptional && css.removable)}>
                {thumbnail ? <PicturePreview labelText={labelText} thumbnail={thumbnail} progress={progress} /> : null}
                {thumbnail && isOptional ? (
                    <Button
                        id={`${id}-remove`}
                        kind="danger--ghost"
                        size="sm"
                        icon={IconSubtract}
                        title={removeLabel}
                        onClick={remove}
                    />
                ) : null}
                {/* Rendered whether or not a picture is set, so the focused button survives a pick. */}
                <FileDropZone
                    id={id}
                    accept={ACCEPTED_IMAGE_TYPES}
                    invalid={!thumbnail && !!refusal}
                    title={intl.formatMessage({
                        defaultMessage: 'Drag and drop a picture here',
                        description: 'Drop zone of a widget picture setting, set or not',
                    })}
                    buttonText={intl.formatMessage({
                        defaultMessage: 'Select a picture',
                        description: 'Button opening the file picker for a widget picture',
                    })}
                    buttonLabel={pickLabel}
                    onFiles={files => void choose(files)}
                />
                {preparing ? <PreparingPicture /> : null}
            </div>
        </CarbonFormField>
    );
}
