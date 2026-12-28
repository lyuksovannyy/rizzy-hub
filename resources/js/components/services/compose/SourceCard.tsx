import { Form, router } from '@inertiajs/react';
import type { FormComponentRef } from '@inertiajs/core';
import { useId, useRef, useState } from 'react';

import GitSourceFields from '@/components/GitSourceFields';
import Button from '@/components/ui/Button';
import Segmented from '@/components/ui/Segmented';
import { confirm, confirmFirst } from '@/lib/confirm';
import { shortAddress } from '@/lib/gitSource';
import type { GitProvider, GitSource, ProjectService } from '@/types';

type Kind = 'compose' | 'git';

/**
 * Where the Compose file comes from: written here, or fetched from a repository. The switch only
 * shows the other side; that side's own button is what changes the source.
 */
export default function SourceCard({
    service,
    git,
    providers,
    unsaved,
}: {
    service: ProjectService;
    git: GitSource | null;
    providers: GitProvider[];
    /** Whether the Compose editor holds edits that are not saved. */
    unsaved: () => boolean;
}) {
    const used: Kind = git ? 'git' : 'compose';
    const heading = useId();
    const [shown, setShown] = useState<Kind | null>(null);
    const [changing, setChanging] = useState(false);
    const side = shown ?? used;
    const settled = () => {
        setShown(null);
        setChanging(false);
    };
    const option = (value: Kind, label: string) => ({
        value,
        label: (
            <>
                {label}
                {value === used && <span className="text-xs text-fg-muted">In use</span>}
            </>
        ),
    });

    return (
        <section className="card space-y-3" aria-labelledby={heading}>
            <div className="flex flex-wrap items-center justify-between gap-3">
                <h2 id={heading} className="text-base font-medium">
                    Source
                </h2>
                <Segmented
                    label="Where the Compose file comes from"
                    value={side}
                    onChange={setShown}
                    options={[option('compose', 'Compose file'), option('git', 'Git repository')]}
                />
            </div>

            {side === 'compose' &&
                (git ? (
                    <ByHand service={service} git={git} onDone={settled} />
                ) : (
                    <p className="text-sm text-fg-muted">
                        The Compose file below is written here and deployed as saved.
                    </p>
                ))}
            {side === 'git' && git && !changing && <InUse git={git} onChange={() => setChanging(true)} />}
            {side === 'git' && (!git || changing) && (
                <Repository
                    service={service}
                    git={git}
                    providers={providers}
                    unsaved={unsaved}
                    onDone={settled}
                    onCancel={git ? () => setChanging(false) : undefined}
                />
            )}
        </section>
    );
}

function InUse({ git, onChange }: { git: GitSource; onChange: () => void }) {
    return (
        <>
            <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="min-w-0 space-y-1 text-sm">
                    <p className="font-mono wrap-anywhere">{nameOf(git)}</p>
                    <p className="text-fg-muted">
                        <span className="font-mono wrap-anywhere">{git.compose_path}</span> on{' '}
                        <span className="font-mono wrap-anywhere">{git.branch}</span>
                        {git.commit && (
                            <>
                                , read at <span className="font-mono">{git.commit.slice(0, 12)}</span>
                            </>
                        )}
                        {git.url ? ', a public link' : git.provider && `, through ${git.provider.name}`}
                    </p>
                    {!git.url && !git.provider && (
                        <p className="text-danger">
                            Its Git account is gone, so the next deploy fails. Change the source to one that is
                            connected.
                        </p>
                    )}
                </div>
                <Button type="button" variant="ghost" onClick={onChange}>
                    Change repository
                </Button>
            </div>
            {git.webhook_secret && <Webhook git={git} secret={git.webhook_secret} />}
        </>
    );
}

function Repository({
    service,
    git,
    providers,
    unsaved,
    onDone,
    onCancel,
}: {
    service: ProjectService;
    git: GitSource | null;
    providers: GitProvider[];
    unsaved: () => boolean;
    onDone: () => void;
    onCancel?: () => void;
}) {
    const form = useRef<FormComponentRef>(null);
    const [ready, setReady] = useState(true);
    const question = (path: string) =>
        [
            `Use this repository? Its ${path} replaces the file of this service.`,
            unsaved() && 'What you typed into the Compose editor stays in this browser as a draft.',
            service.status !== 'new' && 'The saved file stays only in the history of the deploys that ran it.',
        ]
            .filter(Boolean)
            .join(' ');

    return (
        <Form
            ref={form}
            action={`/services/${service.uuid}/git-source`}
            method="put"
            className="space-y-3"
            options={{ preserveScroll: true }}
            onBefore={(visit) => {
                // Asking whether to replace the file by nothing would be noise: the hub says what is missing.
                const { repository, git_url, compose_path } = visit.data as Record<string, string | undefined>;
                if (!(repository || git_url) || !compose_path) return true;
                const replaces = !git && (service.compose.trim() !== '' || unsaved());
                const ask = confirmFirst(question(compose_path), () => form.current?.submit(), {
                    action: 'Use this repository',
                });
                return !replaces || ask();
            }}
            onSuccess={onDone}
        >
            {({ errors, processing }) => (
                <>
                    <GitSourceFields
                        providers={providers}
                        errors={errors}
                        onReady={setReady}
                        initial={
                            git
                                ? {
                                      provider: git.provider?.uuid,
                                      repository: git.repository ?? undefined,
                                      url: git.url ?? undefined,
                                      branch: git.branch,
                                      compose_path: git.compose_path,
                                  }
                                : undefined
                        }
                    />
                    <div className="flex flex-wrap justify-end gap-2 pt-1">
                        {onCancel && (
                            <Button type="button" variant="ghost" onClick={onCancel}>
                                Cancel
                            </Button>
                        )}
                        <Button variant="ghost" disabled={processing || !ready}>
                            {processing || !ready ? 'Reading it…' : 'Use this repository'}
                        </Button>
                    </div>
                </>
            )}
        </Form>
    );
}

function ByHand({ service, git, onDone }: { service: ProjectService; git: GitSource; onDone: () => void }) {
    const [sending, setSending] = useState(false);
    // The Compose file's own version is the text that goes on.
    const others = git.overrides.filter(({ path }) => path !== git.compose_path).length;
    const lost =
        others > 0 && ` Your versions of ${others === 1 ? '1 other file' : `${others} other files`} are deleted.`;

    const unbuildable =
        git.builds &&
        " The file builds images from the repository, so it can't be saved or deployed here while a service in it has `build:`.";

    const disconnect = async () => {
        const question = `Edit the Compose file by hand from now on? Deploys no longer fetch ${nameOf(git)}, and pushes to it deploy nothing.${unbuildable || ''}${lost || ''}`;
        if (!(await confirm(question, { action: 'Edit by hand' }))) return;
        router.delete(`/services/${service.uuid}/git-source`, {
            preserveScroll: true,
            onStart: () => setSending(true),
            onFinish: () => setSending(false),
            onSuccess: onDone,
        });
    };

    return (
        <div className="flex flex-wrap items-center justify-between gap-3">
            <div className="max-w-prose min-w-0 flex-1 basis-64 space-y-1 text-sm">
                <p className="text-fg-muted">
                    Keeps the Compose file as it is now and lets you write it here. Deploys then stop following the
                    repository.
                    {lost}
                </p>
                {unbuildable && <p className="text-warning">{unbuildable}</p>}
            </div>
            <Button type="button" variant="ghost" disabled={sending} onClick={() => void disconnect()}>
                {sending ? 'Disconnecting…' : 'Edit by hand from now on'}
            </Button>
        </div>
    );
}

function Webhook({ git, secret }: { git: GitSource; secret: string }) {
    return (
        <details className="border-t border-line pt-3 text-sm">
            <summary className="tap cursor-pointer font-medium">Deploy on every push</summary>
            <div className="mt-3 space-y-3">
                <p className="max-w-prose text-fg-muted">
                    Every deploy fetches the branch again. To have a push start one, add a webhook in the
                    repository&apos;s settings: content type <code>application/json</code>, push events only.
                    {git.url && ' That works only for a repository whose settings you can open.'}
                </p>
                <Copied label="Payload URL" value={git.webhook_url} />
                <Copied label="Secret" value={secret} />
                <p className="max-w-prose text-xs text-fg-muted">
                    GitHub can only deliver it if this hub is reachable from the internet at that address. A Forgejo on
                    your own network can reach it directly.
                </p>
            </div>
        </details>
    );
}

function Copied({ label, value }: { label: string; value: string }) {
    return (
        <label className="block">
            <span className="label">{label}</span>
            <input className="input font-mono text-xs" readOnly value={value} onFocus={(e) => e.target.select()} />
        </label>
    );
}

const nameOf = (git: GitSource) => (git.url ? shortAddress(git.url) : (git.repository ?? ''));
