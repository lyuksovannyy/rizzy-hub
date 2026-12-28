import { Link, router, usePage } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import DumpBackupList from '@/components/DumpBackupList';
import AppLayout from '@/layouts/AppLayout';
import { confirm } from '@/lib/confirm';
import { download as downloadFile } from '@/lib/unsavedText';
import { useFollow } from '@/lib/useFollow';
import type { BackupReport, BackupServiceRow } from '@/types/backups';
import type { DumpBackupRow, Paged } from '@/types/history';
import BackupServiceList from '@/components/services/BackupServiceList';
import { StandingCell } from '@/components/services/BackupStanding';
import EmptyState from '@/components/ui/EmptyState';
import Button from '@/components/ui/Button';
import CopyBlock from '@/components/ui/CopyBlock';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import Reason from '@/components/ui/Reason';
import SectionHeader from '@/components/ui/SectionHeader';
import Time from '@/components/ui/Time';

interface RecoveryKey {
    id: number;
    recipient: string;
    createdAt: string;
}

export default function BackupsIndex({
    services,
    hub_report,
    backups,
    running,
    recovery_key,
    schedule,
    destinations,
    sheet_outdated,
}: {
    services: BackupServiceRow[];
    /** How the hub's own backups stand; null before it has a recovery key. */
    hub_report: BackupReport | null;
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
    const active = running || services.some(({ backing_up }) => backing_up);
    useFollow(active, ['backups', 'running', 'services', 'hub_report']);
    // Such as a deploy. One that waits for a machine may take days, so it is asked for less often.
    useFollow(!active && services.some(({ busy }) => busy), ['services'], 10_000);

    useEffect(() => {
        if (recoveryKey) setSecret(recoveryKey);
    }, [recoveryKey]);

    const hour = `${String(schedule.hour).padStart(2, '0')}:00 ${schedule.timezone}`;
    const blocked = !recovery_key
        ? 'The hub needs a recovery key before it can back itself up.'
        : destinations.length === 0
          ? 'The hub needs an S3 destination before it can back itself up.'
          : null;
    const reason = running ? 'The hub is backing itself up. You can start another when it finishes.' : blocked;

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
                title="Backups"
                description="How well each service and database is backed up, and the hub itself."
                actions={
                    <Button reason={reason} onClick={() => router.post('/backups', {}, { preserveScroll: true })}>
                        Back up the hub
                    </Button>
                }
            />
            <SectionNav section="backups" label="Backups" />
            <Reason>{reason}</Reason>

            {secret && (
                <section className="card space-y-3 border-warning/40">
                    <h2 className="text-base font-medium text-warning">Your recovery key, shown this once</h2>
                    <CopyBlock text={secret} />
                    <div className="flex gap-2">
                        <button className="btn" onClick={download}>
                            Download recovery-key.txt
                        </button>
                        <button className="btn-ghost ml-auto" onClick={() => setSecret(null)}>
                            I saved it
                        </button>
                    </div>
                </section>
            )}

            <section className="space-y-3">
                <SectionHeader
                    title="Services and databases"
                    description="Every service with a volume of its own, and every database the hub runs. Open one for its schedule and backups."
                />
                <BackupServiceList services={services} hasDestinations={destinations.length > 0} />
            </section>

            <section className="card space-y-3 text-sm">
                <h2 className="text-base font-medium">To rebuild the hub</h2>
                <p className="max-w-prose text-fg-muted">
                    You need both of these once this machine is gone. Keep them in a password manager or on paper, not
                    on this machine and not in the same bucket.
                </p>
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-t border-line pt-3">
                    <div className="min-w-0 flex-1 basis-64 space-y-0.5">
                        <h3 className="font-medium">Recovery key</h3>
                        {recovery_key ? (
                            <p className="text-fg-muted">
                                Made <Time value={recovery_key.createdAt} form="full" />. Public half:{' '}
                                <span className="font-mono text-xs break-all">{recovery_key.recipient}</span>
                            </p>
                        ) : (
                            <p className="text-warning">None yet, so the hub is not backing itself up.</p>
                        )}
                    </div>
                    <Button type="button" variant="ghost" onClick={newKey}>
                        {recovery_key ? 'Replace key' : 'Create recovery key'}
                    </Button>
                </div>
                <div className="flex flex-wrap items-center gap-x-4 gap-y-2 border-t border-line pt-3">
                    <div className="min-w-0 flex-1 basis-64 space-y-0.5">
                        <h3 className="font-medium">Restore sheet</h3>
                        {sheet_outdated ? (
                            <p className="text-warning">
                                A destination changed after the recovery key was made. Download it again.
                            </p>
                        ) : (
                            <p className="text-fg-muted">
                                The endpoint, bucket and keys of each destination, and the command to run.
                            </p>
                        )}
                    </div>
                    <Button type="button" variant="ghost" onClick={() => downloadFile('/backups/restore-sheet')}>
                        Download sheet
                    </Button>
                </div>
                <details className="border-t border-line pt-3">
                    <summary className="tap cursor-pointer font-medium">Why the hub can&apos;t replace them</summary>
                    <p className="mt-2 max-w-prose text-fg-muted">
                        The hub stores only the public half of the recovery key and can&apos;t show the rest again.
                        Without it nobody can open these backups, you included. The sheet holds the S3 keys, which are
                        otherwise only inside the sealed backup. The README section &ldquo;Restoring the hub&rdquo; has
                        the steps.
                    </p>
                </details>
            </section>

            <section className="space-y-3">
                <SectionHeader
                    title="Hub backups"
                    description={
                        <>
                            Every night at {hour} the hub seals its database, its SSH and WireGuard keys and its APP_KEY
                            with your recovery key and sends them to every{' '}
                            <Link href="/s3" className="text-accent-ink hover:underline">
                                S3 destination
                            </Link>
                            . The newest {schedule.keep} are kept.
                        </>
                    }
                />
                {hub_report && (
                    <div className="text-sm">
                        <StandingCell report={hub_report} />
                    </div>
                )}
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
