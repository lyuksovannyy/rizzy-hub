import { router, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import Button from '@/components/ui/Button';
import EntityName from '@/components/ui/EntityName';
import type { Answer, Machine } from '@/types/containers';

/** Something found on a machine, with the machine it is on. */
export type Placed<T> = T & { machine: Machine };

export interface Fleet<T> {
    machines: Machine[];
    rows: Placed<T>[];
    /** Machines that haven't answered yet. */
    waiting: Machine[];
    failed: { machine: Machine; error: string }[];
}

/** The deferred prop a machine's answer arrives in. */
export const answerOf = (machine: Machine) => `on_${machine.id}`;

/** Every machine's answer in one list. Each comes in a request of its own, so they arrive one by one. */
export function useFleet<T>(): Fleet<T> {
    const props = usePage<{ machines: Machine[] }>().props as { machines: Machine[] } & Record<string, unknown>;
    const { machines } = props;
    const answers = machines.map((machine) => ({ machine, answer: props[answerOf(machine)] as Answer<T> | undefined }));

    return {
        machines,
        rows: answers.flatMap(({ machine, answer }) => answer?.rows.map((row) => ({ ...row, machine })) ?? []),
        waiting: answers.filter(({ answer }) => !answer).map(({ machine }) => machine),
        failed: answers.flatMap(({ machine, answer }) => (answer?.error ? [{ machine, error: answer.error }] : [])),
    };
}

/** Asks machines again, each on its own, so a slow one holds nobody up. */
export function askAgain(machines: Machine[], onFinish?: (machine: Machine) => void) {
    for (const machine of machines) {
        router.reload({ only: [answerOf(machine)], onFinish: () => onFinish?.(machine) });
    }
}

const names = (machines: Machine[]) =>
    machines.length > 3 ? `${machines.length} machines` : machines.map((machine) => machine.name).join(', ');

/** Which machines the list is still waiting for. */
export function Waiting({ machines }: { machines: Machine[] }) {
    return machines.length === 0 ? null : (
        <p role="status" className="text-xs text-fg-muted">
            Waiting for {names(machines)}…
        </p>
    );
}

/**
 * The machines that could not be read, in one line for a list's `error`. One tells its reason at
 * once; the reasons of several are folded, so the rows of the others stay in view.
 */
export function failures(
    { rows, machines, waiting, failed }: Fleet<unknown>,
    many: string,
    onRetry: () => void,
): ReactNode {
    if (failed.length === 0) return undefined;
    const [{ machine, error }] = failed;
    const silent = new Set([...waiting, ...failed.map((failure) => failure.machine)].map(({ id }) => id));
    const answered = machines.filter(({ id }) => !silent.has(id));

    return (
        <div className="space-y-2">
            <div className="flex flex-wrap items-start gap-3">
                {failed.length === 1 ? (
                    <p className="min-w-0 flex-1 basis-40">
                        <span className="font-medium">Could not read {machine.name}.</span>{' '}
                        <span className="text-fg-muted">{error}</span>
                    </p>
                ) : (
                    <details className="group min-w-0 flex-1 basis-40">
                        <summary className="cursor-pointer">
                            <span className="font-medium">Could not read {failed.length} machines.</span>{' '}
                            <span className="mr-1 text-fg-muted group-open:hidden">Show why</span>
                            <span className="mr-1 hidden text-fg-muted group-open:inline">Hide why</span>
                        </summary>
                        <ul className="space-y-1 pt-1">
                            {failed.map((failure) => (
                                <li key={failure.machine.id}>
                                    <span className="font-medium">{failure.machine.name}: </span>
                                    <span className="text-fg-muted">{failure.error}</span>
                                </li>
                            ))}
                        </ul>
                    </details>
                )}
                <Button type="button" variant="ghost" size="sm" className="-my-1 shrink-0" onClick={onRetry}>
                    Ask again
                </Button>
            </div>
            {rows.length === 0 && answered.length > 0 && (
                <p>
                    No {many} on the machines that answered: {names(answered)}.
                </p>
            )}
        </div>
    );
}

export const machineOptions = (machines: Machine[]) =>
    machines.map((machine) => ({ value: machine.id, label: machine.name }));

/** A machine as its owner made it look, in a column or in a group's header. */
export const machineName = (machine: Machine) => <EntityName name={machine.name} look={machine} fallback="servers" />;

/** The groups of a list by server. One that could not be read keeps its header. */
export const serverGroups = (machines: Machine[], failed: Fleet<unknown>['failed']) =>
    machines.map((machine) => ({
        key: machine.id,
        label: machine.name,
        keepEmpty: isFailed(machine.id, failed),
    }));

export const isFailed = (id: string, failed: Fleet<unknown>['failed']) =>
    failed.some(({ machine }) => machine.id === id);

export const notRead = <span className="text-danger">Could not be read</span>;
