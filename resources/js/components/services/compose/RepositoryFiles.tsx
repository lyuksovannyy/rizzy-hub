import { router } from '@inertiajs/react';
import { useCallback, useEffect, useId, useState } from 'react';

import RepositoryFileDialog from '@/components/services/compose/RepositoryFileDialog';
import Badge from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import { DialogFor } from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import Reason from '@/components/ui/Reason';
import SectionHeader from '@/components/ui/SectionHeader';
import { fileUrl } from '@/lib/gitSource';
import { getJson } from '@/lib/http';
import type { GitSource } from '@/types';

interface RepositoryFile {
    path: string;
    overridden: boolean;
    /** The repository's copy is another by now than the one that was overridden. */
    changed: boolean;
    /** The repository has no such file. */
    added: boolean;
    editable: boolean;
}

interface Listing {
    files: RepositoryFile[];
    commit: string | null;
    /** Whether the Compose file builds an image out of the repository. */
    builds: boolean;
    error: string | null;
}

const states = {
    changed: 'Changed in the repository',
    overridden: 'Overridden',
    added: 'Added',
    repository: 'In the repository',
} as const;

const stateOf = ({ overridden, changed, added }: RepositoryFile): keyof typeof states =>
    changed ? 'changed' : added ? 'added' : overridden ? 'overridden' : 'repository';

const columns: Column<RepositoryFile>[] = [
    {
        id: 'path',
        label: 'File',
        value: ({ path }) => path,
        visibility: 'required',
        mono: true,
        searchable: true,
        sortable: true,
    },
    {
        id: 'state',
        label: 'Version used',
        value: stateOf,
        cell: (file) => {
            const state = stateOf(file);
            if (state === 'repository') return <span className="text-fg-muted">The repository&apos;s</span>;
            return (
                <span className="flex flex-wrap gap-1.5">
                    <Badge tone="info">{file.added ? states.added : states.overridden}</Badge>
                    {file.changed && <Badge tone="warning">{states.changed}</Badge>}
                </span>
            );
        },
        filter: {
            kind: 'multi',
            options: Object.entries(states).map(([value, label]) => ({ value, label })),
        },
        mobile: 'secondary',
    },
];

const groupings: ListGrouping<RepositoryFile>[] = [
    {
        id: 'version',
        label: 'Version used',
        key: stateOf,
        groups: Object.entries(states).map(([key, label]) => ({ key, label })),
        hides: ['state'],
    },
];

/** The files of a service's repository, each of which it can use in a version of its own. */
export default function RepositoryFiles({ service, git }: { service: string; git: GitSource }) {
    const heading = useId();
    const [open, setOpen] = useState(false);
    const [listing, reload] = useListing(service, open, git.commit);
    /** The one in the dialog; `''` is a new one. */
    const [editing, setEditing] = useState<string | null>(null);

    // Nothing but a build reads the other files, and a repository has hundreds of them.
    const isIdle = !git.builds && git.overrides.every(({ path }) => path === git.compose_path);
    const own = git.overrides.length;
    const outdated = git.overrides.filter(({ changed }) => changed);
    const restore = (path: string) =>
        router.delete(fileUrl(service, path), { preserveScroll: true, onSuccess: () => open && reload() });

    return (
        <section className="space-y-3" aria-labelledby={heading}>
            <SectionHeader
                id={heading}
                title="Repository files"
                description={
                    isIdle
                        ? 'Nothing is built from the repository, so the Compose file is the only one to change here. The others can be once a service in it has build:.'
                        : own === 0
                          ? 'Use your own version of a file without changing the repository. It applies to every deploy.'
                          : `${own === 1 ? '1 file is' : `${own} files are`} used in your own version, in every deploy.`
                }
                actions={
                    !isIdle && (
                        <Button type="button" variant="ghost" aria-expanded={open} onClick={() => setOpen(!open)}>
                            {open ? 'Hide files' : 'Show files'}
                        </Button>
                    )
                }
            />
            {outdated.map(({ path, gone }) => (
                <div key={path} className="flex flex-wrap items-center gap-3 text-sm">
                    <p className="min-w-0 flex-1 basis-64 text-warning">
                        {gone ? 'The repository no longer has ' : "The repository's "}
                        <span className="font-mono wrap-anywhere">{path}</span>
                        {gone ? '.' : ' changed since you overrode it.'} Yours is still used.
                    </p>
                    <Button type="button" variant="ghost" size="sm" onClick={() => setEditing(path)}>
                        {gone ? 'Open' : 'Compare'}
                    </Button>
                </div>
            ))}
            {open && !isIdle && (
                <div className="animate-fade space-y-3">
                    {listing && !listing.builds && (
                        <Reason>
                            The Compose file builds nothing from the repository, so only the Compose file itself has an
                            effect here.
                        </Reason>
                    )}
                    <DataList
                        id="repository-files"
                        label="Repository files"
                        noun={['file', 'files']}
                        rowId={({ path }) => path}
                        columns={columns}
                        groupings={groupings}
                        initial={{ group: 'version', sort: [{ id: 'path', desc: false }], size: 10 }}
                        source={{ kind: 'client', rows: listing?.files ?? [] }}
                        loading={!listing}
                        error={
                            listing?.error && (
                                <span className="flex flex-wrap items-center gap-3">
                                    <span className="min-w-0 flex-1 basis-64">
                                        Could not list the repository. {listing.error}
                                    </span>
                                    <Button type="button" variant="ghost" size="sm" onClick={reload}>
                                        Try again
                                    </Button>
                                </span>
                            )
                        }
                        toolbar={
                            <Button type="button" variant="ghost" icon="add" onClick={() => setEditing('')}>
                                Add a file
                            </Button>
                        }
                        actions={(file) => ({
                            primary: {
                                label: file.overridden ? 'Edit' : 'Override',
                                icon: 'note',
                                onSelect: () => setEditing(file.path),
                                reason: file.editable
                                    ? null
                                    : 'The hub edits files whose path has only letters, digits, dots, dashes and underscores.',
                            },
                            menu: [
                                file.overridden && {
                                    label: file.added ? 'Delete the file' : "Use the repository's version",
                                    icon: file.added ? 'delete' : 'history',
                                    danger: true,
                                    confirm: restoreQuestion(file.path, file.added),
                                    onSelect: () => restore(file.path),
                                },
                            ],
                        })}
                        empty={
                            <EmptyState icon="file" title="No files">
                                The branch has no files the hub can show.
                            </EmptyState>
                        }
                    />
                </div>
            )}
            <DialogFor value={editing}>
                {(path) => (
                    <RepositoryFileDialog
                        service={service}
                        path={path || null}
                        taken={listing?.files.map(({ path }) => path) ?? []}
                        onClose={() => setEditing(null)}
                        onDone={() => {
                            setEditing(null);
                            if (open) reload();
                        }}
                    />
                )}
            </DialogFor>
        </section>
    );
}

export const restoreQuestion = (path: string, added: boolean) =>
    added
        ? `Delete ${path}? The repository has no such file, so its text is lost.`
        : `Use the repository's ${path}? Your version is deleted.`;

/** Read when the section is opened, and again whenever a deploy fetched another commit. */
function useListing(service: string, open: boolean, commit: string | null): [Listing | null, () => void] {
    const [listing, setListing] = useState<Listing | null>(null);
    const [asked, setAsked] = useState(0);
    const reload = useCallback(() => setAsked((times) => times + 1), []);

    useEffect(() => {
        if (!open) return;
        let current = true;
        getJson<Listing>(`/services/${service}/files`)
            .then((next) => current && setListing(next))
            .catch(
                (error: Error) =>
                    current &&
                    setListing((before) => ({
                        files: before?.files ?? [],
                        commit: before?.commit ?? null,
                        builds: before?.builds ?? true,
                        error: `${error.message}.`,
                    })),
            );
        return () => {
            current = false;
        };
    }, [service, open, commit, asked]);

    return [listing, reload];
}
