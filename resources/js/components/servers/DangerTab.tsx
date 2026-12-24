import { router } from '@inertiajs/react';

import { removalQuestion } from '@/components/servers/ServerList';
import type { ServerTask } from '@/components/servers/SetupTab';
import Button from '@/components/ui/Button';
import Reason from '@/components/ui/Reason';
import { confirm } from '@/lib/confirm';
import type { Server } from '@/types';

export default function DangerTab({
    server,
    restorable,
    kept,
    running,
    onRun,
}: {
    server: Server;
    /** Names of what has a backup to restore. */
    restorable: string[];
    /** Why it can't be removed yet. */
    kept: string | null;
    running: ServerTask | null;
    onRun: (task: ServerTask) => void;
}) {
    const nothing = restorable.length === 0 ? 'Nothing on this server has a finished backup.' : null;
    const restore = async () => {
        const question = `Restore the newest backup of ${restorable.join(', ')} onto ${server.name}? Their current volumes there are overwritten.`;
        if (await confirm(question, { action: 'Restore all' })) onRun('restores');
    };
    const remove = async () => {
        if (await confirm(removalQuestion(server.name), { action: 'Remove server' }))
            router.delete(`/servers/${server.uuid}`);
    };

    return (
        <>
            <section className="card space-y-3">
                <div className="flex flex-wrap items-center gap-3">
                    <h2 className="text-base font-medium">Restore after replacing the machine</h2>
                    <Button
                        type="button"
                        variant="danger"
                        className="ml-auto"
                        disabled={running !== null}
                        reason={nothing}
                        onClick={() => void restore()}
                    >
                        {running === 'restores' ? 'Starting…' : 'Restore all'}
                    </Button>
                </div>
                <p className="max-w-prose text-sm text-fg-muted">
                    Once the new machine is checked and on WireGuard, this overwrites the volumes there with the newest
                    backup{nothing ? '' : ` of ${restorable.join(', ')}`} and deploys everything again.
                </p>
                <Reason>{nothing}</Reason>
            </section>
            <section className="card space-y-3">
                <div className="flex flex-wrap items-center gap-3">
                    <h2 className="text-base font-medium">Remove server</h2>
                    <Button
                        type="button"
                        variant="danger"
                        className="ml-auto"
                        reason={kept}
                        onClick={() => void remove()}
                    >
                        Remove server
                    </Button>
                </div>
                <p className="max-w-prose text-sm text-fg-muted">
                    The hub deletes its keys for {server.name}, takes its WireGuard interface down and gives up{' '}
                    {server.wg_address ?? 'its address'}. The machine itself is not touched otherwise.
                </p>
                <Reason>{kept}</Reason>
            </section>
        </>
    );
}
