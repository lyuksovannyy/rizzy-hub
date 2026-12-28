import { renderToStaticMarkup } from 'react-dom/server';
import { expect, test } from 'vite-plus/test';

import Status, { stateOf, states, statusLabel } from '@/components/ui/Status';
import StatusCounts from '@/components/ui/StatusCounts';
import { containerStatuses, workloadStatuses } from '@/lib/workload';

/** Section 4 of DESIGN.md, as "values: label, tone, icon". */
const design = `
    running adopted: Healthy, success, activity
    unhealthy: Unhealthy, danger, activity
    down: Down, warning, activity
    missing: Missing, danger, missing
    failed fail: Failed, danger, failed
    dead: Dead, danger, failed
    partial: Partial, warning, warning
    needs-attention: Needs attention, warning, caution
    incomplete: Incomplete, warning, caution
    warn: Warning, warning, caution
    pending: Pending, warning, caution
    expiring: Expiring, warning, expiring
    expired: Expired, danger, expiring
    unreachable: Unreachable, danger, unreachable
    suspended: Suspended, danger, lock
    restarting: Restarting, info, restart
    starting: Starting, info, restart
    updating: Updating, info, update
    deploying: Deploying, info, deploy
    installing: Installing, info, deploy
    pushing: Pushing, info, deploy
    restoring: Restoring, info, history
    backing_up: Backing up, info, backups
    queued: Queued, info, clock
    waiting: Waiting, info, clock
    checking: Checking, info, progress
    verifying: Verifying, info, progress
    setting_up: Being set up, info, progress
    creating_admin: Creating the admin, info, progress
    saving: Saving, info, progress
    wiring: Connecting, info, progress
    removing: Removing, info, delete
    deleting: Deleting, info, delete
    forgetting: Forgetting, info, delete
    stopping: Stopping, info, stop
    cancelling: Cancelling, info, stop
    ready: Ready, success, done
    succeeded: Succeeded, success, done
    connected wired: Connected, success, done
    active: Active, success, done
    valid: Valid, success, done
    ok: OK, success, done
    on: On, success, done
    stopped exited: Stopped, neutral, stop
    off: Off, neutral, stop
    cancelled: Cancelled, neutral, stop
    paused: Paused, neutral, pause
    new: Not deployed yet, neutral, unknown
    created: Not started, neutral, unknown
    not_wired: Not connected, neutral, unknown
    not_supported: Not supported, neutral, unknown
    waiting_for_authentik: Waiting for Authentik, neutral, unknown
    unknown: Unknown, neutral, unknown
    protected: Protected, success, done
    missed: Missed, warning, expiring
    stale: Too old, danger, expiring
    nowhere: Nowhere to go, danger, failed
    unreadable: Can't be read, danger, failed
    nothing: Nothing to back up, neutral, unknown
    scheduled: Scheduled, neutral, clock
    idle: Not running, neutral, stop
    available: Update available, info, update
    current: Up to date, success, done
`;

test('every status has the word, tone and icon the design gives it', () => {
    const expected = design
        .trim()
        .split('\n')
        .flatMap((line) => {
            const [values, looks] = line.trim().split(': ');
            const [label, tone, icon] = looks.split(', ');
            return values.split(' ').map((value) => [value, { label, tone, icon }] as const);
        });

    expect(
        Object.fromEntries(
            Object.entries(states).map(([value, { label, tone, icon }]) => [value, { label, tone, icon }]),
        ),
    ).toEqual(Object.fromEntries(expected));
    // What happens now pulses; an update that waits to be made doesn't happen now.
    for (const [value, { tone, live }] of Object.entries(states)) {
        expect(Boolean(live), value).toBe(tone === 'info' && value !== 'available');
    }
});

test('a job that runs is not healthy, and an unknown status claims nothing', () => {
    expect(stateOf('running', 'job')).toMatchObject({ label: 'In progress', icon: 'progress', live: true });
    expect(statusLabel('running', 'server')).toBe('Healthy');
    expect(statusLabel('new', 'server')).toBe('Not set up');
    expect(stateOf('half_way')).toEqual({ label: 'Half way', tone: 'neutral', icon: 'unknown' });
    expect(statusLabel('constructor')).toBe('Constructor');
});

test('the word always stands beside the icon', () => {
    const states = [...new Set([...workloadStatuses, ...containerStatuses])];
    for (const value of states) {
        for (const variant of ['dot', 'badge'] as const) {
            const html = renderToStaticMarkup(<Status value={value} variant={variant} />);
            expect(html).toContain('aria-hidden="true"');
            expect(html).toContain(`>${statusLabel(value)}</span>`);
        }
    }
    expect(renderToStaticMarkup(<Status value="partial" detail="2 of 3 copies" hint="Look" />)).toMatch(
        /title="Look".*Partial: 2 of 3 copies/,
    );
});

test('a group of services is told in one line', () => {
    const html = renderToStaticMarkup(
        <StatusCounts services={['down', 'running', 'running'].map((status) => ({ status }))} />,
    );
    expect(html.replaceAll(/<[^>]*>/g, '|').replaceAll(/\|+/g, '|')).toBe('|2| healthy|1| down|');
    expect(renderToStaticMarkup(<StatusCounts services={[]} />)).toBe('');
});
