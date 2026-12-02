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

import { useIntl } from 'react-intl';

import { ACCEPTED_IMAGE_TYPES } from '@/lib/image';
import { useUploadCounts } from '@/lib/uploads';
import { FileDropZone } from '@/components/FileUploader';
import { InlineLoading } from '@/components/InlineLoading';
import { InlineNotification } from '@/components/InlineNotification';

import type { ListItem } from './value';

import css from './ParamField.scss';

interface PictureListHeaderProps {
    id: string;
    labelText: string;
    maxItems: number;
    /** How many pictures of the last drop did not fit the list. */
    leftOut: number;
    /** How many files of the last drop were not JPEG or PNG and found no row to say why. */
    notPicturesLeftOut: number;
    /** How many files of the last drop the browser could not read. */
    unreadable: number;
    /** Which picture of the last drop is being read, while one is. */
    preparing: undefined | { current: number; total: number };
    /** Each row's picture by its hash; a row value that is no hash counts as none. */
    pictures: ReadonlyArray<ListItem['value']>;
    onFiles(files: File[]): void;
}

/**
 * A picture list's Add: a drop zone taking several pictures,
 * with how far they are uploaded and what the last drop could not add.
 */
export function PictureListHeader(props: PictureListHeaderProps) {
    const { id, labelText, maxItems, leftOut, notPicturesLeftOut, unreadable, preparing, pictures, onFiles } = props;
    const { formatMessage } = useIntl();
    const counts = useUploadCounts(pictures.filter(hash => typeof hash === 'string'));
    return (
        <div className={css.pictureHeader}>
            <FileDropZone
                id={id}
                accept={ACCEPTED_IMAGE_TYPES}
                multiple
                title={formatMessage(
                    {
                        defaultMessage: 'Drag and drop pictures to add them to {list}',
                        description: 'Drop zone adding pictures to a widget list setting; list is its name',
                    },
                    { list: labelText },
                )}
                buttonText={formatMessage({
                    defaultMessage: 'Select pictures',
                    description: 'Button opening the file picker for several widget pictures',
                })}
                buttonLabel={formatMessage(
                    {
                        defaultMessage: 'Select pictures for {list}',
                        description:
                            'Accessible name of the button adding pictures to a widget list setting; list is its name',
                    },
                    { list: labelText },
                )}
                onFiles={onFiles}
            />
            {preparing ? (
                <InlineLoading
                    status="active"
                    description={formatMessage(
                        {
                            defaultMessage:
                                '{total, plural, one {Preparing the picture…} other {Preparing picture {current} of {total}…}}',
                            description:
                                'Status under the drop zone of a widget picture list while dropped pictures are read and resized; current is the one being read, total how many fit the list',
                        },
                        preparing,
                    )}
                />
            ) : counts.uploading > 0 ? (
                <InlineLoading
                    status="active"
                    aria-live="polite"
                    description={formatMessage(
                        {
                            defaultMessage:
                                '{total, plural, =1 {Uploading the picture…} other {Uploading pictures: {done} of {total} done}}',
                            description:
                                'Status under the drop zone of a widget picture list while its pictures upload, as the rows uploading may be out of view; done is how many the device has stored, total how many are uploading or stored',
                        },
                        { done: counts.done, total: counts.uploading + counts.done },
                    )}
                />
            ) : null}
            {counts.refused > 0 ? (
                <InlineNotification
                    kind="error"
                    lowContrast
                    hideCloseButton
                    title={formatMessage(
                        {
                            defaultMessage:
                                '{count, plural, one {One file was} other {{count} files were}} not added to the device. {count, plural, one {Its row says} other {Their rows say}} why.',
                            description:
                                'Notice under the drop zone of a widget picture list, as rows whose file was not added may be out of view: pictures the web app or the device refused or that failed to upload, and files of other types; count is how many',
                        },
                        { count: counts.refused },
                    )}
                />
            ) : null}
            {leftOut > 0 ? (
                <InlineNotification
                    kind="warning"
                    lowContrast
                    hideCloseButton
                    title={formatMessage(
                        {
                            defaultMessage:
                                '{count, plural, one {One picture was} other {{count} pictures were}} not added: {list} holds at most {max}.',
                            description:
                                'Notice under the drop zone of a widget picture list after a drop beyond its limit; count is how many were left out, list its name, max the limit',
                        },
                        { count: leftOut, list: labelText, max: maxItems },
                    )}
                />
            ) : null}
            {notPicturesLeftOut > 0 ? (
                <InlineNotification
                    kind="warning"
                    lowContrast
                    hideCloseButton
                    title={formatMessage(
                        {
                            defaultMessage:
                                '{count, plural, one {One file was} other {{count} files were}} not added: the device shows only JPEG and PNG pictures.',
                            description:
                                'Notice under the drop zone of a widget picture list after a drop with files of other types and no free row to mark them; count is how many',
                        },
                        { count: notPicturesLeftOut },
                    )}
                />
            ) : null}
            {unreadable > 0 ? (
                <InlineNotification
                    kind="error"
                    lowContrast
                    hideCloseButton
                    title={formatMessage(
                        {
                            defaultMessage:
                                '{count, plural, one {One picture} other {{count} pictures}} could not be read. Pick {count, plural, one {it} other {them}} again.',
                            description:
                                'Notice under the drop zone of a widget picture list after a drop with files the browser failed to read; count is how many',
                        },
                        { count: unreadable },
                    )}
                />
            ) : null}
        </div>
    );
}
