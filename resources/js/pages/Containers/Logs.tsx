import { Link, router } from '@inertiajs/react';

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
            <div className="flex items-center gap-3">
                <Link href={`/containers?server=${server}`} className="text-sm text-fg-muted hover:text-fg">
                    ← Containers
                </Link>
                <h1 className="font-semibold">{name}</h1>
                <span className="text-xs text-fg-subtle">last {tail} lines</span>
                <button className="btn-ghost ml-auto" onClick={() => router.reload({ only: ['logs', 'error'] })}>
                    Refresh
                </button>
            </div>
            {error && <div className="card text-sm text-danger">{error}</div>}
            <pre className="max-h-[75vh] overflow-auto rounded-xl border border-line border border-line bg-code p-4 font-mono text-xs leading-relaxed whitespace-pre-wrap text-fg">
                {logs || 'No output.'}
            </pre>
        </AppLayout>
    );
}
