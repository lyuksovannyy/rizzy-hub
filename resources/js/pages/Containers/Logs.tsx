import { router } from '@inertiajs/react';

import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';

interface Props {
    server: string;
    name: string;
    logs: string;
    error: string | null;
    tail: number;
}

export default function ContainerLogs({ server, name, logs, error, tail }: Props) {
    return (
        <AppLayout title={`${name} logs`} wide>
            <PageHeader
                back={{ href: `/containers?server=${server}`, label: 'Containers' }}
                icon="containers"
                title={name}
                description={`Last ${tail} lines`}
                actions={
                    <button className="btn-ghost" onClick={() => router.reload({ only: ['logs', 'error'] })}>
                        Refresh
                    </button>
                }
            />
            {error && <div className="card text-sm text-danger">{error}</div>}
            <pre className="max-h-[75vh] overflow-auto rounded-xl border border-line bg-code p-4 font-mono text-xs leading-relaxed whitespace-pre-wrap text-fg">
                {logs || 'No output.'}
            </pre>
        </AppLayout>
    );
}
