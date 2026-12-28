import { plainBreaks } from '@/lib/editorLines';

/** A text as the hub has it, and the hub's mark for that state of it. */
export interface Saved {
    text: string;
    version: string;
}

/** A text being edited, and what it was edited from. */
export interface LiveText {
    text: string;
    /** `text` is null for a draft from another time: only its mark was kept. */
    opened: { text: string | null; version: string };
}

/** Whether two texts are one to the hub, which trims what a form sends. Line endings alone are no edit. */
export const same = (one: string, other: string) => plainBreaks(one).trim() === plainBreaks(other).trim();

export const untouched = (saved: Saved): LiveText => ({ text: saved.text, opened: saved });

/** Whether it holds something the hub doesn't have. */
export const isEdited = ({ text, opened }: LiveText, saved: Saved) =>
    !same(text, saved.text) && (opened.text === null || !same(text, opened.text));

/**
 * The state once the hub's text is `saved`. A text nobody edited follows it; an edited one stays, with
 * what it was edited from, so the hub can still tell the edits from what changed meanwhile.
 */
export function takeOver(live: LiveText, saved: Saved): LiveText {
    if (isEdited(live, saved)) return live;
    if (live.opened.text === saved.text && live.opened.version === saved.version) return live;

    return settled(live, saved);
}

/**
 * The state after `sent` was saved and the hub now has `saved`. What was typed since then stays: on top
 * of `saved`, except where the hub `merges` its own changes in, which such a text must not undo.
 */
export function afterSave(live: LiveText, sent: string, saved: Saved, merges: boolean): LiveText {
    if (same(live.text, sent)) return settled(live, saved);
    if (merges && !same(sent, saved.text)) return live;

    return { text: live.text, opened: saved };
}

/** What a save sends of the two texts, given what the hub has. */
export function changesToSave(
    { compose, env }: Record<'compose' | 'env', LiveText>,
    saved: Record<'compose' | 'env', Saved>,
) {
    const edited = isEdited(compose, saved.compose);

    return {
        // Sent as the hub has it unless it was edited, so its line endings alone never make another file.
        compose: edited ? compose.text : saved.compose.text,
        compose_opened: edited ? compose.opened.version : saved.compose.version,
        // Left out, the hub keeps every variable.
        ...(isEdited(env, saved.env) && { env: env.text, env_opened: env.opened.version }),
    };
}

/** Space the hub trimmed is not taken away under the cursor. */
const settled = ({ text }: LiveText, saved: Saved): LiveText => ({
    text: same(text, saved.text) ? text : saved.text,
    opened: saved,
});
