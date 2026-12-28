import { Form } from '@inertiajs/react';
import { useState } from 'react';

import KeptBackups from '@/components/services/KeptBackups';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import type { BackupPlan } from '@/types/backups';

interface Target {
    server: string;
    name: string;
    main: boolean;
    others: number;
    stored: BackupPlan['stored'];
}

/** Takes T3 Code off one server. */
export default function UninstallAgentDialog({
    target: asked,
    onClose,
}: {
    /** The server it runs on; null keeps the dialog closed. */
    target: Target | null;
    onClose: () => void;
}) {
    // The last one stays in the dialog while it fades out.
    const [target, setTarget] = useState(asked);
    if (asked && asked !== target) setTarget(asked);

    return (
        <Dialog open={asked !== null} onClose={onClose} title={`Uninstall T3 Code from ${target?.name ?? ''}?`}>
            {target && (
                <Form
                    action={`/ai/servers/${target.server}/instance`}
                    method="delete"
                    options={{ preserveScroll: true }}
                    onSuccess={onClose}
                    className="space-y-4"
                >
                    {({ processing }) => (
                        <>
                            <p className="text-sm text-fg-muted">
                                Agents can no longer work on {target.name}. Its sign-ins, sessions and workspace stay in
                                their volumes unless you tick the first box.
                                {target.main &&
                                    target.others > 0 &&
                                    ' This is the main instance; the oldest one left takes over once it is gone.'}
                            </p>
                            <div className="space-y-2">
                                <label className="flex items-start gap-2 text-sm">
                                    <Checkbox name="volumes" value="1" />
                                    Also delete its sign-ins, sessions and workspace
                                </label>
                                <label className="flex items-start gap-2 text-sm">
                                    <Checkbox name="forget" value="1" />
                                    Only take it out of the hub, for a server that is gone
                                </label>
                            </div>
                            <KeptBackups stored={target.stored} />
                            <div className="flex justify-end gap-2">
                                <Button type="button" variant="ghost" onClick={onClose}>
                                    Cancel
                                </Button>
                                <Button variant="danger" disabled={processing}>
                                    {processing ? 'Uninstalling…' : 'Uninstall'}
                                </Button>
                            </div>
                        </>
                    )}
                </Form>
            )}
        </Dialog>
    );
}
