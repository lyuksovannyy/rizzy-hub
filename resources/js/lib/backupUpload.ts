import { useSyncExternalStore } from 'react';

import { sendJson } from '@/lib/http';
import type { HubAnswer } from '@/lib/http';
import { POLL_HEADER } from '@/lib/unlock';
import { holdPage, releasePage } from '@/lib/unsavedText';
import type { Comparison } from '@/types/backups';

/**
 * A backup on its way from this browser to the hub, in parts. It belongs to the tab and not to a page:
 * the page goes away when full access locks, and the upload goes on once it is unlocked again.
 */
export interface BackupUpload {
    /** The service it is for. */
    service: string;
    name: string;
    size: number;
    received: number;
    /**
     * `locked`: full access ran out, so nothing is sent. `waiting`: the hub didn't answer and is asked
     * again. `checking`: all of it is there and the hub reads it through.
     */
    phase: 'sending' | 'locked' | 'waiting' | 'checking' | 'stored' | 'failed';
    error: string | null;
    comparison: Comparison | null;
}

interface Progress {
    received: number;
    state: 'receiving' | 'checking' | 'refused' | 'stored';
    error: string | null;
    comparison: Comparison | null;
}

const AGAIN = 3000;

let current: BackupUpload | null = null;
/** The hub's name for it, while the hub has it. */
let known: string | null = null;
/** Counts uploads, so the one before notices that it is over. */
let turn = 0;
/** The service whose dialog is open. */
let shown: string | null = null;
const listeners = new Set<() => void>();

function emit() {
    listeners.forEach((listener) => listener());
}

function change(changes: Partial<BackupUpload>) {
    if (!current) return;
    current = { ...current, ...changes };
    emit();
}

/** Its requests come by themselves, so they must not keep the hub unlocked. */
const ask = <T>(method: 'GET' | 'POST' | 'PUT' | 'DELETE', url: string, body?: Blob) =>
    sendJson<T>(method, url, body, { [POLL_HEADER]: '1' });

/** The upload of this tab, for what is no component. */
export const uploadNow = () => current;

export const isUnderWay = (upload: BackupUpload | null) =>
    upload !== null && !['stored', 'failed'].includes(upload.phase);

/** Sends `file` to the hub for `service`. Goes on until it is stored, refused or stopped. */
export async function startUpload(service: string, file: File, pause = AGAIN) {
    const mine = ++turn;
    const isOver = () => mine !== turn;
    current = {
        service,
        name: file.name,
        size: file.size,
        received: 0,
        phase: 'sending',
        error: null,
        comparison: null,
    };
    holdPage('backup-upload');
    emit();

    const end = (changes: Partial<BackupUpload>) => {
        known = null;
        releasePage('backup-upload');
        change(changes);
    };
    const fail = (error: string) => {
        // Nobody can go on with it, so it must not stay on the hub's disk.
        if (known) void ask('DELETE', `/backup-uploads/${known}`);
        end({ phase: 'failed', error });
    };
    const wait = () => new Promise((resolve) => setTimeout(resolve, pause));

    const begun = await sendJson<{ upload: string; part: number }>(
        'POST',
        `/services/${service}/backup-uploads`,
        JSON.stringify({ size: file.size }),
    );
    if (isOver()) {
        if (begun.ok) void ask('DELETE', `/backup-uploads/${begun.body.upload}`);
        return;
    }
    if (!begun.ok) return fail(begun.error ?? 'The hub did not answer. Try again.');
    known = begun.body.upload;
    const url = `/backup-uploads/${known}`;

    let received = 0;
    let isChecking = false;
    /** Something went wrong, so the hub says first how far it has come. */
    let isUnsure = false;
    for (;;) {
        let answer: HubAnswer<Partial<Progress>>;
        if (isUnsure || isChecking) {
            await wait();
            if (isOver()) return;
            answer = await ask('GET', url);
        } else if (received < file.size) {
            let part: Blob;
            try {
                part = new Blob([await file.slice(received, received + begun.body.part).arrayBuffer()]);
            } catch {
                return fail('The file can no longer be read. It was moved or changed: choose it again.');
            }
            answer = await ask('PUT', `${url}/parts?offset=${received}`, part);
        } else {
            answer = await ask('POST', `${url}/completions`);
            if (answer.ok) answer.body = { state: 'checking' };
        }
        if (isOver()) return;

        if (answer.ok || answer.status === 409) {
            const { state, error, comparison } = answer.body;
            if (state === 'refused') return fail(error ?? 'The hub refused the file.');
            if (state === 'stored') {
                void ask('DELETE', url);
                return end({ phase: 'stored', received: file.size });
            }
            isUnsure = false;
            isChecking = state === 'checking';
            received = answer.body.received ?? received;
            change({ phase: isChecking ? 'checking' : 'sending', received, ...(comparison && { comparison }) });
        } else if ([401, 404, 413, 422].includes(answer.status)) {
            return fail(
                answer.status === 422 && answer.error
                    ? answer.error
                    : answer.status === 401
                      ? 'You were signed out. Sign in and upload it again.'
                      : 'The hub no longer has what was sent. Upload it again.',
            );
        } else {
            // Nothing is lost by that: it goes on from what the hub has.
            isUnsure = true;
            change({ phase: answer.status === 403 ? 'locked' : 'waiting' });
        }
    }
}

/** Stops the upload and lets the hub forget what arrived. */
export function stopUpload() {
    turn++;
    if (known) void ask('DELETE', `/backup-uploads/${known}`);
    known = null;
    current = null;
    shown = null;
    releasePage('backup-upload');
    emit();
}

/** Opens the dialog of a service, on what is under way or on a new file. Closed, the upload goes on. */
export function showUpload(service: string | null) {
    shown = service;
    // What is over was read by now.
    if (!isUnderWay(current)) current = null;
    emit();
}

let snapshot: { upload: BackupUpload | null; shown: string | null } = { upload: null, shown: null };
function read() {
    if (snapshot.upload !== current || snapshot.shown !== shown) snapshot = { upload: current, shown };
    return snapshot;
}

export function useBackupUpload() {
    return useSyncExternalStore(
        (listener) => {
            listeners.add(listener);
            return () => listeners.delete(listener);
        },
        read,
        read,
    );
}
