import StatusDot from '@/components/StatusDot';
import Pagination from '@/components/ui/Pagination';
import type { Paged } from '@/components/ui/Pagination';
import Time from '@/components/ui/Time';
import type { Deployment } from '@/types';

/** `page` belongs to the service page, so the reader's place survives a look at another tab. */
export default function DeploymentsTab({ page }: { page: Paged<Deployment> }) {
    return (
        <section className="card space-y-2">
            {page.total === 0 && <p className="text-sm text-fg-subtle">None yet.</p>}
            {page.items.map((deployment, index) => (
                <details key={deployment.id} open={index === 0} className="text-sm">
                    <summary className="flex cursor-pointer items-center gap-3 py-1">
                        <StatusDot status={deployment.status === 'running' ? 'deploying' : deployment.status} />
                        <span className="font-medium">{deployment.action}</span>
                        <span className="text-fg-muted">{deployment.status}</span>
                        <Time value={deployment.created_at} className="ml-auto text-xs text-fg-subtle" />
                    </summary>
                    <pre className="mt-2 max-h-96 overflow-auto rounded-lg border border-line bg-code p-3 font-mono text-xs whitespace-pre-wrap text-fg">
                        {deployment.log ?? 'Waiting…'}
                    </pre>
                </details>
            ))}
            <Pagination state={page} label="Deployments" />
        </section>
    );
}
