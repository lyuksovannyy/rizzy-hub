import { Link, router, usePage } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import DumpBackupList from '@/components/DumpBackupList';
import AppLayout from '@/layouts/AppLayout';
import { confirm } from '@/lib/confirm';
import { formatTime } from '@/lib/time';
import { useFollow } from '@/lib/useFollow';
import type { DumpBackupRow, Paged } from '@/types/history';
import EmptyState from '@/components/ui/EmptyState';
import Button from '@/components/ui/Button';
import CopyBlock from '@/components/ui/CopyBlock';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import Reason from '@/components/ui/Reason';

interface RecoveryKey {
    id: number;
    recipient: string;
    createdAt: string;
}

export default function BackupsIndex({
    backups,
    running,
    recovery_key,
    schedule,
    destinations,
    sheet_outdated,
}: {
    backups: Paged<DumpBackupRow>;
    running: boolean;
    recovery_key: RecoveryKey | null;
    schedule: { hour: number; keep: number; timezone: string };
    /** The names of the S3 destinations. */
    destinations: string[];
    sheet_outdated: boolean;
}) {
    const { recoveryKey } = usePage().flash as { recoveryKey?: string };
    const [secret, setSecret] = useState(recoveryKey ?? null);
    useFollow(running, ['backups', 'running']);

    useEffect(() => {
        if (recoveryKey) setSecret(recoveryKey);
    }, [recoveryKey]);

    const hour = `${String(schedule.hour).padStart(2, '0')}:00 ${schedule.timezone}`;
    const blocked = !recovery_key
        ? 'Create a recovery key first.'
        : destinations.length === 0
          ? 'Add an S3 destination first.'
          : null;
    const reason = running ? 'A backup is running. You can start another when it finishes.' : blocked;

    const newKey = () => {
        const warning = recovery_key
            ? 'Make a new recovery key? Backups made so far still need the old one, so keep it until they are pruned.'
            : 'Make the recovery key? It is shown once.';
        void confirm(warning, { action: 'Make the key', danger: false }).then(
            (yes) => yes && router.post('/backups/recovery-key', {}, { preserveScroll: true }),
        );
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
            <PageHeader
                icon="backups"
                title="Hub backup"
                actions={
                    <Button reason={reason} onClick={() => router.post('/backups', {}, { preserveScroll: true })}>
                        Back up now
                    </Button>
                }
            />
            <SectionNav section="backups" label="Backups" />
            <Reason>{reason}</Reason>

            <section className="card space-y-2 text-sm text-fg-muted">
                <p>
                    Every night at {hour} the hub backs up itself: its database, the SSH and WireGuard keys in its data
                    directory, and its APP_KEY, which decrypts the S3 keys and service secrets in that database. The
                    bundle is encrypted with your recovery key and goes to every{' '}
                    <Link href="/s3" className="text-accent-ink hover:underline">
                        S3 destination
                    </Link>
                    . The newest {schedule.keep} are kept.
                </p>
                <p className="text-fg">
                    To rebuild the hub on a new machine you need two things this machine can&apos;t give you once it is
                    gone:
                </p>
                <ol className="list-decimal space-y-1 pl-5">
                    <li>
                        <span className="text-fg">The recovery key.</span> The hub stores only its public half and
                        can&apos;t show it again. Lose it and these backups can&apos;t be opened by anyone, you
                        included.
                    </li>
                    <li>
                        <span className="text-fg">The restore sheet</span>: endpoint, bucket and keys of your
                        destinations, and the command to run.{' '}
                        <a className="text-accent-ink hover:underline" href="/backups/restore-sheet">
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
                    <p className="text-warning">
                        A destination changed after the recovery key was made. Download the restore sheet again.
                    </p>
                )}
            </section>

            {secret && (
                <section className="card space-y-3 border-warning/40">
                    <h2 className="text-base font-medium text-warning">Your recovery key, shown this once</h2>
                    <CopyBlock text={secret} />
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
                    <h2 className="text-base font-medium">Recovery key</h2>
                    <button className="btn-ghost ml-auto" onClick={newKey}>
                        {recovery_key ? 'Replace' : 'Create recovery key'}
                    </button>
                </div>
                {recovery_key ? (
                    <p className="text-sm text-fg-muted">
                        Made {formatTime(recovery_key.createdAt)}. Public half:{' '}
                        <span className="font-mono text-xs break-all text-fg">{recovery_key.recipient}</span>
                    </p>
                ) : (
                    <p className="text-sm text-warning">No recovery key yet, so the hub is not backing itself up.</p>
                )}
            </section>

            <section className="space-y-3">
                <h2 className="text-base font-medium">Hub backups</h2>
                <DumpBackupList
                    id="hub-backups"
                    logs="/hub-backups"
                    backups={backups}
                    destinations={destinations}
                    empty={
                        <EmptyState icon="backups" title="No hub backups yet">
                            With a recovery key and an S3 destination, the first one is made tonight.
                        </EmptyState>
                    }
                />
            </section>
        </AppLayout>
    );
}
