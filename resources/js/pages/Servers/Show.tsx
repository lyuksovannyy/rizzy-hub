import { Link, router } from '@inertiajs/react';
import { useState } from 'react';

import AppLayout from '@/layouts/AppLayout';
import type { CheckStatus, Preflight, Server } from '@/types';

const badge: Record<CheckStatus, string> = {
    ok: 'bg-emerald-950 text-emerald-300 border-emerald-800',
    warn: 'bg-amber-950 text-amber-300 border-amber-800',
    fail: 'bg-red-950 text-red-300 border-red-800',
};

export default function ServerShow({ server, preflight }: { server: Server; preflight: Preflight | null }) {
    const [busy, setBusy] = useState(false);
    const authorizedKeys = `mkdir -p ~/.ssh && echo '${server.public_key}' >> ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys`;
    const run = (path: string) =>
        router.post(path, {}, { onStart: () => setBusy(true), onFinish: () => setBusy(false), preserveScroll: true });
    const needsSetup = preflight?.checks.some(
        (c) => c.status !== 'ok' && ['linger', 'socket', 'quadlet'].includes(c.key),
    );

    return (
        <AppLayout title={server.name}>
            <div className="flex items-center gap-3">
                <Link href="/servers" className="text-sm text-zinc-400 hover:text-white">
                    ← Servers
                </Link>
                <h1 className="text-xl font-semibold">{server.name}</h1>
                <span className="text-sm text-zinc-500">
                    {server.username}@{server.host}:{server.port}
                </span>
                <span className="ml-auto text-xs text-zinc-500">{server.status}</span>
            </div>

            <section className="card space-y-2">
                <h2 className="font-medium">1. Let the hub in</h2>
                <p className="text-sm text-zinc-400">
                    Run this once on the server, logged in as <code>{server.username}</code>. It authorizes this
                    hub&apos;s own key for that user only.
                </p>
                <pre className="overflow-x-auto rounded-lg bg-black p-3 font-mono text-xs text-zinc-300 select-all">
                    {authorizedKeys}
                </pre>
            </section>

            <section className="card space-y-3">
                <div className="flex items-center gap-2">
                    <h2 className="font-medium">2. Auto setup</h2>
                    <div className="ml-auto flex gap-2">
                        <button
                            className="btn-ghost"
                            disabled={busy}
                            onClick={() => run(`/servers/${server.id}/checks`)}
                        >
                            {busy ? 'Working…' : 'Check server'}
                        </button>
                        {needsSetup && (
                            <button className="btn" disabled={busy} onClick={() => run(`/servers/${server.id}/setups`)}>
                                Set up
                            </button>
                        )}
                    </div>
                </div>
                <p className="text-sm text-zinc-400">
                    The check is read-only. Set up only enables the Podman socket, lingering and the Quadlet folder for
                    this user. It never installs packages, touches sshd or firewalls, or uses sudo; anything that needs
                    root shows the exact command for you to run.
                </p>
                {preflight ? (
                    <div className="space-y-2">
                        <div className="text-xs text-zinc-500">
                            {preflight.hostname} · {preflight.os_id} · {preflight.user} (uid {preflight.uid}) · checked{' '}
                            {server.checked_at}
                        </div>
                        {preflight.checks.map((check) => (
                            <div key={check.key} className="flex flex-wrap items-start gap-3 text-sm">
                                <span
                                    className={`w-14 rounded border px-2 py-0.5 text-center text-xs uppercase ${badge[check.status]}`}
                                >
                                    {check.status}
                                </span>
                                <span className="w-20 font-medium">{check.key}</span>
                                <span className="text-zinc-400">{check.detail}</span>
                                {check.hint && (
                                    <code className="basis-full pl-36 text-xs text-amber-300">{check.hint}</code>
                                )}
                            </div>
                        ))}
                    </div>
                ) : (
                    <p className="text-sm text-zinc-500">Not checked yet.</p>
                )}
            </section>

            <div className="flex gap-2">
                <Link href={`/containers?server=${server.id}`} className="btn-ghost">
                    Containers on {server.name}
                </Link>
                <button
                    className="btn-danger ml-auto"
                    onClick={() =>
                        window.confirm(`Remove ${server.name} and its key from the hub?`) &&
                        router.delete(`/servers/${server.id}`)
                    }
                >
                    Remove server
                </button>
            </div>
        </AppLayout>
    );
}
