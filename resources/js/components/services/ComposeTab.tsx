import { Form, router } from '@inertiajs/react';
import { useState } from 'react';
import type { ReactNode, RefObject } from 'react';

import GitSourceFields from '@/components/GitSourceFields';
import type { Draft, StackInfo } from '@/components/services/shared';
import { useSavedText } from '@/components/services/useSavedText';
import Button from '@/components/ui/Button';
import CodeEditor from '@/components/ui/CodeEditor';
import Icon from '@/components/ui/Icon';
import { confirm } from '@/lib/confirm';
import type { GitProvider, GitSource, ProjectService } from '@/types';

export default function ComposeTab({
    service,
    env,
    envOpened,
    stack,
    variables,
    git,
    providers,
    draft,
    draftError,
    wireInto,
    onDraftDone,
    addDatabaseMenu,
    composeForm,
}: {
    service: ProjectService;
    env: string;
    /** `env` sealed by the hub, sent back so a save doesn't undo what changed in the meantime. */
    envOpened: string;
    stack: StackInfo;
    variables: string[];
    git: GitSource | null;
    providers: GitProvider[];
    draft: Draft | null;
    draftError: string | null;
    wireInto: string;
    /** The draft was saved or discarded. */
    onDraftDone: () => void;
    addDatabaseMenu: ReactNode;
    /** Where the page reads unsaved edits from when a database is added. */
    composeForm: RefObject<HTMLDivElement | null>;
}) {
    const compose = useSavedText(composeForm, 'compose', service.compose, service.compose, draft);
    const environment = useSavedText(composeForm, 'env', env, envOpened, draft);

    return (
        <>
            <Source service={service} git={git} providers={providers} />

            <div ref={composeForm}>
                <Form
                    action={`/services/${service.uuid}`}
                    method="put"
                    className="card space-y-3"
                    options={{ preserveScroll: true }}
                    transform={(data) => {
                        compose.sending();
                        environment.sending();

                        return { ...data, env_opened: environment.opened.version };
                    }}
                    onSuccess={({ props }) => {
                        const now = props as unknown as { service: ProjectService; env: string; env_opened: string };
                        compose.saved({ text: now.service.compose, version: now.service.compose });
                        environment.saved({ text: now.env, version: now.env_opened });
                        onDraftDone();
                    }}
                >
                    {({ errors, processing }) => (
                        <>
                            <div className="flex flex-wrap items-center gap-2">
                                <h2 className="font-medium">
                                    Compose file
                                    {git && (
                                        <span className="ml-2 text-xs text-fg-subtle">
                                            read-only, from {git.compose_path}
                                        </span>
                                    )}
                                </h2>
                                <div className="ml-auto">{addDatabaseMenu}</div>
                            </div>
                            {draftError && <p className="text-sm text-danger">{draftError}</p>}
                            {draft && (
                                <div className="flex animate-fade flex-wrap items-center gap-2 rounded-lg border border-accent-ink/40 bg-surface-2 px-3 py-2 text-sm">
                                    <Icon name="info" className="text-accent-ink" />
                                    <span className="min-w-0 flex-1">
                                        Added a {draft.engine} service <code>{draft.service}</code>
                                        {draft.url_variable && (
                                            <>
                                                {' '}
                                                and <code>{draft.url_variable}</code> for <code>{wireInto}</code>
                                            </>
                                        )}
                                        , with a generated password in the environment. Nothing is saved until you press
                                        Save.
                                    </span>
                                    <Button type="button" variant="ghost" onClick={onDraftDone}>
                                        Discard
                                    </Button>
                                </div>
                            )}
                            {stack.error && <p className="text-sm text-danger">{stack.error}</p>}
                            {stack.warnings.map((warning) => (
                                <p key={warning} className="text-sm text-warning">
                                    {warning}
                                </p>
                            ))}
                            <CodeEditor
                                key={`${service.commit ?? 'manual'}-${compose.opened.revision}-${draft?.revision ?? 0}`}
                                name={git ? undefined : 'compose'}
                                label="Compose file"
                                language="yaml"
                                rows={18}
                                sizeKey="compose"
                                defaultValue={draft?.compose ?? compose.opened.text}
                                readOnly={!!git}
                            />
                            {errors.compose && <p className="error whitespace-pre-line">{errors.compose}</p>}
                            {variables.length > 0 && (
                                <p className="text-xs text-fg-subtle">
                                    From the project&apos;s shared databases:{' '}
                                    {variables.map((name) => (
                                        <code key={name} className="mr-1 inline-block whitespace-nowrap">
                                            ${'{'}
                                            {name}
                                            {'}'}
                                        </code>
                                    ))}
                                </p>
                            )}
                            <div>
                                <span className="label">Environment (KEY=value per line, stored encrypted)</span>
                                <CodeEditor
                                    key={`env-${environment.opened.revision}-${draft?.revision ?? 0}`}
                                    name="env"
                                    label="Environment"
                                    language="ini"
                                    rows={6}
                                    sizeKey="environment"
                                    defaultValue={draft?.env ?? environment.opened.text}
                                />
                                {errors.env && <p className="error">{errors.env}</p>}
                            </div>
                            <div className="flex justify-end">
                                <Button disabled={processing}>Save</Button>
                            </div>
                        </>
                    )}
                </Form>
            </div>
        </>
    );
}

function Source({
    service,
    git,
    providers,
}: {
    service: ProjectService;
    git: GitSource | null;
    providers: GitProvider[];
}) {
    const [editing, setEditing] = useState(false);

    if (!git && providers.length === 0) {
        return null;
    }

    return (
        <section className="card space-y-3">
            <div className="flex flex-wrap items-center gap-3">
                <h2 className="font-medium">Source</h2>
                {git ? (
                    <span className="text-sm text-fg-muted">
                        <span className="font-mono">{git.repository}</span> · {git.branch} ·{' '}
                        <span className="font-mono">{git.compose_path}</span>
                        {git.commit && <span className="font-mono text-fg-subtle"> @ {git.commit.slice(0, 12)}</span>}
                        {git.provider ? ` via ${git.provider.name}` : ' (its Git account is gone)'}
                    </span>
                ) : (
                    <span className="text-sm text-fg-subtle">Compose file edited here</span>
                )}
                <div className="ml-auto flex gap-2">
                    <button className="btn-ghost" onClick={() => setEditing(!editing)}>
                        {editing ? 'Cancel' : git ? 'Change' : 'Deploy from Git'}
                    </button>
                    {git && (
                        <button
                            className="btn-ghost"
                            onClick={() =>
                                void confirm('Stop deploying from Git? The current Compose file stays.').then(
                                    (yes) =>
                                        yes &&
                                        router.delete(`/services/${service.uuid}/git-source`, {
                                            preserveScroll: true,
                                        }),
                                )
                            }
                        >
                            Detach
                        </button>
                    )}
                </div>
            </div>

            {editing && (
                <Form
                    action={`/services/${service.uuid}/git-source`}
                    method="put"
                    className="space-y-3"
                    options={{ preserveScroll: true }}
                    onSuccess={() => setEditing(false)}
                >
                    {({ errors, processing }) => (
                        <>
                            <GitSourceFields
                                providers={providers}
                                errors={errors}
                                initial={
                                    git
                                        ? {
                                              provider: git.provider?.uuid,
                                              repository: git.repository,
                                              branch: git.branch,
                                              compose_path: git.compose_path,
                                          }
                                        : undefined
                                }
                            />
                            <Button disabled={processing}>{processing ? 'Fetching…' : 'Save source'}</Button>
                        </>
                    )}
                </Form>
            )}

            {git && git.webhook_secret && (
                <div className="space-y-2 text-sm">
                    <p className="text-fg-muted">
                        Every deploy fetches the branch again. To redeploy on push, add a webhook in the repository
                        settings: payload URL and secret below, content type <code>application/json</code>, push events
                        only.
                    </p>
                    <label className="block">
                        <span className="label">Payload URL</span>
                        <input
                            className="input font-mono text-xs"
                            readOnly
                            value={git.webhook_url}
                            onFocus={(e) => e.target.select()}
                        />
                    </label>
                    <label className="block">
                        <span className="label">Secret</span>
                        <input
                            className="input font-mono text-xs"
                            readOnly
                            value={git.webhook_secret}
                            onFocus={(e) => e.target.select()}
                        />
                    </label>
                    <p className="text-xs text-fg-subtle">
                        GitHub can only deliver it if this hub is reachable from the internet at that address. A Forgejo
                        on your own network can reach it directly.
                    </p>
                </div>
            )}
        </section>
    );
}
