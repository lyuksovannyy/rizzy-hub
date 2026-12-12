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
                <Link href={`/containers?server=${server}`} className="text-sm text-zinc-400 hover:text-white">
                    ← Containers
                </Link>
                <h1 className="font-semibold">{name}</h1>
                <span className="text-xs text-zinc-500">last {tail} lines</span>
                <button className="btn-ghost ml-auto" onClick={() => router.reload({ only: ['logs', 'error'] })}>
                    Refresh
                </button>
            </div>
            {error && <div className="card text-sm text-red-300">{error}</div>}
            <pre className="max-h-[75vh] overflow-auto rounded-xl border border-zinc-800 bg-black p-4 font-mono text-xs leading-relaxed whitespace-pre-wrap text-zinc-300">
                {logs || 'No output.'}
            </pre>
        </AppLayout>
    );
}
