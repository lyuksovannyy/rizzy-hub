import { Link, router, usePage, usePoll } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';

import DumpBackupList from '@/components/DumpBackupList';
import AppLayout from '@/layouts/AppLayout';
import type { DumpBackup } from '@/types';

interface RecoveryKey {
    id: number;
    recipient: string;
    createdAt: string;
}

export default function BackupsIndex({
    backups,
    recovery_key,
    schedule,
    destinations,
    sheet_outdated,
}: {
    backups: DumpBackup[];
    recovery_key: RecoveryKey | null;
    schedule: { hour: number; keep: number; timezone: string };
    destinations: number;
    sheet_outdated: boolean;
}) {
    const { recoveryKey } = usePage().flash as { recoveryKey?: string };
    const [secret, setSecret] = useState(recoveryKey ?? null);
    const active = backups.some((b) => b.status === 'queued' || b.status === 'running');
    const { start, stop } = usePoll(1500, { only: ['backups'] }, { autoStart: false });
    const wasActive = useRef(active);

    useEffect(() => {
        if (recoveryKey) setSecret(recoveryKey);
    }, [recoveryKey]);

    useEffect(() => {
        if (active) start();
        else stop();
        if (wasActive.current && !active) router.reload();
        wasActive.current = active;
    }, [active, start, stop]);

    const hour = `${String(schedule.hour).padStart(2, '0')}:00 ${schedule.timezone}`;
    const blocked = !recovery_key
        ? 'Create a recovery key first.'
        : destinations === 0
          ? 'Add an S3 destination first.'
          : null;

    const newKey = () => {
        const warning = recovery_key
            ? 'Make a new recovery key? Backups made so far still need the old one, so keep it until they are pruned.'
            : 'Make the recovery key? It is shown once.';
        if (window.confirm(warning)) router.post('/backups/recovery-key', {}, { preserveScroll: true });
    };

    const download = () => {
        if (!secret) return;
        const blob = new Blob([`# Rizzy Hub recovery key, made ${new Date().toISOString()}\n${secret}\n`], {
            type: 'text/plain',
        });
        const link = document.createElement('a');
        link.href = URL.createObjectURL(blob);
        link.download = 'recovery-key.txt';
        link.click();
        URL.revokeObjectURL(link.href);
    };

    return (
        <AppLayout title="Backups">
            <div className="flex flex-wrap items-center gap-3">
                <h1 className="text-xl font-semibold">Hub backup</h1>
                <button
                    className="btn ml-auto"
                    disabled={active || blocked !== null}
                    title={blocked ?? undefined}
                    onClick={() => router.post('/backups', {}, { preserveScroll: true })}
                >
                    Back up now
                </button>
            </div>

            <section className="card space-y-2 text-sm text-zinc-400">
                <p>
                    Every night at {hour} the hub backs up itself: its database, the SSH and WireGuard keys in its data
                    directory, and its APP_KEY, which decrypts the S3 keys and service secrets in that database. The
                    bundle is encrypted with your recovery key and goes to every{' '}
                    <Link href="/s3" className="text-emerald-400 hover:underline">
                        S3 destination
                    </Link>
                    . The newest {schedule.keep} are kept.
                </p>
                <p className="text-zinc-300">
                    To rebuild the hub on a new machine you need two things this machine can&apos;t give you once it is
                    gone:
                </p>
                <ol className="list-decimal space-y-1 pl-5">
                    <li>
                        <span className="text-zinc-300">The recovery key.</span> The hub stores only its public half and
                        can&apos;t show it again. Lose it and these backups can&apos;t be opened by anyone, you
                        included.
                    </li>
                    <li>
                        <span className="text-zinc-300">The restore sheet</span>: endpoint, bucket and keys of your
                        destinations, and the command to run.{' '}
                        <a className="text-emerald-400 hover:underline" href="/backups/restore-sheet">
                            Download it
                        </a>{' '}
                        again whenever you change destinations.
                    </li>
                </ol>
                <p>
                    Keep both in a password manager or on paper, not on this machine and not in the same bucket. The
                    README section &ldquo;Restoring the hub&rdquo; has the steps.
                </p>
                {sheet_outdated && (
                    <p className="text-amber-300">
                        A destination changed after the recovery key was made. Download the restore sheet again.
                    </p>
                )}
            </section>

            {secret && (
                <section className="card space-y-3 border-amber-700/60">
                    <h2 className="font-medium text-amber-300">Your recovery key, shown this once</h2>
                    <pre className="rounded-lg bg-black p-3 font-mono text-xs break-all whitespace-pre-wrap text-zinc-100">
                        {secret}
                    </pre>
                    <div className="flex gap-2">
                        <button className="btn" onClick={download}>
                            Download recovery-key.txt
                        </button>
                        <button className="btn-ghost" onClick={() => navigator.clipboard.writeText(secret)}>
                            Copy
                        </button>
                        <button className="btn-ghost ml-auto" onClick={() => setSecret(null)}>
                            I saved it
                        </button>
                    </div>
                </section>
            )}

            <section className="card space-y-3">
                <div className="flex flex-wrap items-center gap-2">
                    <h2 className="font-medium">Recovery key</h2>
                    <button className="btn-ghost ml-auto" onClick={newKey}>
                        {recovery_key ? 'Replace' : 'Create recovery key'}
                    </button>
                </div>
                {recovery_key ? (
                    <p className="text-sm text-zinc-400">
                        Made {recovery_key.createdAt}. Public half:{' '}
                        <span className="font-mono text-xs break-all text-zinc-300">{recovery_key.recipient}</span>
                    </p>
                ) : (
                    <p className="text-sm text-amber-300">No recovery key yet, so the hub is not backing itself up.</p>
                )}
            </section>

            <section className="card space-y-3">
                <h2 className="font-medium">Hub backups</h2>
                <DumpBackupList backups={backups} />
            </section>
        </AppLayout>
    );
}
