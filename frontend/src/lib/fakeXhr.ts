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

/** An XMLHttpRequest stand-in a spec answers by hand; install it with `installFakeXhr`. */
export class FakeXhr {
    static sent: FakeXhr[] = [];
    method = '';
    url = '';
    headers: Record<string, string> = {};
    status = 0;
    responseText = '';
    upload: { onprogress: null | ((e: { lengthComputable: boolean; loaded: number; total: number }) => void) } = {
        onprogress: null,
    };
    onload: null | (() => void) = null;
    ontimeout: null | (() => void) = null;
    timeout = 0;
    onerror: null | (() => void) = null;
    onabort: null | (() => void) = null;
    aborted = false;

    open(method: string, url: string): void {
        this.method = method;
        this.url = url;
    }
    setRequestHeader(name: string, value: string): void {
        this.headers[name] = value;
    }
    send(): void {
        FakeXhr.sent.push(this);
    }
    respond(status: number, body = ''): void {
        this.status = status;
        this.responseText = body;
        this.onload?.();
    }
    abort(): void {
        this.aborted = true;
        this.onabort?.();
    }
    /** Runs the request out, as the browser does once `timeout` passes with no answer. */
    expire(): void {
        this.ontimeout?.();
    }
}

export function installFakeXhr(): () => void {
    const original = window.XMLHttpRequest;
    FakeXhr.sent = [];
    Object.assign(window, { XMLHttpRequest: FakeXhr });
    return () => Object.assign(window, { XMLHttpRequest: original });
}
