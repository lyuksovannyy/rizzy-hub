type Control = HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement;

/** What someone fills in. A search is not worth a question, and neither is a password alone. */
export const typedInto =
    'input:not([type="search"], [type="password"], [type="hidden"], [type="file"]), textarea, select';

/**
 * What someone ticks, picks or presses. The choice between views of a dialog (`ui/Segmented`) changes nothing,
 * and neither does a button outside a form.
 */
export const pressed =
    '[role="checkbox"], [role="switch"], [role="radio"], input[type="checkbox"], input[type="radio"], form [aria-pressed]:not([data-slot="toggle-group-item"])';

/** What a control holds, to tell later whether it was changed. A tick's `value` is always the same. */
export function heldBy(control: Element): string {
    const state = control.getAttribute('aria-checked') ?? control.getAttribute('aria-pressed');
    if (state !== null) return state;
    const input = control as Control;
    return input.type === 'checkbox' || input.type === 'radio'
        ? String((input as HTMLInputElement).checked)
        : input.value;
}
