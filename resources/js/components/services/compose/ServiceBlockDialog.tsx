import { useId, useState } from 'react';

import Field from '@/components/Field';
import { useEngineVersions } from '@/components/services/compose/AddDatabase';
import LiveEditor from '@/components/services/compose/LiveEditor';
import { composeEdit } from '@/components/services/compose/useComposeBlocks';
import { Autocomplete } from '@/components/ui/base/autocomplete';
import { Checkbox } from '@/components/ui/base/checkbox';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import IconPicker from '@/components/ui/IconPicker';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
import Reason from '@/components/ui/Reason';
import SelectField from '@/components/ui/SelectField';
import { plainBreaks } from '@/lib/editorLines';
import type { ComposeAnswer, ComposeBlock, ComposeBlockVolume, ComposeChange, ComposeUpdate } from '@/types/compose';

/** The fields of the dialog, as they are sent. */
export type Details = Record<'display_name' | 'icon' | 'version', string> & { update: ComposeUpdate };

export const detailsOf = ({ display, icon, version, update }: ComposeBlock): Details => ({
    display_name: display.name ?? '',
    icon: icon ?? '',
    version: version ?? '',
    update,
});

/** What was typed over the block's own details: only that is sent, so an edit of the text beside it counts too. */
export function changedDetails(typed: Partial<Details>, block: ComposeBlock): Partial<Details> {
    const own = detailsOf(block);
    const entries = Object.entries(typed).filter(([name, value]) => value.trim() !== own[name as keyof Details]);

    return Object.fromEntries(entries);
}

/** Whether another first number was chosen, which a database's data may not survive. */
export const isAnotherMajor = (from: string | null, to: string) =>
    /^v?\d/.test(from ?? '') &&
    /^v?\d/.test(to) &&
    parseInt(from!.replace(/^v/, '')) !== parseInt(to.replace(/^v/, ''));

type Change = Exclude<ComposeChange, { change: 'none' }>;

const kindLabels = { named: 'Volume', external: 'Shared volume', bind: 'Path on the machine' } as const;

const volumeColumns: Column<ComposeBlockVolume>[] = [
    {
        id: 'name',
        label: 'Volume',
        value: ({ name }) => name,
        visibility: 'required',
        searchable: true,
    },
    {
        id: 'target',
        label: 'Path in the container',
        value: ({ target }) => target,
        cell: ({ target, read_only }) => (
            <>
                <span className="font-mono">
                    <Breakable>{target}</Breakable>
                </span>
                {read_only && <span className="text-fg-muted"> read only</span>}
            </>
        ),
        searchable: true,
        mobile: 'secondary',
    },
    {
        id: 'kind',
        label: 'Kind',
        value: ({ kind }) => kindLabels[kind],
        cell: ({ kind, external }) => (external ? `${kindLabels[kind]}, ${external}` : kindLabels[kind]),
        filter: { kind: 'select' },
        mobile: 'secondary',
    },
];

/**
 * One service of the Compose file. The dialog works on a copy of the file, which the hub changes step
 * by step; the editor of the page gets it with "Apply", and Cancel leaves everything as it was.
 */
export default function ServiceBlockDialog({
    service,
    block: opened,
    blocks,
    texts,
    onClose,
    onDone,
}: {
    service: string;
    block: ComposeBlock;
    blocks: ComposeBlock[];
    /** The page's texts, saved or not. */
    texts: { compose: string; env: string };
    onClose: () => void;
    onDone: (answer: ComposeAnswer) => void;
}) {
    const versionId = useId();
    const name = opened.service;
    /** The file with the changes made so far, once there are any. */
    const [work, setWork] = useState<ComposeAnswer | null>(null);
    const [text, setText] = useState(opened.text);
    const [revision, setRevision] = useState(0);
    const [typed, setTyped] = useState<Partial<Details>>({});
    const [error, setError] = useState<{ at: 'block' | 'details' | 'volume'; message: string } | null>(null);
    const [sending, setSending] = useState(false);

    const known = work?.blocks ?? blocks;
    const block = known.find(({ service }) => service === name) ?? opened;
    const shown = { ...detailsOf(block), ...typed };
    const details = changedDetails(typed, block);
    const retyped = plainBreaks(text) !== plainBreaks(block.text);
    const dirty = work !== null || retyped || Object.keys(details).length > 0;
    const versions = useEngineVersions(block.engine);

    const type = (change: Partial<Details>) => {
        setTyped({ ...typed, ...change });
        setError(null);
    };

    /** Runs the changes one after the other on the copy. What was typed into the text goes first. */
    const run = async (at: 'details' | 'volume', changes: Change[]): Promise<ComposeAnswer | null> => {
        const steps: Change[] = [
            ...(retyped ? [{ change: 'block', service: name, block: text } as const] : []),
            ...changes,
        ];
        setSending(true);
        setError(null);
        let copy = work;
        try {
            for (const step of steps) {
                const from = { compose: copy?.compose ?? texts.compose, env: texts.env };
                const answer = await composeEdit(service, from, step);
                if (answer.error) {
                    setError({ at: step.change === 'block' ? 'block' : at, message: answer.error });
                    return null;
                }
                const note = [copy?.note, answer.note].filter(Boolean).join(' ') || null;
                copy = { ...answer, note };
                setWork(copy);
                setText(answer.blocks.find(({ service }) => service === name)?.text ?? '');
                setRevision((count) => count + 1);
            }
            return copy;
        } catch {
            setError({ at, message: 'The hub did not answer. Try again.' });
            return null;
        } finally {
            setSending(false);
        }
    };

    const apply = async () => {
        if (!dirty) return onClose();
        const changes =
            Object.keys(details).length > 0 ? [{ change: 'details', service: name, ...details } as const] : [];
        const answer = await run('details', changes);
        if (answer) onDone(answer);
    };

    const problem = (at: 'block' | 'details' | 'volume') =>
        error?.at === at && (
            <p role="alert" className="error whitespace-pre-line">
                {error.message}
            </p>
        );

    return (
        <Dialog
            open
            wide
            onClose={onClose}
            dirty={dirty}
            title={`Edit ${name}`}
            description="Written into the Compose file when you apply it. Nothing is stored until you save the file."
        >
            <form
                className="space-y-6"
                onSubmit={(event) => {
                    event.preventDefault();
                    void apply();
                }}
            >
                <div className="grid items-start gap-3 sm:grid-cols-2">
                    <Field
                        label="Display name (optional)"
                        placeholder={name}
                        maxLength={60}
                        value={shown.display_name}
                        onChange={(event) => type({ display_name: event.target.value })}
                    />
                    <IconPicker
                        name="icon"
                        files
                        value={shown.icon}
                        onChange={(icon) => type({ icon })}
                        fallback={block.display.logo ?? 'containers'}
                    />
                    <div>
                        <label htmlFor={versionId} className="label">
                            Version
                        </label>
                        <Autocomplete
                            id={versionId}
                            value={shown.version}
                            disabled={block.version_reason !== null}
                            placeholder={block.version_reason ? '' : 'latest'}
                            aria-describedby={`${versionId}-help`}
                            onChange={(version) => type({ version })}
                            listLabel="Versions"
                            toggle={!!versions && !block.version_reason}
                            options={(versions?.choices ?? []).map(({ version, long_term }) => ({
                                key: version,
                                content: (
                                    <>
                                        <span className="font-mono">{version}</span>
                                        {long_term && <span className="text-xs text-fg-muted">long-term support</span>}
                                    </>
                                ),
                            }))}
                        />
                        <div id={`${versionId}-help`} className="mt-1.5 text-xs">
                            {block.version_reason ? (
                                <Reason>{block.version_reason}</Reason>
                            ) : block.engine && isAnotherMajor(block.version, shown.version) ? (
                                <p className="text-warning">
                                    Another major version may not open the data of this one. Make a backup first.
                                </p>
                            ) : (
                                <p className="text-fg-muted">The tag of its image.</p>
                            )}
                        </div>
                    </div>
                    <SelectField
                        label="Automatic updates"
                        value={shown.update}
                        onChange={(event) => type({ update: event.target.value as ComposeUpdate })}
                        options={[
                            { value: 'off', label: 'Off' },
                            {
                                value: 'same_tag',
                                label: 'When its tag gets a newer image',
                                disabled: block.update_reason !== null,
                            },
                            {
                                value: 'patch',
                                label: 'Also newer patch versions',
                                disabled: block.update_reason !== null,
                            },
                        ]}
                        hint={block.update_reason ?? 'Deployed at night. The old version stays when the new one fails.'}
                    />
                </div>
                {problem('details')}

                <Volumes
                    block={block}
                    blocks={known}
                    busy={sending}
                    note={work?.note ?? null}
                    onAttach={(volume, target, read_only) =>
                        run('volume', [{ change: 'attach_volume', service: name, volume, target, read_only }])
                    }
                    onDetach={(target) => void run('volume', [{ change: 'detach_volume', service: name, target }])}
                />
                {problem('volume')}

                <div className="space-y-1.5">
                    <h3 className="text-sm font-medium">Its part of the Compose file</h3>
                    <LiveEditor
                        text={text}
                        revision={revision}
                        onChange={(next) => {
                            setText(next);
                            if (error?.at === 'block') setError(null);
                        }}
                        label={`Compose text of ${name}`}
                        language="yaml"
                        rows={12}
                        sizeKey="compose-service"
                    />
                    {problem('block')}
                </div>

                <div className="flex justify-end gap-2">
                    <Button type="button" variant="ghost" onClick={onClose}>
                        Cancel
                    </Button>
                    <Button disabled={sending}>{sending ? 'Applying…' : 'Apply'}</Button>
                </div>
            </form>
        </Dialog>
    );
}

function Volumes({
    block,
    blocks,
    busy,
    note,
    onAttach,
    onDetach,
}: {
    block: ComposeBlock;
    blocks: ComposeBlock[];
    busy: boolean;
    note: string | null;
    onAttach: (volume: string, target: string, readOnly: boolean) => Promise<ComposeAnswer | null>;
    onDetach: (target: string) => void;
}) {
    const [attaching, setAttaching] = useState(false);
    return (
        <section className="space-y-3" aria-label="Volumes">
            <div className="flex flex-wrap items-center justify-between gap-3">
                <h3 className="text-sm font-medium">Volumes</h3>
                {!attaching && (
                    <Button type="button" variant="ghost" size="sm" icon="add" onClick={() => setAttaching(true)}>
                        Attach a volume
                    </Button>
                )}
            </div>
            <DataList
                id="compose-service-volumes"
                label="Volumes"
                noun={['volume', 'volumes']}
                rowId={({ target }) => target}
                columns={volumeColumns}
                source={{ kind: 'client', rows: block.volumes }}
                actions={({ target, reason }) => ({
                    primary: {
                        label: 'Detach',
                        reason: busy ? 'Something is being changed.' : reason,
                        onSelect: () => onDetach(target),
                    },
                })}
                empty={
                    <p className="text-sm text-fg-muted">It keeps nothing: what it writes goes with its container.</p>
                }
            />
            <p role="status" className="text-xs text-fg-muted empty:hidden">
                {note}
            </p>
            {attaching && (
                <Attach
                    known={[
                        ...new Set(
                            blocks.flatMap(({ volumes }) =>
                                volumes.filter(({ kind }) => kind !== 'bind').map(({ name }) => name),
                            ),
                        ),
                    ]}
                    busy={busy}
                    onCancel={() => setAttaching(false)}
                    onAttach={async (...volume) => {
                        if (await onAttach(...volume)) setAttaching(false);
                    }}
                />
            )}
        </section>
    );
}

function Attach({
    known,
    busy,
    onCancel,
    onAttach,
}: {
    /** The volumes of the file. */
    known: string[];
    busy: boolean;
    onCancel: () => void;
    onAttach: (volume: string, target: string, readOnly: boolean) => Promise<void>;
}) {
    const id = useId();
    const [volume, setVolume] = useState('');
    const [target, setTarget] = useState('');
    const [readOnly, setReadOnly] = useState(false);
    const [errors, setErrors] = useState<{ volume?: string; target?: string }>({});
    const matching = known.filter((name) => name.includes(volume.trim()));

    const attach = () => {
        const wrong = {
            volume: volume.trim() ? undefined : 'Type a name, like data.',
            target: /^\/./.test(target.trim()) ? undefined : 'Type a path that starts with /, like /data.',
        };
        setErrors(wrong);
        if (!wrong.volume && !wrong.target) void onAttach(volume.trim(), target.trim(), readOnly);
    };

    return (
        <fieldset
            className="space-y-3 border-l-2 border-line pl-4"
            onKeyDown={(event) => {
                // Enter attaches; the dialog's own button would take the half-typed volume for finished.
                if (event.key !== 'Enter' || event.defaultPrevented || !(event.target instanceof HTMLInputElement))
                    return;
                event.preventDefault();
                attach();
            }}
        >
            <legend className="sr-only">Attach a volume</legend>
            <div className="grid items-start gap-3 sm:grid-cols-2">
                <div>
                    <label htmlFor={id} className="label">
                        Volume
                    </label>
                    <Autocomplete
                        id={id}
                        autoFocus
                        value={volume}
                        placeholder="data"
                        maxLength={128}
                        aria-invalid={errors.volume ? true : undefined}
                        aria-describedby={`${id}-help`}
                        onChange={(next) => {
                            setVolume(next);
                            setErrors({ ...errors, volume: undefined });
                        }}
                        listLabel="Volumes of the file"
                        toggle={known.length > 0}
                        options={(known.includes(volume) ? known : matching).map((name) => ({
                            key: name,
                            content: name,
                        }))}
                    />
                    <p
                        id={`${id}-help`}
                        role={errors.volume ? 'alert' : undefined}
                        className={errors.volume ? 'error' : 'mt-1.5 text-xs text-fg-muted'}
                    >
                        {errors.volume ?? 'One of the file, or a new name.'}
                    </p>
                </div>
                <Field
                    label="Path in the container"
                    className="input font-mono"
                    placeholder="/data"
                    maxLength={500}
                    spellCheck={false}
                    value={target}
                    onChange={(event) => {
                        setTarget(event.target.value);
                        setErrors({ ...errors, target: undefined });
                    }}
                    error={errors.target}
                />
            </div>
            <div className="flex flex-wrap items-center justify-between gap-3">
                <label className="flex min-h-7 cursor-pointer items-center gap-3 text-sm pointer-coarse:min-h-11">
                    <Checkbox checked={readOnly} onCheckedChange={setReadOnly} />
                    Read only
                </label>
                <div className="flex gap-2">
                    <Button type="button" variant="ghost" size="sm" onClick={onCancel}>
                        Cancel
                    </Button>
                    <Button type="button" variant="ghost" size="sm" disabled={busy} onClick={attach}>
                        {busy ? 'Attaching…' : 'Attach'}
                    </Button>
                </div>
            </div>
        </fieldset>
    );
}
