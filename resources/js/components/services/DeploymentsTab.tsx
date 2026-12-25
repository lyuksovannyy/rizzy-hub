import { Link, router } from '@inertiajs/react';
import { useState } from 'react';

import DeploymentList from '@/components/history/DeploymentList';
import { Checkbox } from '@/components/ui/base/checkbox';
import EmptyState from '@/components/ui/EmptyState';
import type { DeploymentRow, Paged } from '@/types/history';

export default function DeploymentsTab({
    service,
    deployments,
    busy,
}: {
    service: { uuid: string; auto_rollback: boolean };
    deployments: Paged<DeploymentRow>;
    busy: string | null;
}) {
    return (
        <section className="space-y-3">
            <DeploymentList
                deployments={deployments}
                busy={busy}
                empty={
                    <EmptyState icon="clock" title="Not deployed yet">
                        Deploy starts the containers. Every deploy, stop, restore and rollback is kept here with its
                        log.
                    </EmptyState>
                }
            />
            <AutoRollback service={service} />
            <p className="text-xs text-fg-muted">
                <Link href="/deployments" className="tap text-accent-ink hover:underline">
                    Deployments of every service
                </Link>
            </p>
        </section>
    );
}

function AutoRollback({ service }: { service: { uuid: string; auto_rollback: boolean } }) {
    const [asked, setAsked] = useState<boolean | null>(null);

    return (
        <div className="card">
            <label className="flex items-start gap-3 text-sm">
                <Checkbox
                    checked={asked ?? service.auto_rollback}
                    aria-describedby="auto-rollback-help"
                    onCheckedChange={(enabled) =>
                        router.put(
                            `/services/${service.uuid}/auto-rollback`,
                            { enabled },
                            {
                                preserveScroll: true,
                                onStart: () => setAsked(enabled),
                                onFinish: () => setAsked(null),
                            },
                        )
                    }
                />
                <span className="font-medium">Roll back when a deploy fails</span>
            </label>
            <p id="auto-rollback-help" className="mt-1 max-w-prose pl-8 text-xs text-fg-muted">
                If a deploy fails after it replaced containers, the hub returns once to the last good deployment and
                notifies you. Data the failed version changed stays changed. The service gets the older Compose file and
                variables back; those of the failed deploy stay with it, and &ldquo;Load its settings&rdquo; in its menu
                brings them back.
            </p>
        </div>
    );
}
