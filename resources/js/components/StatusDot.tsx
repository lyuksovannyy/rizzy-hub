import Badge from '@/components/ui/Badge';
import type { Tone } from '@/components/ui/Badge';

const colors: Record<string, string> = {
    running: 'bg-success',
    succeeded: 'bg-success',
    deploying: 'bg-info animate-pulse',
    waiting: 'bg-info animate-pulse',
    queued: 'bg-info animate-pulse',
    removing: 'bg-info animate-pulse',
    adopted: 'bg-success',
    stopped: 'bg-fg-subtle',
    new: 'border border-fg-subtle',
    failed: 'bg-danger',
    down: 'bg-danger',
    missing: 'bg-danger',
};

const labels: Record<string, string> = { new: 'Not deployed yet' };

/** A service, database or job status slug in words: "not deployed yet", "running". */
export function statusLabel(status: string): string {
    const words = labels[status] ?? status.replaceAll('-', ' ');
    return words.charAt(0).toUpperCase() + words.slice(1);
}

export default function StatusDot({ status }: { status: string }) {
    return (
        <span
            role="img"
            aria-label={statusLabel(status)}
            title={statusLabel(status)}
            className={`inline-block h-2 w-2 shrink-0 rounded-full ${colors[status] ?? 'bg-warning'}`}
        />
    );
}

const serverStates: Record<string, { label: string; tone: Tone }> = {
    ready: { label: 'Ready', tone: 'success' },
    new: { label: 'Not set up', tone: 'info' },
    'needs-attention': { label: 'Needs attention', tone: 'warning' },
    unreachable: { label: 'Unreachable', tone: 'danger' },
};

/** A server's state in words and colour, so it never rests on a dot alone. */
export function ServerStatus({ status }: { status: string }) {
    const state = serverStates[status] ?? { label: statusLabel(status), tone: 'neutral' as Tone };

    return <Badge tone={state.tone}>{state.label}</Badge>;
}
