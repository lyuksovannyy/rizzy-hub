import DeploymentList from '@/components/history/DeploymentList';
import EmptyState from '@/components/ui/EmptyState';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import { useFollow } from '@/lib/useFollow';
import type { DeploymentRow, Paged } from '@/types/history';

export default function DeploymentsIndex({
    deployments,
    active,
    projects,
}: {
    deployments: Paged<DeploymentRow>;
    active: boolean;
    projects: string[];
}) {
    useFollow(active, ['deployments', 'active']);

    return (
        <AppLayout title="Deployments" crumbs={[{ label: 'Deployments' }]}>
            <PageHeader
                icon="clock"
                title="Deployments"
                description="Every deploy, stop, restore and removal, over all projects."
            />
            <DeploymentList
                deployments={deployments}
                projects={projects}
                empty={
                    <EmptyState icon="clock" title="Nothing deployed yet">
                        Deploy a service from its project, and it shows up here with its log.
                    </EmptyState>
                }
            />
        </AppLayout>
    );
}
