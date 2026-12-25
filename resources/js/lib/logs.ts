/** Reading a container's log as it is sent: the event stream, the lines and their timestamps. */

/** More than this many lines and the oldest are dropped, or a busy log would fill the browser's memory. */
export const MAX_LINES = 10_000;

export interface StreamEvent {
    name: string;
    data: unknown;
}

/** The whole events in what arrived so far, and the text of the one that hasn't ended. */
export function takeEvents(text: string): [events: StreamEvent[], rest: string] {
    const blocks = text.split('\n\n');
    const rest = blocks.pop() ?? '';
    const events = blocks.flatMap((block) => {
        const fields = block.split('\n');
        const name = fields.find((field) => field.startsWith('event: '))?.slice(7);
        const data = fields.filter((field) => field.startsWith('data: ')).map((field) => field.slice(6));
        // Comments keep the connection open, and the framework's own end marker isn't JSON.
        if (!name || name === 'update' || data.length === 0) return [];
        return [{ name, data: JSON.parse(data.join('\n')) as unknown }];
    });
    return [events, rest];
}

/** Adds lines at the end and says how many had to go at the start. */
export function appendLines(lines: string[], more: string[], max = MAX_LINES): [lines: string[], dropped: number] {
    const all = lines.concat(more);
    const dropped = Math.max(0, all.length - max);
    return [dropped > 0 ? all.slice(dropped) : all, dropped];
}

const escape = String.fromCharCode(27);
/** Colours and cursor moves, which programs print even when nobody can see them. */
const codes = new RegExp(`${escape}\\[[0-9;?]*[ -/]*[@-~]`, 'g');
const stamp = /^(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d+)?(?:Z|[+-]\d\d:\d\d)) ?/;

const pad = (n: number) => String(n).padStart(2, '0');

/** `2026-12-24 22:08:35` in the reader's time zone. */
function localStamp(iso: string): string {
    // Nanoseconds are more than a Date reads.
    const date = new Date(iso.replace(/(\.\d{3})\d+/, '$1'));
    return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`;
}

/** A line as it is shown: without control codes, its time in the reader's zone or left out. */
export function showLine(line: string, times: boolean): string {
    const plain = line.replace(codes, '');
    const found = stamp.exec(plain);
    if (!found) return plain;
    const words = plain.slice(found[0].length);
    return times ? `${localStamp(found[1])}  ${words}` : words;
}

/** The lines that hold every word of the search. */
export function searchLines(lines: string[], search: string): string[] {
    const words = search.toLowerCase().split(/\s+/).filter(Boolean);
    return words.length === 0
        ? lines
        : lines.filter((line) => {
              const text = line.toLowerCase();
              return words.every((word) => text.includes(word));
          });
}
