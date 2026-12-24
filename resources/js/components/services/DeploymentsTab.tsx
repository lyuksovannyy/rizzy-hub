import { Link } from '@inertiajs/react';

import DeploymentList from '@/components/history/DeploymentList';
import EmptyState from '@/components/ui/EmptyState';
import type { DeploymentRow, Paged } from '@/types/history';

export default function DeploymentsTab({ deployments }: { deployments: Paged<DeploymentRow> }) {
    return (
        <section className="space-y-3">
            <DeploymentList
                deployments={deployments}
                empty={
                    <EmptyState icon="clock" title="Not deployed yet">
                        Deploy starts the containers. Every deploy, stop and restore is kept here with its log.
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
