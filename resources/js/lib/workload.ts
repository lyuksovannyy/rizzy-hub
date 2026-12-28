import { statusLabel } from '@/components/ui/Status';

/** Every state of a service or a database, in the order they need a look. */
export const workloadStatuses = [
    'failed',
    'unhealthy',
    'missing',
    'down',
    'partial',
    'restarting',
    'updating',
    'deploying',
    'stopping',
    'restoring',
    'removing',
    'stopped',
    'new',
    'running',
];

/** Every state of a container, in the order they need a look. */
export const containerStatuses = [
    'dead',
    'failed',
    'unhealthy',
    'missing',
    'restarting',
    'exited',
    'paused',
    'created',
    'starting',
    'running',
];

const optionsOf = (statuses: string[]) => statuses.map((value) => ({ value, label: statusLabel(value) }));
export const workloadStatusOptions = optionsOf(workloadStatuses);
export const containerStatusOptions = optionsOf(containerStatuses);

/** A status nobody listed goes last: it says nothing, so it must not pass for the worst. */
const urgencyIn =
    (statuses: string[]) =>
    ({ status }: { status: string }) => {
        const at = statuses.indexOf(status);
        return at === -1 ? statuses.length : at;
    };
export const byUrgency = urgencyIn(workloadStatuses);
export const byContainerUrgency = urgencyIn(containerStatuses);

/** Nothing of it runs. A failed deploy or stop is not that: the containers from before it may be up. */
export const isOff = (status: string) => ['new', 'stopped'].includes(status);
/** The hub is doing something to it, so nothing else can start. */
export const isWorking = (status: string) =>
    ['updating', 'deploying', 'stopping', 'restoring', 'removing'].includes(status);

/** Something is wrong with it, and nobody is on it. */
export const isInTrouble = (status: string) =>
    ['failed', 'unhealthy', 'missing', 'down', 'partial', 'restarting'].includes(status);

export interface StatusCount {
    status: string;
    label: string;
    count: number;
}

/** How many services are how, healthy ones first and then the worst: "3 healthy, 1 down". */
export function summarise(services: { status: string }[]): StatusCount[] {
    const words: Record<string, string> = { partial: 'partly down', new: 'not deployed' };
    const wordFor = (status: string, count: number) =>
        status === 'needs-attention' && count > 1
            ? 'need attention'
            : (words[status] ?? statusLabel(status).toLowerCase());
    const counts = new Map<string, number>();
    for (const service of services) {
        // A service without its containers is as down as one whose containers ended.
        const status = service.status === 'missing' ? 'down' : service.status;
        counts.set(status, (counts.get(status) ?? 0) + 1);
    }
    const place = (status: string) => (status === 'running' ? -1 : byUrgency({ status }));

    return [...counts]
        .map(([status, count]) => ({ status, label: wordFor(status, count), count }))
        .sort((a, b) => place(a.status) - place(b.status));
}
