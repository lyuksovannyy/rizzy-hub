import { Link, router } from '@inertiajs/react';
import type { ReactNode } from 'react';

import Badge from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import type { ProjectService } from '@/types';

export interface DetectedDatabase {
    service: string;
    engine: string;
    database: string | null;
}

export default function DatabasesTab({
    service,
    detected,
    draftError,
    addDatabaseMenu,
}: {
    service: ProjectService;
    detected: DetectedDatabase[];
    draftError: string | null;
    addDatabaseMenu: ReactNode;
}) {
    return (
        <section className="card space-y-3">
            <div className="flex flex-wrap items-center gap-2">
                <h2 className="font-medium">Databases in this file</h2>
                <div className="ml-auto">{addDatabaseMenu}</div>
            </div>
            {draftError && <p className="text-sm text-danger">{draftError}</p>}
            {detected.length === 0 && (
                <p className="text-sm text-fg-muted">
                    This service runs no database. Add one and the hub writes its Compose block, a password and the
                    connection URL for your app, then backs it up with dumps.
                </p>
            )}
            {detected.map((found) => (
                <div key={found.service} className="flex flex-wrap items-center gap-3 text-sm">
                    <Badge>{found.engine}</Badge>
                    <span className="font-mono">{found.service}</span>
                    {found.database ? (
                        <Link
                            href={`/databases/${found.database}`}
                            className="tap ml-auto text-xs text-accent-ink hover:underline"
                        >
                            Managed: dumps, backups, restore
                        </Link>
                    ) : (
                        <Button
                            variant="ghost"
                            className="ml-auto"
                            onClick={() =>
                                router.post(
                                    `/services/${service.uuid}/databases`,
                                    { name: found.service },
                                    { preserveScroll: true },
                                )
                            }
                        >
                            Manage it
                        </Button>
                    )}
                </div>
            ))}
            <p className="text-xs text-fg-subtle">
                Databases in the file are managed when you save it, so backups dump them consistently instead of copying
                raw files. The file itself is never changed behind your back.
            </p>
        </section>
    );
}
