import { Link, router, usePoll } from '@inertiajs/react';
import { Fragment, useEffect, useState } from 'react';

import OwnerName from '@/components/containers/OwnerName';
import { machineName } from '@/components/containers/fleet';
import { FileNameDialog, UploadDialog } from '@/components/containers/VolumeFileDialogs';
import VolumeFileEditor from '@/components/containers/VolumeFileEditor';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import { DialogFor } from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import Icon from '@/components/ui/Icon';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping, RowActions } from '@/components/ui/list/DataList';
import Menu, { MenuItem } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import Reason from '@/components/ui/Reason';
import AppLayout from '@/layouts/AppLayout';
import { shownName } from '@/lib/containers';
import { humanSize } from '@/lib/history';
import { download, unsavedPaths } from '@/lib/unsavedText';
import { downloadUrl, filesUrl, groupOf, inOneLine, joined, stepsTo, volumeName, volumePath } from '@/lib/volumeFiles';
import type { FileGroup } from '@/lib/volumeFiles';
import type { Machine, Owner, VolumeFile, VolumeListing } from '@/types/containers';

const groups: Record<FileGroup, string> = { folder: 'Folders', file: 'Files', other: 'Other' };
const kinds: Record<FileGroup, string> = { folder: 'Folder', file: 'File', other: 'Other' };
const icons = { folder: 'folder', file: 'file', other: 'unknown' } as const;
const kindOptions = Object.entries(kinds).map(([value, label]) => ({ value, label }));

const columns: Column<VolumeFile>[] = [
    {
        id: 'name',
        label: 'Name',
        value: (row) => row.name,
        cell: (row) => (
            <span className="inline-flex min-w-0 items-start gap-2">
                <Icon name={icons[groupOf(row)]} className="mt-0.5 shrink-0 text-fg-muted" />
                <span className="min-w-0">
                    <Breakable>{inOneLine(row.name)}</Breakable>
                    {row.target !== null && (
                        <span className="block text-xs font-normal text-fg-muted">
                            leads to <Breakable>{inOneLine(row.target)}</Breakable>
                            {row.outside ? ', out of the volume' : row.leads_to === null && ', which is not there'}
                        </span>
                    )}
                </span>
            </span>
        ),
        name: (row) => inOneLine(row.name),
        visibility: 'required',
        mono: true,
        searchable: true,
        sortable: true,
    },
    {
        id: 'size',
        label: 'Size',
        value: (row) => (row.kind === 'file' ? row.size : null),
        cell: (row) => row.kind === 'file' && <span className="tabular-nums">{humanSize(row.size)}</span>,
        sortable: true,
        align: 'end',
        nowrap: true,
        mobile: 'secondary',
    },
    {
        id: 'modified',
        label: 'Changed',
        value: (row) => row.modified,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
        mobile: 'secondary',
    },
    {
        id: 'owner',
        label: 'Owner',
        value: (row) => `${row.uid}:${row.gid}`,
        filter: { kind: 'multi' },
        sortable: true,
        nowrap: true,
        mono: true,
    },
    {
        id: 'mode',
        label: 'Mode',
        value: (row) => row.mode,
        filter: { kind: 'multi' },
        sortable: true,
        nowrap: true,
        mono: true,
    },
    {
        id: 'kind',
        label: 'Kind',
        value: groupOf,
        cell: (row) => kinds[groupOf(row)],
        filter: { kind: 'multi', options: kindOptions },
        visibility: 'optIn',
    },
];

const groupings: ListGrouping<VolumeFile>[] = [
    {
        id: 'kind',
        label: 'Kind',
        key: groupOf,
        groups: Object.entries(groups).map(([key, label]) => ({ key, label })),
    },
];

type Asking = { kind: 'folder' | 'file'; current?: string } | 'upload' | null;

export default function VolumeFiles({
    machine,
    volume,
    owner,
    path,
    editing,
    listing,
}: {
    machine: Machine;
    volume: string;
    /** The service or database it is part of, when the hub made it. */
    owner: Owner | null;
    /** Inside the volume; empty at its top. */
    path: string;
    /** `path` is a file, open in the editor. */
    editing: boolean;
    /** Missing until the machine answered. */
    listing?: VolumeListing;
}) {
    const base = volumePath(machine, volume);
    const action = `${base}/files`;
    const steps = stepsTo(path);
    const called = volumeName(volume, owner);
    const place = steps.at(-1)?.name ?? called;
    const [asking, setAsking] = useState<Asking>(null);
    const [again, setAgain] = useState(false);

    // Until the helper image has arrived, or the hub's own work on the volume is done.
    const fetching = usePoll(2000, { only: ['listing'] }, { autoStart: false });
    const waiting = usePoll(5000, { only: ['listing'] }, { autoStart: false });
    const isFetching = !!listing?.fetching;
    const busy = listing?.busy ?? null;
    // Also until it is known what is here: an answer still under way would take a refusal's words with it.
    const shut = !listing || isFetching || listing.error !== null || busy !== null;
    useEffect(() => {
        if (isFetching) fetching.start();
        else fetching.stop();
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [isFetching]);
    useEffect(() => {
        if (busy) waiting.start();
        else waiting.stop();
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [!busy]);

    const description = (
        <span className="wrap-anywhere">
            {path && (
                <>
                    In{' '}
                    <span className="font-mono text-xs">
                        {[called, ...steps.slice(0, -1).map((step) => inOneLine(step.name))].join('/')}
                    </span>{' '}
                </>
            )}
            {!path && called !== volume && <span className="font-mono text-xs">{volume} </span>}
            {path || called !== volume ? 'on ' : 'On '}
            {machineName(machine)}
            {owner && (
                <>
                    , part of <OwnerName owner={owner} />
                </>
            )}
            {listing && !listing.closed && !listing.error && `, ${usedBy(listing)}`}
        </span>
    );
    const warnings = listing?.warnings.map((warning) => (
        <p key={warning} className="max-w-prose text-sm text-warning">
            {warning}
        </p>
    ));
    const layout = {
        title: path ? `${inOneLine(place)} in ${called}` : called,
        crumbs: [
            { label: called, href: path ? filesUrl(base, '') : undefined },
            ...steps.map((step, index) => ({
                label: inOneLine(step.name),
                href: index < steps.length - 1 ? filesUrl(base, step.path) : undefined,
            })),
        ],
    };

    if (listing?.closed) {
        return (
            <AppLayout {...layout}>
                <PageHeader icon="volumes" title={called} description={description} />
                <EmptyState icon="lock" title="This volume can't be opened">
                    {listing.closed}
                </EmptyState>
            </AppLayout>
        );
    }
    if (editing) {
        return (
            <AppLayout {...layout}>
                <VolumeFileEditor key={path} base={base} path={path} description={description} busy={busy}>
                    {warnings}
                </VolumeFileEditor>
            </AppLayout>
        );
    }

    const rows = listing?.rows ?? [];
    const unsaved = unsavedPaths(base);
    const remove = (row: VolumeFile) =>
        router.delete(action, {
            data: { path: joined(path, row.name), everything: row.kind === 'folder' ? 1 : 0 },
            preserveScroll: true,
            preserveState: true,
            async: true,
            only: ['listing'],
        });
    const actions = (row: VolumeFile): RowActions => {
        const reason = row.reachable ? busy : 'Its name is not valid text. Use the terminal.';
        const kind = groupOf(row);

        return {
            primary: {
                label: 'Download',
                icon: 'download',
                hint: kind === 'folder' ? 'As a .tar file' : undefined,
                reason: !row.reachable
                    ? reason
                    : row.outside
                      ? 'It leads out of the volume.'
                      : kind === 'other'
                        ? 'Only files and folders can be downloaded.'
                        : null,
                onSelect: () => download(downloadUrl(base, joined(path, row.name))),
            },
            menu: [
                {
                    label: 'Rename',
                    icon: 'rename',
                    reason,
                    onSelect: () => setAsking({ kind: row.kind === 'folder' ? 'folder' : 'file', current: row.name }),
                },
                {
                    label: 'Delete',
                    icon: 'delete',
                    danger: true,
                    reason,
                    confirm:
                        row.kind === 'folder'
                            ? `Delete ${inOneLine(row.name)}? Everything in the folder is lost.`
                            : `Delete ${inOneLine(row.name)}? ${
                                  row.kind === 'link' ? 'What it leads to stays.' : 'What is in it is lost.'
                              }`,
                    onSelect: () => remove(row),
                },
            ],
        };
    };
    const upload = (
        <Button type="button" icon="upload" reason={busy} disabled={shut} onClick={() => setAsking('upload')}>
            Upload files
        </Button>
    );

    return (
        <AppLayout {...layout}>
            <PageHeader
                icon={path ? 'folder' : 'volumes'}
                title={inOneLine(place)}
                description={description}
                actions={
                    <>
                        <Button variant="ghost" icon="terminal" href={`${base}/terminal`}>
                            Open a terminal
                        </Button>
                        {upload}
                        <Menu label="More for this folder">
                            {() => (
                                <>
                                    <MenuItem
                                        icon="newFolder"
                                        disabled={shut}
                                        onSelect={() => setAsking({ kind: 'folder' })}
                                    >
                                        Create a folder
                                    </MenuItem>
                                    <MenuItem icon="file" disabled={shut} onSelect={() => setAsking({ kind: 'file' })}>
                                        Create an empty file
                                    </MenuItem>
                                    <MenuItem icon="download" onSelect={() => download(downloadUrl(base, path))}>
                                        Download the {path ? 'folder' : 'volume'}
                                    </MenuItem>
                                </>
                            )}
                        </Menu>
                    </>
                }
            />
            {busy && <Reason>{busy}</Reason>}
            {warnings}
            {unsaved.length > 0 && (
                <p className="max-w-prose text-sm text-warning">
                    Typed but not saved:{' '}
                    {unsaved.map((file, index) => (
                        <Fragment key={file}>
                            {index > 0 && ', '}
                            <Link href={filesUrl(base, file, true)} className="font-mono text-xs underline">
                                <Breakable>{inOneLine(file)}</Breakable>
                            </Link>
                        </Fragment>
                    ))}
                </p>
            )}
            {isFetching && (
                <p role="status" className="text-sm text-fg-muted">
                    Fetching the helper image for {machine.name}. This happens once and takes a minute or two.
                </p>
            )}
            {listing?.truncated && (
                <p className="max-w-prose text-sm text-warning">
                    This folder holds more than {rows.length} entries, and only so many are shown. Use the terminal for
                    the others.
                </p>
            )}
            <DataList
                key={path}
                id="volume-files"
                label="Files"
                noun={['entry', 'entries']}
                rowId={(row) => `${row.kind}/${row.name}`}
                columns={columns}
                groupings={groupings}
                initial={{ group: 'kind', sort: [{ id: 'name', desc: false }] }}
                source={{ kind: 'client', rows }}
                href={(row) =>
                    !row.reachable || groupOf(row) === 'other'
                        ? null
                        : filesUrl(base, joined(path, row.name), groupOf(row) === 'file')
                }
                actions={actions}
                loading={!listing || isFetching}
                error={
                    listing?.error && (
                        <div className="flex items-start gap-3">
                            <p className="min-w-0">
                                <span className="font-medium">Could not read the files.</span>{' '}
                                <span className="whitespace-pre-line text-fg-muted">{listing.error}</span>
                            </p>
                            <Button
                                type="button"
                                variant="ghost"
                                size="sm"
                                className="-my-1 shrink-0"
                                disabled={again}
                                onClick={() =>
                                    router.reload({
                                        only: ['listing'],
                                        onStart: () => setAgain(true),
                                        onFinish: () => setAgain(false),
                                    })
                                }
                            >
                                {again ? 'Asking…' : 'Ask again'}
                            </Button>
                        </div>
                    )
                }
                empty={
                    <EmptyState icon="folder" title={path ? 'This folder is empty' : 'This volume is empty'}>
                        Upload files, or create a folder first.
                    </EmptyState>
                }
            />
            <DialogFor value={asking}>
                {(about) =>
                    about === 'upload' ? (
                        <UploadDialog
                            action={action}
                            folder={path}
                            place={place}
                            taken={new Set(rows.map((row) => row.name))}
                            onClose={() => setAsking(null)}
                        />
                    ) : (
                        <FileNameDialog
                            action={action}
                            folder={path}
                            {...about}
                            // An empty file is made to be written into.
                            onCreated={(name) =>
                                about.kind === 'file' && router.visit(filesUrl(base, joined(path, name), true))
                            }
                            onClose={() => setAsking(null)}
                        />
                    )
                }
            </DialogFor>
        </AppLayout>
    );
}

function usedBy({ used_by }: VolumeListing): string {
    if (used_by.length === 0) return 'not used by a container';
    const names = used_by.map(({ container, display }) => shownName(container, display));
    const running = used_by.some((user) => user.running);
    return `used by ${names.join(', ')}${running ? '' : names.length > 1 ? ', which are stopped' : ', which is stopped'}`;
}
