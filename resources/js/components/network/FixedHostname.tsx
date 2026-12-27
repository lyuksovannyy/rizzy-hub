import type { ReactNode } from 'react';

import type { Host } from '@/components/network/hosts';
import { reachSentence } from '@/lib/reach';

/** The name of a host that exists: it stays, but what stands beside a host name stands here too. */
export default function FixedHostname({
    host,
    server = host.server.name,
    problem,
    trailing,
    note,
    noteId,
    error,
}: {
    host: Host;
    /** The machine whose proxy will serve it. */
    server?: string;
    /** Why nobody can open it there. */
    problem?: string;
    trailing?: ReactNode;
    note?: ReactNode;
    noteId?: string;
    error?: string;
}) {
    return (
        <div>
            <p className="label">Hostname</p>
            <div className="flex items-start gap-2">
                <p className="min-w-0 flex-1 py-1.5 font-mono text-sm/6 wrap-anywhere">{host.hostname}</p>
                {trailing}
            </div>
            {error && (
                <p role="alert" className="error">
                    {error}
                </p>
            )}
            <div className="mt-1.5 space-y-1 text-xs text-fg-muted">
                {problem ? (
                    <p className="text-danger">{problem}</p>
                ) : (
                    <p>
                        {reachSentence(host.scope, host.on_lan ?? true)}. Served by the proxy on {server}.
                    </p>
                )}
                {note && <p id={noteId}>{note}</p>}
            </div>
        </div>
    );
}
