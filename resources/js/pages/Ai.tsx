import { Link, router } from '@inertiajs/react';

import AppLayout from '@/layouts/AppLayout';
import type { Container } from '@/types';

interface Props {
    container: Container | null;
    error: string | null;
    url: string | null;
    image: string;
    version: string;
}

export default function Ai({ container, error, url, image, version }: Props) {
    const running = container?.state === 'running';

    return (
        <AppLayout title="AI" wide>
            <div className="flex flex-wrap items-center gap-3">
                <h1 className="font-semibold">T3 Code</h1>
                <span className="text-xs text-fg-subtle">
                    t3@{version} on {image} · {container ? container.status : 'not created'}
                </span>
                <div className="ml-auto flex gap-2">
                    {running && url && (
                        <a href={url} target="_blank" rel="noreferrer" className="btn-ghost">
                            Open in new tab
                        </a>
                    )}
                    {running ? (
                        <Link href="/ai/container" method="delete" as="button" className="btn-ghost">
                            Stop
                        </Link>
                    ) : (
                        <button className="btn" onClick={() => router.post('/ai/container')}>
                            {container ? 'Start' : 'Create and start'}
                        </button>
                    )}
                </div>
            </div>

            {error && <div className="card text-sm text-danger">{error}</div>}

            {running && url ? (
                <iframe
                    src={url}
                    title="T3 Code"
                    className="h-[calc(100vh-11rem)] w-full rounded-xl border border-line bg-black"
                    allow="clipboard-read; clipboard-write"
                />
            ) : (
                <div className="card max-w-2xl space-y-2 text-sm text-fg-muted">
                    <p>
                        Your AI workspace runs T3 Code in its own Podman container, with Claude Code and Codex installed
                        inside it. You sign in to Claude or ChatGPT there with your own account, through the
                        vendor&apos;s own flow. The hub never sees or stores those tokens.
                    </p>
                    <p>
                        The container has no access to the Podman socket or the host filesystem; its files live in its
                        own volumes.
                    </p>
                </div>
            )}
        </AppLayout>
    );
}
