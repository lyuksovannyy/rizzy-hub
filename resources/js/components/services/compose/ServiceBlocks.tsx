import { useState } from 'react';

import AddDatabase from '@/components/services/compose/AddDatabase';
import ServiceBlockDialog from '@/components/services/compose/ServiceBlockDialog';
import type { ComposeBlocks } from '@/components/services/compose/useComposeBlocks';
import type { ServiceTexts } from '@/components/services/useServiceTexts';
import Badge from '@/components/ui/Badge';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import { DialogFor } from '@/components/ui/Dialog';
import EntityIcon from '@/components/ui/EntityIcon';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import ListCard from '@/components/ui/list/ListCard';
import SectionHeader from '@/components/ui/SectionHeader';
import Status from '@/components/ui/Status';
import { shortImage } from '@/lib/containers';
import type { EngineChoice } from '@/lib/engines';
import { moreAbout, updateAction } from '@/lib/imageUpdates';
import type { BlockCheck, ComposeBlock } from '@/types/compose';
import type { ImageStanding, ImageStandings } from '@/types/maintenance';
import type { PortFinding } from '@/types/ports';

const titleOf = ({ service, display }: ComposeBlock) => display.name || service;

const updateLabels = { off: 'Off', same_tag: 'Same tag', patch: 'Patch versions' } as const;

/** Said as a fact: it is a choice, not a fault. What it means for a deploy stands once, over the cards. */
const checkNotes: Record<BlockCheck, string | null> = {
    in_file: null,
    not_needed: null,
    missing: 'No health check in the file',
    no_test: 'Its healthcheck names no test, so the hub ignores it',
    off: 'Health check switched off',
};

/** What stands over the cards. */
export const aboutBlocks = (blocks: ComposeBlock[]) =>
    blocks.some(({ check }) => checkNotes[check])
        ? 'A change here is written into the Compose file. Without a health check, in the file or in its image, a deploy can only tell that a service starts.'
        : 'A change here is written into the Compose file.';

const kindOf = ({ engine }: ComposeBlock) => (engine ? 'database' : 'application');

const columns: Column<ComposeBlock>[] = [
    {
        id: 'name',
        label: 'Service',
        value: titleOf,
        visibility: 'required',
        searchable: ({ service, display }) => `${display.name ?? ''} ${service}`,
        sortable: true,
    },
    { id: 'image', label: 'Image', value: ({ image }) => image, mono: true, searchable: true, sortable: true },
    {
        id: 'volumes',
        label: 'Volumes',
        value: ({ volumes }) => volumes.map(({ name }) => name),
        searchable: true,
    },
    {
        id: 'kind',
        label: 'Kind',
        value: kindOf,
        filter: {
            kind: 'select',
            options: [
                { value: 'application', label: 'Application' },
                { value: 'database', label: 'Database' },
            ],
        },
    },
    {
        id: 'update',
        label: 'Automatic updates',
        value: ({ update }) => update,
        filter: {
            kind: 'multi',
            options: Object.entries(updateLabels).map(([value, label]) => ({ value, label })),
        },
    },
];

const groupings: ListGrouping<ComposeBlock>[] = [
    {
        id: 'kind',
        label: 'Kind',
        key: kindOf,
        groups: [
            { key: 'application', label: 'Applications' },
            { key: 'database', label: 'Databases' },
        ],
    },
];

/** Whether to group by kind from the start. A header over nearly every card would empty the grid. */
export const isMixed = (blocks: ComposeBlock[]) => blocks.length >= 4 && new Set(blocks.map(kindOf)).size > 1;

/** The services of the Compose file in the editor. A change of one is written into that text. */
export default function ServiceBlocks({
    service,
    texts,
    read,
    engines,
    updates,
    busy,
    note,
    onNote,
}: {
    service: string;
    texts: ServiceTexts;
    read: ComposeBlocks;
    engines: EngineChoice[];
    /** Of the saved file's services, how their images stand. */
    updates: ImageStandings;
    busy: boolean;
    /** What the last change did. */
    note: string | null;
    onNote: (note: string | null) => void;
}) {
    const [adding, setAdding] = useState(false);
    const [asking, setAsking] = useState<string | null>(null);
    const [editing, setEditing] = useState<{
        block: ComposeBlock;
        blocks: ComposeBlock[];
        ports: PortFinding[];
        compose: string;
    } | null>(null);
    const now = { compose: texts.compose, env: texts.env };
    const stale = read.stale ? 'The Compose file has a mistake. Fix it first.' : null;
    const edit = async (name: string) => {
        setAsking(name);
        onNote(null);
        try {
            const { blocks, ports, compose, stale } = await read.current();
            const block = blocks.find(({ service }) => service === name);
            // Otherwise its card is gone by now, or says why it can't be edited.
            if (block && !stale && !block.reason) setEditing({ block, blocks, ports, compose });
        } catch {
            onNote(`The hub did not answer, so ${name} can't be edited yet. Try again.`);
        } finally {
            setAsking(null);
        }
    };
    const addButton = (
        <Button
            type="button"
            variant="ghost"
            icon="add"
            disabled={texts.opening}
            reason={stale}
            onClick={() => setAdding(true)}
        >
            Add database
        </Button>
    );

    return (
        <section className="space-y-3">
            <SectionHeader
                title="Services in the file"
                description={
                    read.stale
                        ? 'Fix the file to refresh the services.'
                        : read.blocks.length > 0
                          ? aboutBlocks(read.blocks)
                          : 'None yet. Write the Compose file, or start with a database.'
                }
                actions={addButton}
            />
            <p role="status" className="text-sm text-fg-muted empty:hidden">
                {note}
            </p>
            <DataList
                id="compose-services"
                label="Services in the file"
                noun={['service', 'services']}
                rowId={({ service }) => service}
                columns={columns}
                source={{ kind: 'client', rows: read.blocks }}
                groupings={groupings}
                initial={{ group: isMixed(read.blocks) ? 'kind' : null }}
                pending={({ service }) => (service === asking ? 'Reading' : null)}
                views={['cards']}
                cardPrimary
                actions={(block) => ({
                    primary: {
                        label: 'Edit',
                        icon: 'rename',
                        reason: stale ?? (block.reason && 'It can only be edited in the full text.'),
                        onSelect: () => void edit(block.service),
                    },
                    menu: [
                        updateAction({
                            service,
                            name: block.service,
                            title: titleOf(block),
                            standing: updates[block.service],
                            busy,
                        }),
                    ],
                })}
                renderCard={(block, actions) => (
                    <BlockCard block={block} standing={updates[block.service]} actions={actions} />
                )}
                // The line above says it, beside the button.
                empty={null}
            />
            <DialogFor value={adding || null}>
                {() => (
                    <AddDatabase
                        service={service}
                        texts={now}
                        engines={engines}
                        blocks={read.blocks}
                        onClose={() => setAdding(false)}
                        onDone={(answer, note) => {
                            read.apply(answer, true);
                            onNote(note);
                            setAdding(false);
                        }}
                    />
                )}
            </DialogFor>
            <DialogFor value={editing}>
                {(block) => (
                    <ServiceBlockDialog
                        service={service}
                        {...block}
                        texts={now}
                        onClose={() => setEditing(null)}
                        onDone={(answer) => {
                            read.apply(answer);
                            onNote(answer.note);
                            setEditing(null);
                        }}
                    />
                )}
            </DialogFor>
        </section>
    );
}

/** How many mounts a card names before it only counts them. */
const MOUNTS = 3;

export function BlockCard({
    block,
    standing,
    actions,
}: {
    block: ComposeBlock;
    standing?: ImageStanding;
    actions: React.ReactNode;
}) {
    const { service, display, icon, image, built, ports, volumes, check, update, reason } = block;
    const title = titleOf(block);
    const more = standing && moreAbout(standing);
    const isFile = /^(repo|container):/.test(icon ?? '');

    return (
        <ListCard
            icon={<EntityIcon icon={display.icon} fallback={display.logo ?? 'containers'} size={20} />}
            title={title}
            subtitle={title !== service && <span className="font-mono">{service}</span>}
            actions={actions}
            footer={
                update !== 'off' && (
                    <div className="space-y-1">
                        <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                            <Badge>{update === 'patch' ? 'Installs patch versions' : 'Updates with its tag'}</Badge>
                            {standing?.checked_at && (
                                <Status value={standing.state} detail={standing.version ?? undefined} />
                            )}
                        </div>
                        {more && <p className="text-xs text-fg-muted">{more}</p>}
                    </div>
                )
            }
        >
            <p className="font-mono text-xs text-fg-muted" title={image ?? undefined}>
                {image ? (
                    <Breakable>{shortImage(image)}</Breakable>
                ) : (
                    <span className="font-sans">{built ? 'Built from the repository' : 'No image'}</span>
                )}
            </p>
            {ports.length > 0 && (
                <p className="text-xs text-fg-muted">
                    {ports.length > 1 ? 'Ports ' : 'Port '}
                    <span className="font-mono">{ports.join(', ')}</span>
                </p>
            )}
            {volumes.length > 0 && (
                <div className="space-y-1 text-xs">
                    <p className="text-fg-muted">Volumes</p>
                    <ul className="space-y-0.5">
                        {volumes.slice(0, MOUNTS).map(({ name, target }) => (
                            <li key={target} className="flex flex-wrap items-baseline justify-between gap-x-3">
                                <span>
                                    <Breakable>{name}</Breakable>
                                </span>
                                <span className="font-mono text-fg-muted">
                                    <Breakable>{target}</Breakable>
                                </span>
                            </li>
                        ))}
                    </ul>
                    {volumes.length > MOUNTS && <p className="text-fg-muted">and {volumes.length - MOUNTS} more</p>}
                </div>
            )}
            {checkNotes[check] && <p className="text-xs text-fg-muted">{checkNotes[check]}</p>}
            {isFile && !display.icon && (
                <p className="text-xs text-fg-muted">Its icon is shown after the next deploy.</p>
            )}
            {reason && <p className="text-xs text-warning">{reason}</p>}
        </ListCard>
    );
}
