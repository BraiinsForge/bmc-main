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

import { type ReactNode, useEffect, useRef, useState, type DragEvent } from 'react';

import cn from 'clsx';
import css from './FileUploader.scss';

export type FileDropZoneProps = {
    // The file input is `${id}-input`.
    id: string;
    accept: string[];
    multiple?: boolean;
    invalid?: boolean;
    onFiles(files: File[]): void;
} & (
    | {
          title: string;
          buttonText: string;
          // The button's accessible name where its visible text alone does not say which setting it fills.
          buttonLabel?: string;
          slot?: undefined;
      }
    | {
          // What the zone holds, drawn as the one button that fills the whole zone.
          slot: ReactNode;
          buttonLabel: string;
          title?: undefined;
          buttonText?: undefined;
      }
);

/** A drop zone that also opens the file picker; it takes the files, the caller judges them. */
export function FileDropZone(props: FileDropZoneProps) {
    const { id, accept, multiple, invalid, title, buttonText, buttonLabel, slot, onFiles } = props;
    const inputRef = useRef<HTMLInputElement>(null);
    const [dragOver, setDragOver] = useState(false);

    // A file dropped beside the zone would otherwise make the browser open it in place of the page.
    useEffect(() => {
        const refuse = (e: globalThis.DragEvent): void => {
            if (e.defaultPrevented || !e.dataTransfer?.types.includes('Files')) return;
            e.preventDefault();
            e.dataTransfer.dropEffect = 'none';
        };
        document.addEventListener('dragover', refuse);
        document.addEventListener('drop', refuse);
        return () => {
            document.removeEventListener('dragover', refuse);
            document.removeEventListener('drop', refuse);
        };
    }, []);

    const hand = (files: null | FileList): void => {
        const list = files ? [...files] : [];
        if (list.length > 0) onFiles(multiple ? list : list.slice(0, 1));
    };
    const pick = (): void => {
        inputRef.current?.click();
    };
    const dragOverZone = (e: DragEvent<HTMLDivElement>): void => {
        e.preventDefault();
        setDragOver(true);
        e.dataTransfer.dropEffect = 'copy';
    };
    const drop = (e: DragEvent<HTMLDivElement>): void => {
        e.preventDefault();
        setDragOver(false);
        hand(e.dataTransfer.files);
    };

    return (
        // biome-ignore lint/a11y/useKeyWithClickEvents: The inner button takes the keyboard; a click anywhere on the zone only widens its target.
        <div
            id={id}
            className={cn(
                slot === undefined ? css.dropContainer : css.slotContainer,
                dragOver && css.dragOver,
                invalid && css.invalid,
            )}
            onDragOver={dragOverZone}
            onDragLeave={() => setDragOver(false)}
            onDrop={drop}
            onClick={pick}
        >
            {slot === undefined ? (
                <>
                    <div className={css.title} children={title} />
                    <button
                        type="button"
                        className={cn(css.button, dragOver && css.primary)}
                        aria-label={buttonLabel}
                        children={buttonText}
                    />
                </>
            ) : (
                <button type="button" className={css.slotButton} aria-label={buttonLabel} children={slot} />
            )}
            <input
                ref={inputRef}
                id={`${id}-input`}
                type="file"
                className="cds--visually-hidden"
                tabIndex={-1}
                aria-hidden
                accept={accept.join(',')}
                multiple={multiple}
                // Cleared so choosing the same file again fires change again.
                onClick={e => {
                    e.stopPropagation();
                    e.currentTarget.value = '';
                }}
                onChange={e => hand(e.target.files)}
            />
        </div>
    );
}
