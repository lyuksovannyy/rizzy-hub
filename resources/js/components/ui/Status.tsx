import Badge from '@/components/ui/Badge';
import type { Tone } from '@/components/ui/Badge';
import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import { cn } from '@/lib/utils';

/** What the status belongs to: a running service is fine, a running job isn't finished. */
export type StatusKind = 'service' | 'job' | 'server' | 'check';

export interface State {
    label: string;
    tone: Tone;
    icon: IconName;
    /** Happening right now; the only icons that pulse. */
    live?: boolean;
}

const as =
    (tone: Tone, icon: IconName, live?: boolean) =>
    (label: string): State => ({ label, tone, icon, live });

const fine = as('success', 'done');
const off = as('neutral', 'stop');
const nothingYet = as('neutral', 'unknown');
const look = as('warning', 'caution');
const broken = as('danger', 'failed');
const deploying = as('info', 'deploy', true);
const inProgress = as('info', 'progress', true);

/**
 * The one status map of the panel, described in DESIGN.md. A new status goes here, never into a
 * page. Healthy, Unhealthy and Down share the pulse, so an icon never stands without its word.
 */
export const states: Record<string, State> = {
    running: as('success', 'activity')('Healthy'),
    adopted: as('success', 'activity')('Healthy'),
    unhealthy: as('danger', 'activity')('Unhealthy'),
    down: as('warning', 'activity')('Down'),
    missing: as('danger', 'missing')('Missing'),
    failed: broken('Failed'),
    fail: broken('Failed'),
    dead: broken('Dead'),
    partial: as('warning', 'warning')('Partial'),
    unreachable: as('danger', 'unreachable')('Unreachable'),
    suspended: as('danger', 'lock')('Suspended'),

    pending: look('Pending'),
    'needs-attention': look('Needs attention'),
    incomplete: look('Incomplete'),
    warn: look('Warning'),
    expiring: as('warning', 'expiring')('Expiring'),
    expired: as('danger', 'expiring')('Expired'),

    restarting: as('info', 'restart', true)('Restarting'),
    starting: as('info', 'restart', true)('Starting'),
    updating: as('info', 'update', true)('Updating'),
    deploying: deploying('Deploying'),
    installing: deploying('Installing'),
    pushing: deploying('Pushing'),
    restoring: as('info', 'history', true)('Restoring'),
    backing_up: as('info', 'backups', true)('Backing up'),
    queued: as('info', 'clock', true)('Queued'),
    waiting: as('info', 'clock', true)('Waiting'),
    checking: inProgress('Checking'),
    verifying: inProgress('Verifying'),
    setting_up: inProgress('Being set up'),
    creating_admin: inProgress('Creating the admin'),
    saving: inProgress('Saving'),
    wiring: inProgress('Connecting'),
    removing: as('info', 'delete', true)('Removing'),
    deleting: as('info', 'delete', true)('Deleting'),
    forgetting: as('info', 'delete', true)('Forgetting'),
    stopping: as('info', 'stop', true)('Stopping'),
    cancelling: as('info', 'stop', true)('Cancelling'),

    ready: fine('Ready'),
    succeeded: fine('Succeeded'),
    connected: fine('Connected'),
    wired: fine('Connected'),
    active: fine('Active'),
    valid: fine('Valid'),
    ok: fine('OK'),
    on: fine('On'),

    stopped: off('Stopped'),
    exited: off('Stopped'),
    off: off('Off'),
    cancelled: off('Cancelled'),
    paused: as('neutral', 'pause')('Paused'),
    new: nothingYet('Not deployed yet'),
    created: nothingYet('Not started'),
    not_wired: nothingYet('Not connected'),
    not_supported: nothingYet('Not supported'),
    waiting_for_authentik: nothingYet('Waiting for Authentik'),
    unknown: nothingYet('Unknown'),

    // How well a service is backed up.
    protected: fine('Protected'),
    missed: as('warning', 'expiring')('Missed'),
    stale: as('danger', 'expiring')('Too old'),
    nowhere: broken('Nowhere to go'),
    unreadable: broken("Can't be read"),
    nothing: nothingYet('Nothing to back up'),
    scheduled: as('neutral', 'clock')('Scheduled'),
    idle: off('Not running'),

    // Whether a newer image is out.
    available: as('info', 'update')('Update available'),
    current: fine('Up to date'),
};

const byKind: Partial<Record<StatusKind, Record<string, State>>> = {
    job: { running: inProgress('In progress') },
    server: { new: nothingYet('Not set up') },
};

export function stateOf(value: string, kind: StatusKind = 'service'): State {
    const known = byKind[kind]?.[value] ?? (Object.hasOwn(states, value) ? states[value] : undefined);
    if (known) return known;
    // A status nobody mapped is shown as it is, in the colour that claims nothing.
    const words = value.replaceAll(/[-_]/g, ' ');
    return nothingYet(words.charAt(0).toUpperCase() + words.slice(1));
}

/** A status in words, e.g. for a filter's options. */
export const statusLabel = (value: string, kind: StatusKind = 'service') => stateOf(value, kind).label;

/** Whether a status asks for a look: something is broken or works only in part. */
export const isAlarming = (value: string, kind: StatusKind = 'service') =>
    ['danger', 'warning'].includes(stateOf(value, kind).tone);

const inks: Record<Tone, string> = {
    success: 'text-success',
    info: 'text-info',
    warning: 'text-warning-icon',
    danger: 'text-danger',
    neutral: 'text-fg-subtle',
    accent: 'text-accent-ink',
};

/** The icon alone, for a place that writes the word beside it itself, like "3 healthy". */
export function StatusIcon({ state, className }: { state: State; className?: string }) {
    return (
        <Icon
            name={state.icon}
            size={14}
            className={cn(inks[state.tone], state.live && 'motion-safe:animate-pulse', className)}
        />
    );
}

/** An icon and a word, or the same as a badge; `detail` says more, like "2 of 3 copies". */
export default function Status({
    value,
    kind = 'service',
    variant = 'dot',
    detail,
    hint,
}: {
    value: string;
    kind?: StatusKind;
    variant?: 'dot' | 'badge';
    detail?: string;
    /** On hover; nothing a reader needs, because a finger can't get at it. */
    hint?: string;
}) {
    const state = stateOf(value, kind);
    const words = detail ? `${state.label}: ${detail}` : state.label;

    return variant === 'badge' ? (
        <Badge tone={state.tone}>
            <StatusIcon state={state} />
            <span title={hint}>{words}</span>
        </Badge>
    ) : (
        <span title={hint} className="inline-flex gap-1.5 in-data-roomy:whitespace-nowrap">
            {/* As high as one line, so the icon stands beside the first one when the words wrap. */}
            <span className="flex h-lh shrink-0 items-center">
                <StatusIcon state={state} />
            </span>
            {/* A long detail wraps to two lines, not to a tower of words. */}
            <span className={cn('self-baseline', words.length > 20 && 'min-w-[12ch]')}>{words}</span>
        </span>
    );
}
