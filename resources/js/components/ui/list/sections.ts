import type { Line } from '@/lib/list';

type Header<T> = Extract<Line<T>, { kind: 'group' }>;
type Row<T> = Extract<Line<T>, { kind: 'row' }>;

/** A page's lines as headers with the rows under them; without grouping, one section with no header. */
export function sectionsOf<T>(lines: Line<T>[]): { header: Header<T> | null; rows: Row<T>[] }[] {
    const sections: { header: Header<T> | null; rows: Row<T>[] }[] = [];
    for (const line of lines) {
        if (line.kind === 'group') sections.push({ header: line, rows: [] });
        else if (sections.length === 0) sections.push({ header: null, rows: [line] });
        else sections[sections.length - 1].rows.push(line);
    }
    return sections;
}
