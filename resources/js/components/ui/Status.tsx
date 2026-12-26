import Badge from '@/components/ui/Badge';
import type { Tone } from '@/components/ui/Badge';
import { cn } from '@/lib/utils';

/** What the status belongs to: a running service is fine, a running job isn't finished. */
export type StatusKind = 'service' | 'job' | 'server' | 'check';

interface State {
    label: string;
    tone: Tone;
    /** Happening right now; the only dots that pulse. */
    live?: boolean;
}

const now = (label: string): State => ({ label, tone: 'info', live: true });

/** The one status map of the panel, described in DESIGN.md. A new status goes here, never into a page. */
const states: Record<string, State> = {
    running: { label: 'Running', tone: 'success' },
    ready: { label: 'Ready', tone: 'success' },
    succeeded: { label: 'Succeeded', tone: 'success' },
    connected: { label: 'Connected', tone: 'success' },
    adopted: { label: 'Running', tone: 'success' },
    active: { label: 'Active', tone: 'success' },
    valid: { label: 'Valid', tone: 'success' },
    ok: { label: 'OK', tone: 'success' },
    on: { label: 'On', tone: 'success' },
    wired: { label: 'Connected', tone: 'success' },

    queued: now('Queued'),
    waiting: now('Waiting'),
    deploying: now('Deploying'),
    removing: now('Removing'),
    checking: now('Checking'),
    installing: now('Installing'),
    setting_up: now('Being set up'),
    restarting: now('Restarting'),
    restoring: now('Restoring'),
    backing_up: now('Backing up'),
    starting: now('Starting'),
    stopping: now('Stopping'),
    deleting: now('Deleting'),
    cancelling: now('Cancelling'),
    creating_admin: now('Creating the admin'),
    verifying: now('Verifying'),
    pushing: now('Pushing'),
    saving: now('Saving'),
    wiring: now('Connecting'),

    pending: { label: 'Pending', tone: 'warning' },
    partial: { label: 'Partial', tone: 'warning' },
    'needs-attention': { label: 'Needs attention', tone: 'warning' },
    incomplete: { label: 'Incomplete', tone: 'warning' },
    expiring: { label: 'Expiring', tone: 'warning' },
    unhealthy: { label: 'Unhealthy', tone: 'warning' },
    warn: { label: 'Warning', tone: 'warning' },

    failed: { label: 'Failed', tone: 'danger' },
    fail: { label: 'Failed', tone: 'danger' },
    dead: { label: 'Dead', tone: 'danger' },
    down: { label: 'Down', tone: 'danger' },
    missing: { label: 'Missing', tone: 'danger' },
    unreachable: { label: 'Unreachable', tone: 'danger' },
    expired: { label: 'Expired', tone: 'danger' },
    suspended: { label: 'Suspended', tone: 'danger' },

    off: { label: 'Off', tone: 'neutral' },
    stopped: { label: 'Stopped', tone: 'neutral' },
    cancelled: { label: 'Cancelled', tone: 'neutral' },
    exited: { label: 'Stopped', tone: 'neutral' },
    created: { label: 'Not started', tone: 'neutral' },
    paused: { label: 'Paused', tone: 'neutral' },
    new: { label: 'Not deployed yet', tone: 'neutral' },
    not_wired: { label: 'Not connected', tone: 'neutral' },
    not_supported: { label: 'Not supported', tone: 'neutral' },
    waiting_for_authentik: { label: 'Waiting for Authentik', tone: 'neutral' },
};

const byKind: Partial<Record<StatusKind, Record<string, State>>> = {
    job: { running: now('In progress') },
    server: { new: { label: 'Not set up', tone: 'neutral' } },
};

function stateOf(value: string, kind: StatusKind): State {
    const known = byKind[kind]?.[value] ?? states[value];
    if (known) return known;
    // A status nobody mapped is shown as it is, in the colour that claims nothing.
    const words = value.replaceAll(/[-_]/g, ' ');
    return { label: words.charAt(0).toUpperCase() + words.slice(1), tone: 'neutral' };
}

/** A status in words, e.g. for a filter's options. */
export const statusLabel = (value: string, kind: StatusKind = 'service') => stateOf(value, kind).label;

const dots: Record<Tone, string> = {
    success: 'bg-success',
    info: 'bg-info',
    warning: 'bg-warning',
    danger: 'bg-danger',
    neutral: 'bg-fg-subtle',
    accent: 'bg-accent',
};

/** A dot and a word, or the same as a badge; `detail` says more, like "2 of 3 copies". */
export default function Status({
    value,
    kind = 'service',
    variant = 'dot',
    detail,
}: {
    value: string;
    kind?: StatusKind;
    variant?: 'dot' | 'badge';
    detail?: string;
}) {
    const state = stateOf(value, kind);
    const dot = (
        <span
            aria-hidden
            className={cn('size-2 shrink-0 rounded-full', dots[state.tone], state.live && 'motion-safe:animate-pulse')}
        />
    );
    const words = detail ? `${state.label}: ${detail}` : state.label;

    return variant === 'badge' ? (
        <Badge tone={state.tone}>
            {dot}
            {words}
        </Badge>
    ) : (
        <span className="inline-flex items-center gap-2 in-data-roomy:whitespace-nowrap">
            {dot}
            {/* A long detail wraps to two lines, not to a tower of words. */}
            <span className={cn(words.length > 20 && 'min-w-[12ch]')}>{words}</span>
        </span>
    );
}
