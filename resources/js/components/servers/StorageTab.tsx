import { Link } from '@inertiajs/react';
import { useState } from 'react';

import DestinationDialog from '@/components/s3/DestinationDialog';
import DestinationList from '@/components/s3/DestinationList';
import InstallGarageDialog from '@/components/s3/InstallGarageDialog';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import Reason from '@/components/ui/Reason';
import type { Server } from '@/types';
import type { DestinationRow } from '@/types/inventories';

/** The S3 storage that runs on one server. */
export default function StorageTab({ server, destinations }: { server: Server; destinations: DestinationRow[] }) {
    const [editing, setEditing] = useState<DestinationRow | null>(null);
    const [installing, setInstalling] = useState(false);
    const refused =
        server.runtime === 'docker' ? 'One-click S3 runs on Podman only, and this server runs Docker.' : null;
    const install = (
        <Button type="button" variant="ghost" reason={refused} onClick={() => setInstalling(true)}>
            Install Garage
        </Button>
    );

    return (
        <section aria-labelledby="storage-title" className="space-y-3">
            <div className="flex flex-wrap items-center gap-3">
                <div className="min-w-0 flex-1 basis-64">
                    <h2 id="storage-title" className="text-base font-medium">
                        S3 storage on this server
                    </h2>
                    <p className="max-w-prose text-sm text-fg-muted">
                        Copies of this server&apos;s own apps kept here are lost with it.{' '}
                        <Link href="/s3" className="text-accent-ink hover:underline">
                            All S3 storage
                        </Link>
                    </p>
                </div>
                {destinations.length > 0 && install}
            </div>
            {destinations.length > 0 && <Reason>{refused}</Reason>}
            <DestinationList
                id="server-s3"
                destinations={destinations}
                onEdit={setEditing}
                empty={
                    <EmptyState icon="s3" title="No S3 storage here">
                        <p>Garage gives the hub a bucket on this server to keep backups of the others in.</p>
                        <div className="mt-4 flex flex-col items-center gap-2">
                            {install}
                            <Reason>{refused}</Reason>
                        </div>
                    </EmptyState>
                }
            />
            <DestinationDialog destination={editing} onClose={() => setEditing(null)} />
            <InstallGarageDialog open={installing} servers={[server]} onClose={() => setInstalling(false)} />
        </section>
    );
}
