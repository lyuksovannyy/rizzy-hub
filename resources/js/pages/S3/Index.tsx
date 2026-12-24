import { useState } from 'react';

import DestinationDialog from '@/components/s3/DestinationDialog';
import DestinationList from '@/components/s3/DestinationList';
import InstallGarageDialog from '@/components/s3/InstallGarageDialog';
import type { InstallTarget } from '@/components/s3/InstallGarageDialog';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import AppLayout from '@/layouts/AppLayout';
import type { DestinationRow } from '@/types/inventories';

export default function S3Index({
    destinations,
    servers,
}: {
    destinations: DestinationRow[];
    servers: InstallTarget[];
}) {
    const [editing, setEditing] = useState<DestinationRow | 'new' | null>(null);
    const [installing, setInstalling] = useState(false);
    const canInstall = servers.some(({ runtime }) => runtime === 'podman');
    const add = (
        <>
            {canInstall && (
                <Button type="button" variant="ghost" onClick={() => setInstalling(true)}>
                    Install on a server
                </Button>
            )}
            <Button type="button" icon="add" onClick={() => setEditing('new')}>
                Add destination
            </Button>
        </>
    );

    return (
        <AppLayout title="S3 storage">
            <PageHeader
                icon="s3"
                title="S3 storage"
                description="Every backup goes to every destination, the first one first. Without one, backups stay off."
                actions={destinations.length > 0 && add}
            />
            <SectionNav section="backups" label="Backups" />
            {destinations.length === 1 && (
                <p className="text-sm text-warning">
                    One destination is one copy. Add a second one on another machine for a real backup.
                </p>
            )}
            <DestinationList
                destinations={destinations}
                ordered
                onEdit={setEditing}
                empty={
                    <EmptyState icon="s3" title="No S3 storage yet">
                        <p>
                            Backups need somewhere to go. Add an S3-compatible bucket
                            {canInstall ? ', or install Garage on one of your servers.' : '.'}
                        </p>
                        <div className="mt-4 flex flex-wrap justify-center gap-2">{add}</div>
                    </EmptyState>
                }
            />
            <DestinationDialog destination={editing} onClose={() => setEditing(null)} />
            <InstallGarageDialog open={installing} servers={servers} onClose={() => setInstalling(false)} />
        </AppLayout>
    );
}
