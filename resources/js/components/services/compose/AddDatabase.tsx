import { useEffect, useState } from 'react';

import { composeEdit } from '@/components/services/compose/useComposeBlocks';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import { BrandIcon } from '@/components/ui/Icon';
import SelectField from '@/components/ui/SelectField';
import type { EngineChoice } from '@/lib/engines';
import { getJson } from '@/lib/http';
import type { ComposeAnswer, ComposeBlock } from '@/types/compose';

export interface EngineVersions {
    latest: string;
    choices: { version: string; long_term: boolean }[];
    /** False when the registry did not answer, so `latest` is the one the hub came with. */
    from_registry: boolean;
}

/** The releases of an engine to choose from; null until they are known, or without an engine. */
export function useEngineVersions(engine: string | null): EngineVersions | null {
    const [answer, setAnswer] = useState<{ engine: string; versions: EngineVersions } | null>(null);
    useEffect(() => {
        if (!engine) return;
        let current = true;
        getJson<EngineVersions>(`/database-engines/${engine}/versions`)
            .then((versions) => current && setAnswer({ engine, versions }))
            // Without them the hub still picks the newest.
            .catch(() => undefined);
        return () => {
            current = false;
        };
    }, [engine]);

    return answer?.engine === engine ? answer.versions : null;
}

/** What was added, in a sentence. */
export function addedNote(label: string, before: ComposeBlock[], answer: ComposeAnswer, app: string): string {
    const known = new Set(before.map(({ service }) => service));
    const added = answer.blocks.find(({ service }) => !known.has(service))?.service;

    return [
        `Added ${label}${added ? ` as ${added}` : ''}.`,
        app && `${app} gets its address in a variable.`,
        'Its password is in the environment.',
        answer.note,
        'Nothing is stored until you save.',
    ]
        .filter(Boolean)
        .join(' ');
}

/** Writes a database into the Compose file in the editor, with a password in the environment. */
export default function AddDatabase({
    service,
    texts,
    engines,
    blocks,
    onClose,
    onDone,
}: {
    service: string;
    texts: { compose: string; env: string };
    engines: EngineChoice[];
    blocks: ComposeBlock[];
    onClose: () => void;
    onDone: (answer: ComposeAnswer, note: string) => void;
}) {
    const offered = engines.filter((engine) => engine.offered);
    const apps = blocks.filter((block) => !block.engine && !block.reason).map((block) => block.service);
    const [engine, setEngine] = useState(offered[0]?.key ?? '');
    const [version, setVersion] = useState('');
    const [app, setApp] = useState(apps[0] ?? '');
    const [updates, setUpdates] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [sending, setSending] = useState(false);
    const versions = useEngineVersions(engine);
    const label = offered.find(({ key }) => key === engine)?.label ?? 'database';

    const add = async () => {
        setSending(true);
        setError(null);
        try {
            const answer = await composeEdit(service, texts, {
                change: 'database',
                engine,
                version,
                app,
                update: updates ? 'patch' : 'off',
            });
            if (answer.error) setError(answer.error);
            else onDone(answer, addedNote(label, blocks, answer, app));
        } catch {
            setError('The hub did not answer. Try again.');
        } finally {
            setSending(false);
        }
    };

    return (
        <Dialog
            open
            onClose={onClose}
            title="Add a database"
            description="It is written into the Compose file with a volume, a health check and a new password."
        >
            <form
                className="space-y-4"
                onSubmit={(event) => {
                    event.preventDefault();
                    void add();
                }}
            >
                <fieldset>
                    <legend className="label">Database</legend>
                    <div className="grid grid-cols-2 gap-2 sm:grid-cols-3">
                        {offered.map(({ key, label, brand }) => (
                            <label
                                key={key}
                                className="flex min-h-11 cursor-pointer items-center gap-2.5 rounded-lg px-3 py-2 text-sm ring-1 ring-line-strong ring-inset hover:bg-hover has-checked:bg-surface-2 has-checked:ring-2 has-checked:ring-fg has-focus-visible:outline-2 has-focus-visible:outline-offset-2 has-focus-visible:outline-focus"
                            >
                                <input
                                    type="radio"
                                    name="engine"
                                    value={key}
                                    checked={key === engine}
                                    onChange={() => {
                                        setEngine(key);
                                        setVersion('');
                                    }}
                                    className="sr-only"
                                />
                                <BrandIcon name={brand} fallback="databases" size={20} />
                                <span className="font-medium">{label}</span>
                            </label>
                        ))}
                    </div>
                </fieldset>
                <SelectField
                    label="Version"
                    value={version}
                    onChange={(event) => setVersion(event.target.value)}
                    options={[
                        { value: '', label: versions ? `${versions.latest} (newest)` : 'Newest release' },
                        ...(versions?.choices ?? [])
                            .filter((choice) => choice.version !== versions?.latest)
                            .map((choice) => ({
                                value: choice.version,
                                label: `${choice.version}${choice.long_term ? ' (long-term support)' : ''}`,
                            })),
                    ]}
                    hint={
                        versions && !versions.from_registry
                            ? 'The registry did not answer, so this is the version the hub came with.'
                            : 'Written in full, so it changes only when you change it.'
                    }
                />
                {apps.length > 0 && (
                    <SelectField
                        label="Connect to (optional)"
                        value={app}
                        onChange={(event) => setApp(event.target.value)}
                        options={[
                            ...apps.map((name) => ({ value: name, label: name })),
                            { value: '', label: 'No service' },
                        ]}
                        hint="That service gets the address of the database in its environment."
                    />
                )}
                <label className="flex min-h-7 cursor-pointer items-center gap-3 text-sm pointer-coarse:min-h-11">
                    <Checkbox checked={updates} onCheckedChange={setUpdates} />
                    Install newer patch versions by itself
                </label>
                {error && (
                    <p role="alert" className="error">
                        {error}
                    </p>
                )}
                <div className="flex justify-end gap-2 pt-1">
                    <Button type="button" variant="ghost" onClick={onClose}>
                        Cancel
                    </Button>
                    <Button disabled={sending || !engine}>{sending ? 'Adding…' : 'Add database'}</Button>
                </div>
            </form>
        </Dialog>
    );
}
