/**
 * Whether a key press is the panel's search shortcut, Ctrl+K or ⌘K. A dialog in use keeps the keyboard, or
 * what is typed next would land in a search behind it; in a terminal the keys belong to the shell.
 */
export function isSearchKey(event: KeyboardEvent): boolean {
    if (event.key.toLowerCase() !== 'k' || !(event.ctrlKey || event.metaKey) || event.shiftKey || event.altKey) {
        return false;
    }
    // The phone's drawer is a dialog too, and holds the search button.
    return (
        !document.querySelector('[role="dialog"]:not(aside), [role="alertdialog"]') &&
        !document.activeElement?.closest('.xterm')
    );
}
