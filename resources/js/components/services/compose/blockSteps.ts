import { plainBreaks } from '@/lib/editorLines';
import type { ComposeAnswer, ComposeChange } from '@/types/compose';

export type Step = Exclude<ComposeChange, { change: 'none' }>;

/** Whether somebody typed into the text, given what the dialog last put there itself. */
export const isRetyped = (text: string, given: string) => plainBreaks(text) !== plainBreaks(given);

/** What was typed into a service's text goes first; a text nobody typed into is never sent back. */
export const stepsOf = (service: string, text: string, given: string, changes: Step[]): Step[] => [
    ...(isRetyped(text, given) ? [{ change: 'block', service, block: text } as const] : []),
    ...changes,
];

/**
 * Runs the steps one after the other, each on what the last one made of the file, and stops at the
 * first that is refused. Null when there was none.
 */
export async function runSteps(
    ask: (compose: string, step: Step) => Promise<ComposeAnswer>,
    compose: string,
    done: ComposeAnswer | null,
    steps: Step[],
    onDone: (answer: ComposeAnswer) => void,
): Promise<{ answer: ComposeAnswer | null; refused: { step: Step; reason: string } | null }> {
    let answer = done;
    for (const step of steps) {
        const next = await ask(answer?.compose ?? compose, step);
        if (next.error) return { answer, refused: { step, reason: next.error } };
        answer = { ...next, note: [answer?.note, next.note].filter(Boolean).join(' ') || null };
        onDone(answer);
    }

    return { answer, refused: null };
}
