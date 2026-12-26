import type { Connection } from '@/types/sso';

/** How a connection is shown: one that works but needs a look isn't green. */
export type Shown = Connection['state'] | 'needs-attention';

/** Worst first, for sorting. */
export const shownStates: Shown[] = [
    'failed',
    'needs-attention',
    'wiring',
    'queued',
    'not_wired',
    'waiting_for_authentik',
    'wired',
];

export const shownState = ({ state, problem }: Connection): Shown =>
    state === 'wired' && problem ? 'needs-attention' : state;

export const isMoving = ({ state }: Connection) => state === 'queued' || state === 'wiring';

/** Whether everyone with an account in Authentik gets in: it was connected before the hub made groups. */
export const isOpen = (line: Connection) => line.state === 'wired' && !line.group;

/** Asked before connecting something that has no group yet: people who use it now may lose their way in. */
export const limitQuestion = (line: Connection): string | undefined =>
    line.connected && !line.group && !isMoving(line)
        ? `Limit ${line.name} to a group? Only Authentik's admin gets in until you add people to that group.`
        : undefined;

/** What the list as a whole lets in. */
export function whoGetsIn(connections: Connection[]): string {
    const open = connections.filter(isOpen).length;
    const admins = 'Authentik’s admins are admins in the apps too.';
    if (open === 0) return `Each lets only the members of its group sign in. ${admins}`;

    return `${open === 1 ? 'One lets' : `${open} let`} in everyone with an account in Authentik until you reconnect ${open === 1 ? 'it' : 'them'}. Anything else you connect lets in only the members of its group. ${admins}`;
}

/** What to say under a state that needs words: what went wrong, else why it can't be connected, else who took it off. */
export function noteOf(line: Connection): string | null {
    if (isMoving(line)) return null;
    if (line.problem) return line.problem;
    // Said once for the whole page, by the setup above the list.
    if (line.state === 'waiting_for_authentik') return null;
    if (line.blocked) return line.blocked;

    return line.off && line.state === 'not_wired' ? 'You disconnected it. It stays so until you connect it.' : null;
}

/** Whether "Connect everything" would do something to it. */
export const isWireable = (line: Connection) =>
    !line.blocked && !line.off && (line.state === 'failed' || line.state === 'not_wired');

/** The request that takes its sign-in away, or null when there is none. */
export function disconnectRequest(line: Connection): { method: 'put' | 'delete'; url: string } | null {
    if (!line.attached) return null;
    if (line.kind === 'panel') return line.wiring ? { method: 'delete', url: `/sso-wirings/${line.wiring}` } : null;
    if (line.kind === 'app') return { method: 'delete', url: `/services/${line.service}/sign-in` };

    return { method: 'put', url: `/service-domains/${line.target.replace('guard:', '')}/guard` };
}

export function disconnectQuestion(line: Connection): string {
    if (line.kind === 'panel') return 'Disconnect the hub? Everyone signs in with a password again.';
    if (line.kind === 'app')
        return `Disconnect ${line.name}? It goes back to its own login, and its group in Authentik is deleted.`;

    return `Disconnect ${line.name}? Whoever reaches it gets in, and its group in Authentik is deleted.`;
}
