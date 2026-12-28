/** About two lines under a status, where the list's narrowest column has it. */
const LONGEST = 72;
/** What is kept of the start when the middle goes. */
const START = 26;

/** A dot inside an address or a file name ends nothing. */
const firstSentence = (text: string) => text.split(/(?<=\.)\s+(?=\p{Lu})/u)[0] ?? text;

/** How many of these words, from the first, fit in `room`. */
function wordsIn(words: string[], room: number): number {
    let used = -1;
    const fit = words.findIndex((word) => (used += word.length + 1) > room);

    return fit === -1 ? words.length : fit;
}

/**
 * What went wrong, short enough for a row: the first sentence, without its middle when it is long. An error
 * names what was tried at its start and the cause at its end.
 */
export function inShort(text: string): string {
    const sentence = firstSentence(text);
    if (sentence.length <= LONGEST) return sentence;

    const words = sentence.split(/\s+/);
    const start = words.slice(0, wordsIn(words, START)).join(' ') || sentence.slice(0, START);
    const room = LONGEST - start.length - 3;
    const kept = wordsIn(words.toReversed(), room);
    const end = kept > 0 ? words.slice(-kept).join(' ') : sentence.slice(-room);

    return `${start} … ${end}`;
}
