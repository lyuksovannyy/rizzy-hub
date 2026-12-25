import { router } from '@inertiajs/react';
import { useState } from 'react';
import type { FormEvent } from 'react';

import { HostChoice } from '@/components/apps/InstallDialog';
import DialogActions from '@/components/network/DialogActions';
import Dialog from '@/components/ui/Dialog';
import { BrandIcon } from '@/components/ui/Icon';
import type { OutpostOverview } from '@/types/outposts';

/** Why no outpost can be added, or null when some server can take one. */
export function outpostsBlocked({ blocked, hosts }: OutpostOverview): string | null {
    if (blocked) return blocked;

    return hosts.some((host) => !host.reason) ? null : 'No other server can take an outpost right now.';
}

/** Adds an outpost to each of the servers picked. */
export default function AddOutpostsDialog({
    outposts,
    open,
    onClose,
}: {
    outposts: OutpostOverview;
    open: boolean;
    onClose: () => void;
}) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            icon={<BrandIcon name="authentik" size={28} className="shrink-0" />}
            title="Add outposts"
            description={`The proxy on each server then asks the outpost beside it who is signed in, instead of ${outposts.core_name} on another machine.`}
        >
            <Servers outposts={outposts} onClose={onClose} />
        </Dialog>
    );
}

function Servers({ outposts, onClose }: { outposts: OutpostOverview; onClose: () => void }) {
    const free = outposts.hosts.filter((host) => !host.reason).map((host) => host.key);
    const [picked, setPicked] = useState<string[]>(free.length === 1 ? free : []);
    const [error, setError] = useState<string>();
    const [processing, setProcessing] = useState(false);
    // One that was free may have got an outpost while this was open.
    const servers = picked.filter((key) => free.includes(key));

    const change = (keys: string[]) => {
        setError(undefined);
        setPicked(keys);
    };
    const submit = (event: FormEvent) => {
        event.preventDefault();
        if (servers.length === 0) {
            setError('Pick at least one server.');
            return;
        }
        router.post(
            `/sso/${outposts.core}/outposts`,
            { servers },
            {
                preserveScroll: true,
                preserveState: true,
                onStart: () => setProcessing(true),
                onSuccess: onClose,
                onError: (errors) => setError(Object.values(errors)[0]),
                onFinish: () => setProcessing(false),
            },
        );
    };

    return (
        <form onSubmit={submit} className="space-y-4" noValidate>
            <fieldset aria-describedby={error ? 'outposts-error' : undefined}>
                <legend className="label">Servers</legend>
                <ul className="divide-y divide-line border-y border-line">
                    {outposts.hosts.map((host) => (
                        <HostChoice
                            key={host.key}
                            host={host}
                            several
                            checked={servers.includes(host.key)}
                            onPick={(on) =>
                                change(free.filter((key) => (key === host.key ? on : servers.includes(key))))
                            }
                        />
                    ))}
                </ul>
                {free.length > 1 && (
                    <button
                        type="button"
                        className="tap mt-2 text-sm text-accent-ink hover:underline"
                        onClick={() => change(servers.length === free.length ? [] : free)}
                    >
                        {servers.length === free.length ? 'Clear the choice' : `Pick all ${free.length}`}
                    </button>
                )}
                {error && (
                    <p id="outposts-error" role="alert" className="error wrap-anywhere">
                        {error}
                    </p>
                )}
            </fieldset>
            <DialogActions
                onClose={onClose}
                processing={processing}
                label={servers.length > 1 ? `Add ${servers.length} outposts` : 'Add outpost'}
                busyLabel="Adding…"
            />
        </form>
    );
}
