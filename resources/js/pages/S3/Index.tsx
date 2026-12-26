import { useState } from 'react';

import DestinationDialog from '@/components/s3/DestinationDialog';
import DestinationList from '@/components/s3/DestinationList';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import AppLayout from '@/layouts/AppLayout';
import type { DestinationRow } from '@/types/inventories';

export default function S3Index({ destinations }: { destinations: DestinationRow[] }) {
    const [editing, setEditing] = useState<DestinationRow | 'new' | null>(null);
    const add = (
        <>
            <Button variant="ghost" href="/apps/garage?install=1">
                Install Garage
            </Button>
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
                onEdit={setEditing}
                empty={
                    <EmptyState icon="s3" title="No S3 storage yet">
                        <p>
                            Backups need somewhere to go. Add an S3-compatible bucket, or install Garage on one of your
                            servers.
                        </p>
                        <div className="mt-4 flex flex-wrap justify-center gap-2">{add}</div>
                    </EmptyState>
                }
            />
            <DestinationDialog destination={editing} onClose={() => setEditing(null)} />
        </AppLayout>
    );
}
