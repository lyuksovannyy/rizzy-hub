import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { flushSync } from 'react-dom';

import Field from '@/components/Field';
import { useEngineVersions } from '@/components/services/compose/AddDatabase';
import LiveEditor from '@/components/services/compose/LiveEditor';
import { isRetyped, portsAfter, runSteps, stepsOf } from '@/components/services/compose/blockSteps';
import type { Step } from '@/components/services/compose/blockSteps';
import PortFindings, { blockLineOf, marksOf, portsOf } from '@/components/services/compose/PortFindings';
import { AGAIN, composeEdit } from '@/components/services/compose/useComposeBlocks';
import { Autocomplete } from '@/components/ui/base/autocomplete';
import { Checkbox } from '@/components/ui/base/checkbox';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import type { EditorHandle } from '@/components/ui/CodeEditor';
import CopyBlock from '@/components/ui/CopyBlock';
import Dialog from '@/components/ui/Dialog';
import type { IconFallback } from '@/components/ui/EntityIcon';
import IconPicker from '@/components/ui/IconPicker';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
import Reason from '@/components/ui/Reason';
import SelectField from '@/components/ui/SelectField';
import { POLL_HEADER } from '@/lib/unlock';
import type { ComposeAnswer, ComposeBlock, ComposeBlockVolume, ComposeUpdate } from '@/types/compose';
import type { PortFinding } from '@/types/ports';

/** The fields of the dialog, as they are sent. */
export type Details = Record<'display_name' | 'icon' | 'version', string> & { update: ComposeUpdate };

export const detailsOf = ({ display, icon, version, update }: ComposeBlock): Details => ({
    display_name: display.name ?? '',
    icon: icon ?? '',
    version: version ?? '',
    update,
});

/** What is drawn while no icon is chosen. Without a label of its own, a service's icon is its logo already. */
export const logoOf = ({ icon, display }: ComposeBlock): IconFallback =>
    display.logo ?? ((icon ? null : display.icon) as IconFallback | null) ?? 'containers';

/** Typing stops this long before the fields and the text beside them are made to agree. */
const PAUSE = 600;

/** What was typed over the block's own details: only that is sent, so an edit of the text beside it counts too. */
export function changedDetails(typed: Partial<Details>, block: ComposeBlock): Partial<Details> {
    const own = detailsOf(block);
    const entries = Object.entries(typed).filter(([name, value]) => value.trim() !== own[name as keyof Details]);

    return Object.fromEntries(entries);
}

/**
 * What of the typed details still stands over the block once the hub took `sent`: what was typed on since,
 * and what reads the same as the block only because of a space. A field the text changed follows the text.
 */
export function stillTyped(
    current: Partial<Details>,
    before: Partial<Details>,
    sent: Partial<Details>,
    block: ComposeBlock,
    isRetyped: boolean,
): Partial<Details> {
    const own = detailsOf(block);
    const entries = Object.entries(current).filter(([key, value]) => {
        const name = key as keyof Details;
        if (value !== before[name]) return true;
        return name in sent ? own[name] !== value : !isRetyped;
    });

    return Object.fromEntries(entries);
}

/** Whether the tag was emptied. The hub leaves it as it is then, so the dialog must not look as if it went. */
export const isVersionMissing = ({ version }: Partial<Details>) => version?.trim() === '';

/** The most characters the tag of an image may have. The hub refuses a longer one. */
const LONGEST = 128;

const isTooLong = ({ version }: Partial<Details>) => (version?.length ?? 0) > LONGEST;

/** Whether another first number was chosen, which a database's data may not survive. */
export const isAnotherMajor = (from: string | null, to: string) =>
    /^v?\d/.test(from ?? '') &&
    /^v?\d/.test(to) &&
    parseInt(from!.replace(/^v/, '')) !== parseInt(to.replace(/^v/, ''));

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
    ports,
    compose,
    texts,
    onClose,
    onDone,
}: {
    service: string;
    block: ComposeBlock;
    blocks: ComposeBlock[];
    /** What is against the ports of the file. */
    ports: PortFinding[];
    /** The file the block and the blocks were read from. */
    compose: string;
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
    /** What the hub last read as its text. */
    const [given, setGiven] = useState(opened.text);
    const [revision, setRevision] = useState(0);
    const [typed, setTyped] = useState<Partial<Details>>({});
    const [error, setError] = useState<{ at: 'block' | 'details' | 'version' | 'volume'; message: string } | null>(
        null,
    );
    /** What the hub last said of the ports of the text; nothing once it refused that. */
    const [reported, setReported] = useState(ports);
    const editor = useRef<EditorHandle>(null);
    const [sending, setSending] = useState(false);
    /** The health check that is shown to be copied: as it was when it was opened, for the paste goes into the text. */
    const [example, setExample] = useState<{ text: string; replaces: boolean } | null>(null);
    const checkButton = useRef<HTMLButtonElement>(null);
    const checkExample = useRef<HTMLFieldSetElement>(null);

    const known = work?.blocks ?? blocks;
    const block = known.find(({ service }) => service === name) ?? opened;
    const shown = { ...detailsOf(block), ...typed };
    const details = changedDetails(typed, block);
    const retyped = isRetyped(text, given);
    const dirty = work !== null || retyped || Object.keys(details).length > 0;
    const versions = useEngineVersions(block.engine);

    const findings = useMemo(() => portsOf(name, reported), [name, reported]);
    const lineOf = useCallback((finding: PortFinding) => blockLineOf(name, finding), [name]);
    const marks = useMemo(() => marksOf(findings, lineOf), [findings, lineOf]);

    const type = (change: Partial<Details>) => {
        setTyped({ ...typed, ...change });
        setError(null);
    };

    /** Runs the changes one after the other on the copy. What was typed into the text goes first. */
    const run = async (at: 'details' | 'volume', changes: Step[]): Promise<ComposeAnswer | null> => {
        // The hub's own change of the saved file, which a copy of the older one would undo.
        if (texts.compose !== compose) {
            setError({ at, message: 'The Compose file changed while this was open. Close this and edit it again.' });
            return null;
        }
        setSending(true);
        setError(null);
        try {
            const { answer, refused } = await runSteps(
                (compose, step) => composeEdit(service, { compose, env: texts.env }, step),
                compose,
                work,
                stepsOf(name, text, given, changes),
                (answer) => {
                    const next = answer.blocks.find(({ service }) => service === name)?.text ?? '';
                    setWork(answer);
                    setReported(answer.ports);
                    setText(next);
                    setGiven(next);
                    setRevision((count) => count + 1);
                },
            );
            if (!refused) return answer;
            if (refused.step.change === 'block') setReported([]);
            setError({ at: refused.step.change === 'block' ? 'block' : at, message: refused.reason });

            return null;
        } catch {
            setError({ at, message: 'The hub did not answer. Try again.' });
            return null;
        } finally {
            setSending(false);
        }
    };

    const now = useRef(text);
    useLayoutEffect(() => {
        now.current = text;
    });
    /** What the hub answered last. */
    const tried = useRef('');
    const [failures, setFailures] = useState(0);
    // The fields and the text say the same once typing stops. What the hub can't take yet is left as it
    // is, without a word: "Apply" says why.
    const changes = JSON.stringify(details);
    useEffect(() => {
        const fields = JSON.parse(changes) as Partial<Details>;
        const isChanged = Object.keys(fields).length > 0;
        // The hub can't take these versions, so the details wait; the text beside them doesn't.
        const isHeld = isVersionMissing(fields) || isTooLong(fields);
        const sendsDetails = isChanged && !isHeld;
        if (sending || texts.compose !== compose || (!retyped && !sendsDetails)) return;
        let current = true;
        const asked = `${changes}\n${text}`;
        if (tried.current === asked) return;
        const wait = setTimeout(
            () => {
                runSteps(
                    (compose, step) => composeEdit(service, { compose, env: texts.env }, step, { [POLL_HEADER]: '1' }),
                    compose,
                    work,
                    stepsOf(name, text, given, sendsDetails ? [{ change: 'details', service: name, ...fields }] : []),
                    () => {},
                )
                    .then((ran) => {
                        // Typed on meanwhile: the next pause asks again.
                        if (!current || now.current !== text) return;
                        tried.current = asked;
                        const { answer, refused } = ran;
                        setReported((before) => portsAfter(ran) ?? before);
                        const read = refused ? null : answer?.blocks.find(({ service }) => service === name);
                        if (!answer || !read) return;
                        const next = read.text;
                        setWork(answer);
                        setGiven(next);
                        if (!isHeld) setTyped((current) => stillTyped(current, typed, fields, read, retyped));
                        if (!isRetyped(next, text)) return;
                        setText(next);
                        setRevision((count) => count + 1);
                    })
                    .catch(() => current && setFailures((count) => count + 1));
            },
            failures > 0 ? AGAIN : PAUSE,
        );

        return () => {
            current = false;
            clearTimeout(wait);
        };
    }, [
        changes,
        compose,
        failures,
        given,
        name,
        retyped,
        sending,
        service,
        text,
        texts.compose,
        texts.env,
        typed,
        work,
    ]);
    useEffect(() => setFailures(0), [changes, text]);

    const apply = async () => {
        if (!dirty) return onClose();
        if (isVersionMissing(details) || isTooLong(details)) {
            if (isVersionMissing(details))
                setError({ at: 'version', message: `Type a version, like ${block.version}.` });
            document.getElementById(versionId)?.focus();
            return;
        }
        const changes =
            Object.keys(details).length > 0 ? [{ change: 'details', service: name, ...details } as const] : [];
        const answer = await run('details', changes);
        if (answer) onDone(answer);
    };

    const closeExample = () => {
        flushSync(() => setExample(null));
        // Once a check was pasted there is nothing left to show, and its button is gone too.
        if (checkButton.current) checkButton.current.focus();
        else editor.current?.focus();
    };

    const versionError = isTooLong(details)
        ? `Type a shorter version: a tag has at most ${LONGEST} characters.`
        : error?.at === 'version' && error.message;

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
                        fallback={logoOf(block)}
                    />
                    <div>
                        <label htmlFor={versionId} className="label">
                            Version
                        </label>
                        <Autocomplete
                            id={versionId}
                            value={shown.version}
                            disabled={block.version_reason !== null}
                            placeholder={block.version_reason ? '' : (block.version ?? 'latest')}
                            aria-invalid={versionError ? true : undefined}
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
                            {versionError ? (
                                <p role="alert" className="error">
                                    {versionError}
                                </p>
                            ) : block.version_reason ? (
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
                        hint={
                            block.update_reason ??
                            'Deployed at night. The old version stays when the new one fails. Not for images that need a login.'
                        }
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

                <div className="space-y-3">
                    {/* As high without its button, or the editor would move when a pasted check takes that away. */}
                    <div className="flex min-h-7 flex-wrap items-center justify-between gap-3 pointer-coarse:min-h-11">
                        <h3 className="text-sm font-medium">Its part of the Compose file</h3>
                        {(block.check_example || example) && (
                            <Button
                                ref={checkButton}
                                type="button"
                                variant="ghost"
                                size="sm"
                                aria-expanded={example !== null}
                                onClick={() => {
                                    const { check, check_example } = block;
                                    if (example) return closeExample();
                                    if (!check_example) return;
                                    flushSync(() => setExample({ text: check_example, replaces: check !== 'missing' }));
                                    checkExample.current?.focus({ preventScroll: true });
                                    // The text it goes into stays in its place wherever the first words show without that.
                                    checkExample.current?.querySelector('p')?.scrollIntoView({ block: 'nearest' });
                                }}
                            >
                                Health check example
                            </Button>
                        )}
                    </div>
                    <div>
                        <LiveEditor
                            text={text}
                            revision={revision}
                            onChange={(next) => {
                                setText(next);
                                if (error?.at === 'block') setError(null);
                                if (isRetyped(next, given)) return;
                                // Back to what the hub read, which its findings are about.
                                setReported(work?.ports ?? ports);
                                tried.current = '';
                            }}
                            label={`Compose text of ${name}`}
                            language="yaml"
                            rows={12}
                            sizeKey="compose-service"
                            editor={editor}
                            marks={marks}
                        />
                        <PortFindings
                            findings={findings}
                            lineOf={lineOf}
                            onLine={(line) => editor.current?.reveal(line)}
                        />
                    </div>
                    {problem('block')}
                    {/* Under the text it goes into, so that opening and closing it never push that away. */}
                    {example && (
                        <CheckExample
                            ref={checkExample}
                            example={example.text}
                            replaces={example.replaces}
                            onClose={closeExample}
                        />
                    )}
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

/** A health check to copy. The hub can't know which page tells that an app works, so it writes none itself. */
export function CheckExample({
    ref,
    example,
    replaces,
    onClose,
}: {
    ref?: React.Ref<HTMLFieldSetElement>;
    example: string;
    /** Whether the service has a `healthcheck` already, which a second one would clash with. */
    replaces: boolean;
    onClose: () => void;
}) {
    const id = useId();

    return (
        <fieldset
            ref={ref}
            tabIndex={-1}
            aria-describedby={id}
            className="min-w-0 space-y-3 border-l-2 border-line py-1 pl-4"
        >
            <legend className="sr-only">Health check example</legend>
            <p id={id} className="max-w-prose scroll-mb-16 text-sm text-fg-muted">
                With a health check the hub keeps the old version until the new one is healthy. Copy this, change it to
                fit, and paste it at the end of the text above.
                {replaces && ' Remove the healthcheck that is there first.'}
            </p>
            <CopyBlock text={example} exact />
            <div className="flex flex-wrap items-start justify-between gap-3">
                <p className="max-w-prose text-xs text-fg-muted">
                    It asks a page with <code>wget</code>, which the image must have. Use a page that only answers when
                    the app works.
                </p>
                <Button type="button" variant="ghost" size="sm" onClick={onClose}>
                    Close
                </Button>
            </div>
        </fieldset>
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
