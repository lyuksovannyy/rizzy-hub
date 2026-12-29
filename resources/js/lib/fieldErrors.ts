import { router } from '@inertiajs/react';
import { useState, useSyncExternalStore } from 'react';

/** How often a form was refused, so the same answer given twice shows twice. */
let refusals = 0;
const listeners = new Set<() => void>();

const subscribe = (listener: () => void) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
};

// A refused form puts the keyboard on the first field to correct, wherever the form is.
router.on('error', () => {
    refusals++;
    listeners.forEach((listener) => listener());
    // Two frames: the form hears of its errors after this and draws them in the next one.
    requestAnimationFrame(() => requestAnimationFrame(focusFirstRefused));
});

function focusFirstRefused() {
    const dialog = [...document.querySelectorAll('[role="dialog"], [role="alertdialog"]')].at(-1);
    const scope = dialog ?? document.activeElement?.closest('form') ?? document.getElementById('main') ?? document;
    scope.querySelector<HTMLElement>('[aria-invalid="true"]')?.focus();
}

/** The label inside a sentence: "Client ID (optional)" becomes "client ID", "SSH user, not root" is "SSH user", and an acronym stays as it is. */
const inSentence = (label: string) => {
    const name = label.replace(/(,.*|\s*\(.*\))$/, '');
    return /^.[A-Z]/.test(name) ? name : name.charAt(0).toLowerCase() + name.slice(1);
};

/** The placeholder when it is an example, and not a hint such as "same as the target". */
const exampleIn = (placeholder = '') => {
    const [first, ...rest] = placeholder.split(' ');
    return rest.length === 0 || /\d/.test(first) ? first : '';
};

/**
 * The framework words its own checks as "The client id field is required." This says what to do, with
 * the name the reader sees above the field. The hub's own sentences pass through.
 */
export function inWords(error: string, label: string, verb: 'Type' | 'Choose', placeholder?: string): string {
    const [, rule] = /^The .+? field (.+)$/.exec(error) ?? [];
    if (!rule) return error;
    if (rule === 'must be an integer.') return `${verb} the ${inSentence(label)} as a whole number.`;
    if (rule !== 'is required.') return `${label.replace(/\s*\(optional\)$/, '')} ${rule}`;
    const example = exampleIn(placeholder);
    return `${verb} the ${inSentence(label)}${example && `, like ${example}`}.`;
}

/** A field's error until the reader changes the field, and what to call when they do. */
export function useFieldError(error: string | undefined): [string | undefined, () => void] {
    const refusal = useSyncExternalStore(
        subscribe,
        () => refusals,
        () => 0,
    );
    const [answered, setAnswered] = useState<{ error: string; refusal: number } | null>(null);
    if (!error && answered) setAnswered(null);
    const stale = answered !== null && answered.error === error && answered.refusal === refusal;

    return [stale ? undefined : error, () => error && !stale && setAnswered({ error, refusal })];
}

/** The hub checks what was typed and says it under the field, so the browser's own bubbles stay away. */
export const answersItself = (control: HTMLInputElement | HTMLSelectElement | null) => {
    if (control?.form) control.form.noValidate = true;
};
