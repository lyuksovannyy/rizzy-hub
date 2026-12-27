import { router } from '@inertiajs/react';
import { useState } from 'react';

import { answerOf } from '@/components/containers/fleet';
import type { Placed } from '@/components/containers/fleet';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import SearchField from '@/components/ui/SearchField';
import SelectField from '@/components/ui/SelectField';
import Time from '@/components/ui/Time';
import { humanSize } from '@/lib/history';
import type { Image, Machine } from '@/types/containers';

export const imageCount = (n: number) => `${n} ${n === 1 ? 'image' : 'images'}`;
/** More images than this get a search. */
const MANY = 8;

const matches = (image: Image, search: string) => {
    const words = `${image.tags.join(' ')} ${image.repositories.join(' ')} ${image.id}`.toLowerCase();
    return search
        .toLowerCase()
        .split(/\s+/)
        .every((term) => words.includes(term));
};
const bySize = (a: Image, b: Image) => b.size - a.size;

/**
 * The plan of a cleanup: every image on one machine that no container uses, to be ticked one by
 * one. Only what is ticked is sent, and the server checks each again before it goes.
 */
export default function CleanupDialog({
    machines,
    images,
    start,
    onClose,
}: {
    /** Those with something to delete. */
    machines: Machine[];
    images: Placed<Image>[];
    start: Machine;
    onClose: () => void;
}) {
    const [machine, setMachine] = useState(start);
    const candidates = images.filter((image) => image.machine.id === machine.id && image.kept === null);
    const leftovers = (id: string) =>
        new Set(images.filter((image) => image.machine.id === id && image.leftover).map((image) => image.id));
    const [ticked, setTicked] = useState<ReadonlySet<string>>(() => leftovers(start.id));
    const [search, setSearch] = useState('');
    const [deleting, setDeleting] = useState(false);

    const shown = candidates.filter((image) => matches(image, search));
    const chosen = candidates.filter((image) => ticked.has(image.id));
    // What the search hides stays ticked, so it is counted in words.
    const unseen = chosen.filter((image) => !shown.includes(image)).length;
    const size = chosen.reduce((sum, image) => sum + image.size, 0);
    const tick = (which: Image[], on: boolean) =>
        setTicked((current) => {
            const next = new Set(current);
            which.forEach(({ id }) => (on ? next.add(id) : next.delete(id)));
            return next;
        });

    const submit = () =>
        router.post(
            `/images/${machine.id}/cleanups`,
            { images: chosen.map((image) => image.id) },
            {
                only: [answerOf(machine)],
                preserveScroll: true,
                preserveState: true,
                onStart: () => setDeleting(true),
                onFinish: () => setDeleting(false),
                onSuccess: onClose,
            },
        );

    return (
        <Dialog
            open
            wide
            onClose={onClose}
            title="Clean up images"
            description="No container uses these. Tick what may go: each is deleted by its ID and never by force."
        >
            {machines.length > 1 && (
                <SelectField
                    label="Server"
                    value={machine.id}
                    disabled={deleting}
                    onChange={(event) => {
                        const next = machines.find(({ id }) => id === event.target.value);
                        if (!next) return;
                        setMachine(next);
                        setTicked(leftovers(next.id));
                        setSearch('');
                    }}
                    options={machines.map(({ id, name }) => ({ value: id, label: name }))}
                />
            )}
            {candidates.length > MANY && (
                <SearchField
                    label="Search images"
                    placeholder="Search name, tag or ID…"
                    value={search}
                    onChange={setSearch}
                />
            )}
            <div className="max-h-[50vh] space-y-4 overflow-y-auto overscroll-contain rounded-lg border border-line p-3">
                <Section
                    title="Untagged"
                    hint="Left behind by a newer pull or build."
                    images={shown.filter((image) => image.tags.length === 0).sort(bySize)}
                    ticked={ticked}
                    onTick={tick}
                />
                <Section
                    title="Tagged, not used"
                    hint="One from a registry can be pulled again. One built here can only be built again."
                    images={shown.filter((image) => image.tags.length > 0).sort(bySize)}
                    ticked={ticked}
                    onTick={tick}
                />
                {shown.length === 0 && <p className="text-sm text-fg-muted">No images match.</p>}
            </div>
            <p role="status" className="text-xs text-warning empty:hidden">
                {unseen > 0 && `${unseen} ticked ${unseen === 1 ? 'image is' : 'images are'} hidden by the search.`}
            </p>
            <p className="text-xs text-fg-muted">
                Images share layers, so less may be freed than their sizes add up to. The images a service can be rolled
                back to are left out.
            </p>
            <div className="flex flex-wrap items-center justify-end gap-2">
                <Button type="button" variant="ghost" onClick={onClose}>
                    Cancel
                </Button>
                <Button
                    type="button"
                    variant="danger"
                    disabled={deleting || chosen.length === 0}
                    onClick={submit}
                    className="tabular-nums"
                >
                    {deleting
                        ? 'Deleting…'
                        : chosen.length === 0
                          ? 'Delete images'
                          : `Delete ${imageCount(chosen.length)}, ${humanSize(size)}`}
                </Button>
            </div>
        </Dialog>
    );
}

function Section({
    title,
    hint,
    images,
    ticked,
    onTick,
}: {
    title: string;
    hint: string;
    images: Image[];
    ticked: ReadonlySet<string>;
    onTick: (which: Image[], on: boolean) => void;
}) {
    if (images.length === 0) return null;
    const on = images.filter((image) => ticked.has(image.id)).length;

    return (
        <fieldset className="space-y-1">
            <legend className="sr-only">{title}</legend>
            <label className="flex items-start gap-3 py-1 text-sm">
                <Checkbox
                    checked={on === images.length}
                    indeterminate={on > 0 && on < images.length}
                    onCheckedChange={(checked) => onTick(images, checked)}
                />
                <span className="min-w-0">
                    <span className="font-medium">{title}</span>{' '}
                    <span className="text-fg-muted tabular-nums">
                        {on} of {images.length}
                    </span>
                    <span className="block text-xs/5 text-fg-muted">{hint}</span>
                </span>
            </label>
            <ul>
                {images.map((image) => (
                    <li key={image.id}>
                        <label className="flex items-start gap-3 py-1 text-sm">
                            <Checkbox
                                checked={ticked.has(image.id)}
                                onCheckedChange={(checked) => onTick([image], checked)}
                            />
                            <span className="min-w-0 flex-1 font-mono text-xs/5 wrap-anywhere">
                                {image.tags[0] ?? image.repositories[0]}{' '}
                                <span title={image.id} className="text-fg-muted">
                                    {image.id.slice(0, 12)}
                                </span>
                            </span>
                            <span className="shrink-0 text-right text-xs/5 text-fg-muted tabular-nums">
                                {humanSize(image.size)}
                                <span className="hidden sm:inline">
                                    , <Time value={image.created} />
                                </span>
                            </span>
                        </label>
                    </li>
                ))}
            </ul>
        </fieldset>
    );
}
