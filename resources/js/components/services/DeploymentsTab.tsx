import { Link } from '@inertiajs/react';

import DeploymentList from '@/components/history/DeploymentList';
import EmptyState from '@/components/ui/EmptyState';
import type { DeploymentRow, Paged } from '@/types/history';

export default function DeploymentsTab({
    deployments,
    busy,
}: {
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
            <p className="text-xs text-fg-muted">
                <Link href="/deployments" className="tap text-accent-ink hover:underline">
                    Deployments of every service
                </Link>
            </p>
        </section>
    );
}
