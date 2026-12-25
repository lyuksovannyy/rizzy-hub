import { router } from '@inertiajs/react';
import { useEffect, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import Icon from '@/components/ui/Icon';
import Reason from '@/components/ui/Reason';
import Skeleton from '@/components/ui/Skeleton';
import { getJson } from '@/lib/http';
import { formatTime } from '@/lib/time';
import type { DeploymentRow, RollbackPreview } from '@/types/history';

/** Asks before returning a service to an earlier deployment, once its server said the images are still there. */
export default function RollbackDialog({
    to,
    busy,
    onClose,
}: {
    /** The deployment to return to; none closes the dialog. */
    to: DeploymentRow | null;
    /** Why nothing can be started on the service right now. */
    busy?: string | null;
    onClose: () => void;
}) {
    // Keeps its words while the dialog closes.
    const last = useRef(to);
    if (to) last.current = to;
    const shown = to ?? last.current;

    return (
        <Dialog
            open={to !== null}
            onClose={onClose}
            title={`Roll back ${shown?.service.name ?? ''}`}
            description={shown && `To the deployment of ${formatTime(shown.created_at)}`}
        >
            {shown && <Question key={shown.uuid} to={shown} busy={busy} onClose={onClose} />}
        </Dialog>
    );
}

function Question({ to, busy, onClose }: { to: DeploymentRow; busy?: string | null; onClose: () => void }) {
    const [preview, setPreview] = useState<RollbackPreview | null>(null);
    const [failed, setFailed] = useState(false);
    const [attempt, setAttempt] = useState(0);
    const [sending, setSending] = useState(false);

    useEffect(() => {
        let current = true;
        getJson<RollbackPreview>(`/deployments/${to.uuid}/rollback`)
            .then((answer) => current && setPreview(answer))
            .catch(() => current && setFailed(true));
        return () => {
            current = false;
        };
    }, [to.uuid, attempt]);

    const start = () =>
        router.post(
            `/deployments/${to.uuid}/rollbacks`,
            {},
            {
                preserveScroll: true,
                onStart: () => setSending(true),
                onSuccess: onClose,
                onFinish: () => setSending(false),
            },
        );

    return (
        <div className="space-y-4">
            {preview ? (
                <Returns preview={preview} />
            ) : failed ? (
                <p role="alert" className="flex flex-wrap items-center gap-3 text-sm text-danger">
                    The hub could not tell what this deployment ran.
                    <button
                        type="button"
                        className="btn-ghost"
                        onClick={() => {
                            setFailed(false);
                            setAttempt(attempt + 1);
                        }}
                    >
                        Try again
                    </button>
                </p>
            ) : (
                <div role="status" className="space-y-2">
                    <p className="text-sm text-fg-muted">Asking the server whether its images are still there</p>
                    <Skeleton className="h-32" />
                </div>
            )}
            {!preview?.reason && <Reason>{busy}</Reason>}
            <div className="flex justify-end gap-2">
                <Button type="button" variant="ghost" data-autofocus onClick={onClose}>
                    {preview?.reason ? 'Close' : 'Cancel'}
                </Button>
                {!preview?.reason && (
                    <Button type="button" variant="danger" disabled={!preview || sending} reason={busy} onClick={start}>
                        {sending ? 'Rolling back…' : 'Roll back'}
                    </Button>
                )}
            </div>
        </div>
    );
}

function Returns({ preview }: { preview: RollbackPreview }) {
    if (preview.reason) {
        return (
            <p role="alert" className="text-sm wrap-anywhere text-danger">
                This deployment can&apos;t be returned to. {preview.reason}
            </p>
        );
    }

    const { commit, current_commit: now } = preview;

    return (
        <>
            <section className="space-y-2">
                <h3 className="text-sm font-medium">Comes back, on {preview.server}</h3>
                <dl className="space-y-2 text-sm">
                    <Part name={preview.images.length === 1 ? 'Image' : 'Images'}>
                        <ul className="space-y-1">
                            {preview.images.map((image) => (
                                <li key={image.service}>
                                    <span className="font-medium">{image.service}</span>{' '}
                                    <span className="font-mono text-xs text-fg-muted">
                                        <Breakable>{image.image ? `${image.image} (${image.id})` : image.id}</Breakable>
                                    </span>
                                    {image.same && <span className="text-xs text-fg-muted">, the one it runs now</span>}
                                </li>
                            ))}
                        </ul>
                    </Part>
                    <Part name="Compose file">{preview.compose_differs ? 'As it was then' : 'The same as now'}</Part>
                    <Part name="Variables">
                        {preview.variables.length === 0 ? (
                            'The same as now'
                        ) : (
                            <>
                                As they were then. Different now:{' '}
                                <span className="font-mono text-xs wrap-anywhere">{preview.variables.join(', ')}</span>
                            </>
                        )}
                    </Part>
                    {commit && (
                        <Part name="Commit">
                            <span className="font-mono text-xs">{commit.slice(0, 12)}</span>
                            {now === commit
                                ? ', the same as now'
                                : now && (
                                      <>
                                          , now <span className="font-mono text-xs">{now.slice(0, 12)}</span>
                                      </>
                                  )}
                        </Part>
                    )}
                </dl>
            </section>
            <section className="space-y-2 border-t border-line pt-3">
                <h3 className="text-sm font-medium">Stays as it is</h3>
                <p className="text-sm text-fg-muted">
                    Volumes and everything in them, databases included. A migration the newer version ran is not undone,
                    so the older one may not understand its data. Its sign-in through Authentik and the addresses the
                    hub gave it stay too.
                </p>
                {!preview.undeployed &&
                    (preview.variables.length > 0 || (preview.compose_differs && !preview.branch)) && (
                        <p className="text-sm text-fg-muted">
                            The {preview.branch ? 'variables' : 'Compose file and variables'} it has now stay with the
                            deployment that had them. &ldquo;Load its settings&rdquo; in that row&apos;s menu brings
                            them back.
                        </p>
                    )}
            </section>
            {(preview.branch || preview.undeployed) && (
                <ul className="space-y-2 text-sm">
                    {preview.undeployed && (
                        <Warning>
                            The Compose file and variables as they are now were never deployed. They are replaced and
                            kept nowhere.
                        </Warning>
                    )}
                    {preview.branch && (
                        <Warning>
                            The next push or Redeploy fetches{' '}
                            <span className="font-mono text-xs">{preview.branch}</span> again. Fix or revert it there
                            first, or the newer version comes back.
                        </Warning>
                    )}
                </ul>
            )}
        </>
    );
}

function Part({ name, children }: { name: string; children: ReactNode }) {
    return (
        <div className="sm:grid sm:grid-cols-[7rem_minmax(0,1fr)] sm:gap-x-4">
            <dt className="text-fg-muted">{name}</dt>
            <dd className="min-w-0">{children}</dd>
        </div>
    );
}

function Warning({ children }: { children: ReactNode }) {
    return (
        <li className="flex items-start gap-2">
            <Icon name="warning" className="mt-0.5 shrink-0 text-warning" />
            <span className="min-w-0">{children}</span>
        </li>
    );
}
