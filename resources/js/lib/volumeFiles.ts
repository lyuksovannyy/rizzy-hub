import type { Machine, Owner, VolumeFile } from '@/types/containers';

/** Where a volume's pages are. */
export const volumePath = (machine: Pick<Machine, 'id'>, volume: string) =>
    `/volumes/${machine.id}/${encodeURIComponent(volume)}`;

/** The page of a folder, or of a file in the editor. */
export function filesUrl(base: string, path: string, edit = false): string {
    const query = new URLSearchParams();
    if (path) query.set('path', path);
    if (edit) query.set('edit', '1');
    const asked = query.toString();
    return `${base}/files${asked && `?${asked}`}`;
}

export const contentUrl = (base: string, path: string) =>
    `${base}/files/content?${new URLSearchParams({ path }).toString()}`;

export const downloadUrl = (base: string, path: string) =>
    `${base}/files/download${path && `?${new URLSearchParams({ path }).toString()}`}`;

export const joined = (folder: string, name: string) => (folder ? `${folder}/${name}` : name);

/** A place in a volume as its folder and its name there. */
export function placeOf(path: string): { folder: string; name: string } {
    const cut = path.lastIndexOf('/');
    return cut < 0 ? { folder: '', name: path } : { folder: path.slice(0, cut), name: path.slice(cut + 1) };
}

/** Every folder on the way to `path`, itself included, from the outside in. */
export function stepsTo(path: string): { name: string; path: string }[] {
    if (!path) return [];
    const names = path.split('/');
    return names.map((name, index) => ({ name, path: names.slice(0, index + 1).join('/') }));
}

export type FileGroup = 'folder' | 'file' | 'other';

/** What opens when it is pressed: a link counts as what it leads to. */
export function groupOf({ kind, leads_to }: Pick<VolumeFile, 'kind' | 'leads_to'>): FileGroup {
    const there = kind === 'link' ? leads_to : kind;
    return there === 'folder' || there === 'file' ? there : 'other';
}

const MARK = '\uFEFF';

/** The editor drops the invisible mark some Windows programs begin a file with, so it is put back. */
export const withMark = (opened: string, text: string) =>
    opened.startsWith(MARK) && !text.startsWith(MARK) ? MARK + text : text;

/** Whether lines end in two ways, which the editor can't keep. */
export const mixesLineBreaks = (text: string) => /\r\n/.test(text) && /(^|[^\r])\n/.test(text);

/** A name on one line: a line break or tab in it would look like nothing. */
export const inOneLine = (name: string) => name.replace(/\p{Cc}/gu, '\uFFFD');

/** What a Compose file calls a volume of its service: `data` of `wiki-ab12cd_data`. */
export const volumeName = (volume: string, owner: Owner | null) =>
    owner?.kind === 'service' && volume.startsWith(`${owner.key}_`) ? volume.slice(owner.key.length + 1) : volume;
