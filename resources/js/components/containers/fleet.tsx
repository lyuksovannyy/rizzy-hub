import { router, usePage } from '@inertiajs/react';
import type { ReactNode } from 'react';

import Button from '@/components/ui/Button';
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

/** The machines that could not be read, each with its reason, for a list's `error`. */
export function failures(failed: Fleet<unknown>['failed'], onRetry: () => void): ReactNode {
    return failed.length === 0 ? undefined : (
        <div className="space-y-2">
            <p className="font-medium">
                {failed.length === 1
                    ? `Could not read ${failed[0].machine.name}.`
                    : `Could not read ${failed.length} machines.`}{' '}
                <span className="font-normal">Nothing from {failed.length === 1 ? 'it' : 'them'} is listed below.</span>
            </p>
            <ul className="space-y-1">
                {failed.map(({ machine, error }) => (
                    <li key={machine.id}>
                        {failed.length > 1 && <span className="font-medium">{machine.name}: </span>}
                        <span className="text-fg-muted">{error}</span>
                    </li>
                ))}
            </ul>
            <Button type="button" variant="ghost" size="sm" onClick={onRetry}>
                Ask again
            </Button>
        </div>
    );
}

export const machineOptions = (machines: Machine[]) =>
    machines.map((machine) => ({ value: machine.id, label: machine.name }));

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
