/** The answer to an action: `toast` when it worked, `error` when it didn't. */
export interface Message {
    toast: string | null;
    error: string | null;
}

export interface FlashState {
    /** The page's flash this was made from. */
    seen: unknown;
    message: Message | null;
    path: string;
}

const text = (value: unknown) => (typeof value === 'string' && value !== '' ? value : null);

/**
 * The message to show once a page carries `flash`. Every partial reload brings an empty one, so a
 * message stays until it is closed, replaced, or the reader goes to another page.
 */
export function nextFlash(before: FlashState | null, flash: Record<string, unknown>, url: string): FlashState {
    const path = url.split(/[?#]/)[0];
    if (before && before.seen === flash && before.path === path) return before;

    const message = { toast: text(flash.toast), error: text(flash.error) };
    const said = before?.seen !== flash && (message.toast !== null || message.error !== null);
    return { seen: flash, path, message: said ? message : before?.path === path ? before.message : null };
}
