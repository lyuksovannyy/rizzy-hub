/** What was typed into a file of a volume, and the file it was typed over. */
export interface UnsavedText {
    /** Where the volume's pages are, and the file in it. */
    base: string;
    path: string;
    text: string;
    content: string;
    checksum: string | null;
}

/**
 * Kept in the page's memory and nowhere else: such a file can hold passwords, so it must not lie in
 * the browser's storage. It outlives the editor, which goes away on Back and when full access locks.
 */
const kept = new Map<string, UnsavedText>();
let owner: number | null = null;

const keyOf = (base: string, path: string) => `${base}\n${path}`;

const askFirst = (event: BeforeUnloadEvent) => event.preventDefault();

/** Asks before the tab closes, or loads another page, for as long as it holds something unsaved. */
function changed() {
    if (typeof window === 'undefined') return;
    if (hasUnsaved()) window.addEventListener('beforeunload', askFirst);
    else window.removeEventListener('beforeunload', askFirst);
}

export function keepUnsaved(account: number | null, unsaved: UnsavedText) {
    signedIn(account);
    kept.set(keyOf(unsaved.base, unsaved.path), unsaved);
    changed();
}

export function forgetUnsaved(base: string, path: string) {
    kept.delete(keyOf(base, path));
    changed();
}

export const unsavedText = (base: string, path: string) => kept.get(keyOf(base, path));

/** Whatever else would be lost with the page, such as a file that is being sent. */
const holds = new Set<string>();

export function holdPage(what: string) {
    holds.add(what);
    changed();
}

export function releasePage(what: string) {
    holds.delete(what);
    changed();
}

export const hasUnsaved = () => kept.size > 0 || holds.size > 0;

/** The files of a volume that have text nobody saved. */
export const unsavedPaths = (base: string) =>
    [...kept.values()].filter((unsaved) => unsaved.base === base).map(({ path }) => path);

/** Whoever signs in next in this tab must not find what the last one typed. */
export function signedIn(account: number | null) {
    if (account === owner) return;
    owner = account;
    kept.clear();
    changed();
}

/**
 * Starts a download. One that is refused answers with a page, which must not take the place of this
 * one and what was typed in it, so it gets a tab of its own; the browser closes that for a file.
 */
export function download(url: string) {
    if (hasUnsaved()) window.open(url, '_blank', 'noopener');
    else window.location.assign(url);
}
