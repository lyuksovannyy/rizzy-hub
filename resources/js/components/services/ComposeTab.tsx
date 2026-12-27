import { Form } from '@inertiajs/react';
import type { ReactNode, RefObject } from 'react';

import RepositoryFiles from '@/components/services/compose/RepositoryFiles';
import SourceCard from '@/components/services/compose/SourceCard';
import type { Draft, StackInfo } from '@/components/services/shared';
import { useSavedText } from '@/components/services/useSavedText';
import Button from '@/components/ui/Button';
import CodeEditor from '@/components/ui/CodeEditor';
import Icon from '@/components/ui/Icon';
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
            <SourceCard service={service} git={git} providers={providers} unsaved={compose.edited} />
            {git && <RepositoryFiles service={service.uuid} git={git} />}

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
                                            {git.overrides.some(({ path }) => path === git.compose_path)
                                                ? `your version of ${git.compose_path}`
                                                : `read-only, from ${git.compose_path}`}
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
                                        {draft.generated
                                            ? ', with a generated password in the environment. '
                                            : ', with the password that was in the environment. '}
                                        {draft.note && `${draft.note} `}
                                        Nothing is saved until you press Save.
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
                                placeholder={
                                    'services:\n  web:\n    image: docker.io/library/nginx:1.27\n    ports:\n      - "8080:80"'
                                }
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
