import Badge from '@/components/ui/Badge';
import type { Tone } from '@/components/ui/Badge';

const colors: Record<string, string> = {
    running: 'bg-success',
    succeeded: 'bg-success',
    deploying: 'bg-info animate-pulse',
    queued: 'bg-info animate-pulse',
    removing: 'bg-info animate-pulse',
    adopted: 'bg-success',
    stopped: 'bg-fg-subtle',
    failed: 'bg-danger',
};

export default function StatusDot({ status }: { status: string }) {
    return <span className={`inline-block h-2 w-2 shrink-0 rounded-full ${colors[status] ?? 'bg-warning'}`} />;
}

const serverStates: Record<string, { label: string; tone: Tone }> = {
    ready: { label: 'Ready', tone: 'success' },
    new: { label: 'Not set up', tone: 'info' },
    'needs-attention': { label: 'Needs attention', tone: 'warning' },
    unreachable: { label: 'Unreachable', tone: 'danger' },
};

/** A server's state in words and colour, so it never rests on a dot alone. */
export function ServerStatus({ status }: { status: string }) {
    const state = serverStates[status] ?? { label: status, tone: 'neutral' as Tone };

    return <Badge tone={state.tone}>{state.label}</Badge>;
}
