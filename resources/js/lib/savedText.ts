import { plainBreaks } from '@/lib/editorLines';

/** What an editor was opened with: the text, and the hub's mark for that state of it. */
export interface Opened {
    text: string;
    version: string;
    /** Goes up when the editor has to start again with another text. */
    revision: number;
}

/** Whether two texts are one to the hub, which trims what a form sends. Line endings alone are no edit. */
export const same = (one: string, other: string) => plainBreaks(one).trim() === plainBreaks(other).trim();

/**
 * The state after the hub's text turned out to be `saved`. An editor whose `shown` text nobody
 * touched since `untouched` takes it over; with unsaved edits it stays as it was opened, so the
 * hub can still tell what was edited from what changed meanwhile.
 */
export function takeOver(
    opened: Opened,
    shown: string | undefined,
    untouched: string,
    saved: { text: string; version: string },
): Opened {
    if (shown !== undefined && !same(shown, untouched)) return opened;
    // Also when nothing changed for the hub: it saves the port 8080 as the 8080:8080 it had.
    const restart = shown !== undefined && !same(shown, saved.text);
    if (!restart && saved.text === opened.text && saved.version === opened.version) return opened;

    return { ...saved, revision: opened.revision + (restart ? 1 : 0) };
}
