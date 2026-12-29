import { plainBreaks } from '@/lib/editorLines';
import type { ComposeAnswer, ComposeChange } from '@/types/compose';
import type { PortFinding } from '@/types/ports';

export type Step = Exclude<ComposeChange, { change: 'none' }>;

/** Whether somebody typed into the text, given what the dialog last put there itself. */
export const isRetyped = (text: string, given: string) => plainBreaks(text) !== plainBreaks(given);

/** What was typed into a service's text goes first; a text nobody typed into is never sent back. */
export const stepsOf = (service: string, text: string, given: string, changes: Step[]): Step[] => [
    ...(isRetyped(text, given) ? [{ change: 'block', service, block: text } as const] : []),
    ...changes,
];

interface Ran {
    /** What the last step made that was taken. Null when there was none. */
    answer: ComposeAnswer | null;
    refused: { step: Step; reason: string } | null;
}

/**
 * What is against the ports of the text once the steps ran, or null where they tell nothing new. A text
 * the hub refused has no findings; one it took has them, also when a detail beside it was refused.
 */
export const portsAfter = ({ answer, refused }: Ran): PortFinding[] | null =>
    refused?.step.change === 'block' ? [] : (answer?.ports ?? null);

/** Runs the steps one after the other, each on what the last one made of the file, and stops at the first that is refused. */
export async function runSteps(
    ask: (compose: string, step: Step) => Promise<ComposeAnswer>,
    compose: string,
    done: ComposeAnswer | null,
    steps: Step[],
    onDone: (answer: ComposeAnswer) => void,
): Promise<Ran> {
    let answer = done;
    for (const step of steps) {
        const next = await ask(answer?.compose ?? compose, step);
        if (next.error) return { answer, refused: { step, reason: next.error } };
        answer = { ...next, note: [answer?.note, next.note].filter(Boolean).join(' ') || null };
        onDone(answer);
    }

    return { answer, refused: null };
}
