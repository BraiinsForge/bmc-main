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

import { useRef, useSyncExternalStore } from 'react';
import { isPlainObject } from 'es-toolkit';

import { URLS } from '@/constants';
import type { PrepareRefusal } from '@/lib/image';
import { getRequestLanguage } from '@/proto/transport';
import { store } from '@/store';

const SERVER_REFUSALS = ['unsupported', 'too_large', 'too_many_pixels', 'no_space', 'bad_hash'] as const;
type ServerRefusal = (typeof SERVER_REFUSALS)[number];
/** `session`: the device answered 401; `failed`: no answer, or one without a known reason. */
export type UploadRefusal = ServerRefusal | 'session' | 'failed';

export class UploadRefused extends Error {
    constructor(readonly reason: UploadRefusal) {
        super(`upload refused: ${reason}`);
    }
}

export function uploadUrl(hash: string): string {
    return `${URLS.api.uploads}/${hash}`;
}

function isServerRefusal(reason: unknown): reason is ServerRefusal {
    return SERVER_REFUSALS.some(known => known === reason);
}

function refusalOf(status: number, body: string): UploadRefusal {
    if (status === 401) return 'session';
    try {
        const parsed: unknown = JSON.parse(body);
        if (isPlainObject(parsed) && isServerRefusal(parsed.reason)) return parsed.reason;
    } catch {
        // A body that is no JSON is a failure without a reason.
    }
    return 'failed';
}

/** A device that took the request but never answers must not hold Done back until the page reloads. */
export const UPLOAD_TIMEOUT_MS = 60_000;

/** XMLHttpRequest, not fetch: fetch reports no upload progress. */
export function uploadFile(
    hash: string,
    blob: Blob,
    onProgress: (fraction: number) => void,
    signal: AbortSignal,
): Promise<void> {
    return new Promise((resolve, reject) => {
        const xhr = new XMLHttpRequest();
        xhr.open('PUT', `${uploadUrl(hash)}?format=image`);
        xhr.setRequestHeader('Content-Type', 'image/jpeg');
        xhr.setRequestHeader('Accept-Language', getRequestLanguage());
        xhr.upload.onprogress = e => {
            if (e.lengthComputable) onProgress(e.loaded / e.total);
        };
        xhr.onload = () => {
            if (xhr.status >= 200 && xhr.status < 300) resolve();
            else reject(new UploadRefused(refusalOf(xhr.status, xhr.responseText)));
        };
        xhr.onerror = () => reject(new UploadRefused('failed'));
        xhr.timeout = UPLOAD_TIMEOUT_MS;
        xhr.ontimeout = () => reject(new UploadRefused('failed'));
        xhr.onabort = () => reject(signal.reason);
        signal.addEventListener('abort', () => xhr.abort(), { once: true });
        xhr.send(blob);
    });
}

/**
 * Pictures dropped together wait for a free slot here rather than in the browser's connection pool,
 * where their timeout would already be running.
 */
const UPLOADS_AT_ONCE = 2;

type Waiting = { hash: string; blob: Blob; upload: AbortController };

export type UploadState =
    | { kind: 'uploading'; progress: number; blob: Blob; upload: AbortController }
    | { kind: 'done' }
    | { kind: 'refused'; reason: UploadRefusal | PrepareRefusal };

export type UploadCounts = Record<UploadState['kind'], number>;

/**
 * Each picture's upload this page has started, by hash;
 * a hash it never saw is taken as one the device already holds.
 */
class Uploads {
    #states = new Map<string, UploadState>();
    #holders = new Map<string, number>();
    #waiting: Waiting[] = [];
    #sending = new Set<AbortController>();
    #preparing = 0;
    #listeners = new Set<() => void>();
    #version = 0;

    subscribe = (listener: () => void): (() => void) => {
        this.#listeners.add(listener);
        return () => this.#listeners.delete(listener);
    };
    version = (): number => this.#version;
    state(hash: string): undefined | UploadState {
        return this.#states.get(hash);
    }

    /**
     * A picture still uploading is not sent twice. One done earlier is sent again: the device may have collected it
     * since, and a re-upload it already holds only restarts its age.
     */
    start(hash: string, blob: Blob): void {
        if (this.#states.get(hash)?.kind === 'uploading') return;
        const upload = new AbortController();
        this.#set(hash, { kind: 'uploading', progress: 0, blob, upload });
        this.#waiting.push({ hash, blob, upload });
        this.#sendWaiting();
    }
    /**
     * Keeps the picture's upload running until the returned release. Once nothing holds it, an upload still running
     * stops, and the picture, picked again, uploads afresh.
     */
    want(hash: string): () => void {
        this.#holders.set(hash, (this.#holders.get(hash) ?? 0) + 1);
        let released = false;
        return () => {
            if (released) return;
            released = true;
            const left = (this.#holders.get(hash) ?? 1) - 1;
            if (left > 0) {
                this.#holders.set(hash, left);
                return;
            }
            this.#holders.delete(hash);
            // An effect lets go of its old pictures before it holds the new ones, so the check waits for both.
            queueMicrotask(() => {
                if (!this.#holders.has(hash)) this.#abort(hash);
            });
        };
    }
    /** Stops every upload still running, held or not: a closed form saves none of its pictures. */
    abortAll(): void {
        for (const hash of [...this.#states.keys()]) this.#abort(hash);
    }
    refuse(hash: string, reason: PrepareRefusal): void {
        this.#set(hash, { kind: 'refused', reason });
    }
    /**
     * A new editing session starts with no refusals: a failed upload of a picture the device already holds would
     * otherwise keep blocking every widget that names it until the page reloads.
     */
    forgetRefusals(): void {
        let forgot = false;
        for (const [hash, state] of this.#states) {
            if (state.kind !== 'refused') continue;
            this.#states.delete(hash);
            forgot = true;
        }
        if (forgot) this.#notify();
    }

    /** Whether saving these pictures now would race their upload or name one the device refused. */
    blocks(hashes: Iterable<string>): boolean {
        for (const hash of hashes) {
            const state = this.#states.get(hash);
            if (state && state.kind !== 'done') return true;
        }
        return false;
    }
    /** A picture this page never uploaded counts in none. */
    counts(hashes: Iterable<string>): UploadCounts {
        const counts = { uploading: 0, done: 0, refused: 0 };
        for (const hash of hashes) {
            const kind = this.#states.get(hash)?.kind;
            if (kind) counts[kind]++;
        }
        return counts;
    }
    /** Counts a picture being read and re-encoded as in flight, before its hash is known. */
    async preparing<T>(work: Promise<T>): Promise<T> {
        this.#preparing++;
        this.#notify();
        try {
            return await work;
        } finally {
            this.#preparing--;
            this.#notify();
        }
    }
    inFlight(): boolean {
        return this.#preparing > 0 || [...this.#states.values()].some(state => state.kind === 'uploading');
    }
    clear(): void {
        this.#states.clear();
        this.#holders.clear();
        this.#waiting = [];
        this.#sending.clear();
        this.#notify();
    }

    /** Skips a waiting picture that was stopped or picked again since, whose state no longer names its upload. */
    #sendWaiting(): void {
        while (this.#sending.size < UPLOADS_AT_ONCE) {
            const next = this.#waiting.shift();
            if (!next) return;
            const state = this.#states.get(next.hash);
            if (state?.kind === 'uploading' && state.upload === next.upload) this.#send(next);
        }
    }
    #send({ hash, blob, upload }: Waiting): void {
        this.#sending.add(upload);
        uploadFile(
            hash,
            blob,
            progress => {
                if (!upload.signal.aborted) this.#set(hash, { kind: 'uploading', progress, blob, upload });
            },
            upload.signal,
        )
            .then(
                () => this.#set(hash, { kind: 'done' }),
                (error: unknown) => {
                    if (upload.signal.aborted) return;
                    const reason = error instanceof UploadRefused ? error.reason : 'failed';
                    this.#set(hash, { kind: 'refused', reason });
                    if (reason === 'session') void store.recheckSession();
                },
            )
            .finally(() => {
                this.#sending.delete(upload);
                this.#sendWaiting();
            });
    }
    #set(hash: string, state: UploadState): void {
        this.#states.set(hash, state);
        this.#notify();
    }
    #abort(hash: string): void {
        const state = this.#states.get(hash);
        if (state?.kind !== 'uploading') return;
        state.upload.abort();
        this.#states.delete(hash);
        this.#notify();
    }
    #notify(): void {
        this.#version += 1;
        for (const listener of this.#listeners) listener();
    }
}

export const uploads = new Uploads();

export function useUploadState(hash: null | string): undefined | UploadState {
    return useSyncExternalStore(uploads.subscribe, () => (hash ? uploads.state(hash) : undefined));
}

/** Renders again only when a count changes, not on every progress report of an upload. */
export function useUploadCounts(hashes: readonly string[]): UploadCounts {
    const last = useRef<UploadCounts>({ uploading: 0, done: 0, refused: 0 });
    return useSyncExternalStore(uploads.subscribe, () => {
        const next = uploads.counts(hashes);
        const prev = last.current;
        if (next.uploading === prev.uploading && next.done === prev.done && next.refused === prev.refused) return prev;
        last.current = next;
        return next;
    });
}

export function useUploadsVersion(): number {
    return useSyncExternalStore(uploads.subscribe, uploads.version);
}
