import { Link } from '@inertiajs/react';

import type { StackInfo } from '@/components/services/shared';
import StatusDot from '@/components/StatusDot';
import Time from '@/components/ui/Time';
import type { Container, Deployment, VolumeKind } from '@/types';

const volumeNote: Record<VolumeKind, string> = {
    named: 'backed up',
    external: 'shared with other services, not backed up',
    bind: 'host path, not backed up',
};

export default function OverviewTab({
    target,
    containers,
    deployments,
    stack,
    onAllDeployments,
}: {
    target: string;
    containers: { list: Container[]; error: string | null };
    deployments: Deployment[];
    stack: StackInfo;
    onAllDeployments: () => void;
}) {
    const latest = deployments[0];

    return (
        <>
            <section className="card space-y-2">
                <h2 className="font-medium">Containers</h2>
                {containers.error && <p className="text-sm text-danger">{containers.error}</p>}
                {!containers.error && containers.list.length === 0 && (
                    <p className="text-sm text-fg-subtle">Nothing running yet. Deploy to start it.</p>
                )}
                {containers.list.map((container) => (
                    <div key={container.id} className="flex flex-wrap items-center gap-3 text-sm">
                        <StatusDot status={container.state === 'running' ? 'running' : 'stopped'} />
                        <span className="min-w-0 font-mono break-all">{container.name}</span>
                        <span className="min-w-0 break-all text-fg-subtle">{container.image}</span>
                        <span className="text-fg-subtle">{container.ports.join(', ')}</span>
                        <span className="text-xs text-fg-subtle">{container.status}</span>
                        <Link
                            href={`/containers/${target}/${container.name}/logs`}
                            className="tap ml-auto text-xs text-accent-ink hover:underline"
                        >
                            Logs
                        </Link>
                    </div>
                ))}
            </section>

            {latest && (
                <section className="card space-y-2">
                    <div className="flex flex-wrap items-center gap-3">
                        <h2 className="font-medium">Last deployment</h2>
                        <StatusDot status={latest.status === 'running' ? 'deploying' : latest.status} />
                        <span className="text-sm text-fg-muted">
                            {latest.action} · {latest.status}
                        </span>
                        <Time value={latest.created_at} className="ml-auto text-xs text-fg-subtle" />
                    </div>
                    <LogTail log={latest.log} />
                    {deployments.length > 1 && (
                        <button
                            type="button"
                            className="tap text-xs text-accent-ink hover:underline"
                            onClick={onAllDeployments}
                        >
                            All deployments
                        </button>
                    )}
                </section>
            )}

            <section className="card space-y-2">
                <h2 className="font-medium">Volumes</h2>
                {stack.volumes.length === 0 && <p className="text-sm text-fg-subtle">This service keeps no data.</p>}
                {stack.volumes.map((volume) => (
                    <div key={`${volume.service}-${volume.target}`} className="flex flex-wrap gap-3 text-sm">
                        <span className="font-mono">{volume.source}</span>
                        <span className="text-fg-subtle">
                            → {volume.service}:{volume.target}
                        </span>
                        <span
                            className={`ml-auto text-xs ${volume.kind === 'named' ? 'text-fg-subtle' : 'text-warning'}`}
                        >
                            {volumeNote[volume.kind]}
                        </span>
                    </div>
                ))}
            </section>
        </>
    );
}

/** The end of a log, where a failure usually explains itself. */
function LogTail({ log }: { log: string | null }) {
    const lines = (log ?? 'Waiting…').trimEnd().split('\n');
    return (
        <pre className="max-h-64 overflow-auto rounded-lg border border-line bg-code p-3 font-mono text-xs whitespace-pre-wrap text-fg">
            {lines.slice(-20).join('\n')}
        </pre>
    );
}
