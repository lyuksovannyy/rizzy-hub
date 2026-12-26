import { Form } from '@inertiajs/react';

import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import { useLast } from '@/lib/last';
import type { AppInstall } from '@/types/apps';

/** Takes a Garage off its server, together with the S3 destination it is in the hub. */
export default function UninstallGarageDialog({
    target,
    onClose,
}: {
    /** Null keeps the dialog closed. */
    target: AppInstall | null;
    onClose: () => void;
}) {
    const shown = useLast(target);

    return (
        <Dialog open={target !== null} onClose={onClose} title={`Uninstall Garage from ${shown?.host.name ?? ''}?`}>
            {shown && (
                <Form
                    key={shown.uuid}
                    action={`/apps/garage/installs/${shown.uuid}`}
                    method="delete"
                    options={{ preserveScroll: true }}
                    onSuccess={onClose}
                    className="space-y-4"
                >
                    {({ errors, processing }) => (
                        <>
                            <p className="text-sm text-fg-muted">
                                It stops, and its destination {shown.name} leaves S3 storage. The hub can no longer
                                restore the backups that are only there. The files stay on {shown.host.name} unless you
                                tick the box.
                            </p>
                            <label className="flex items-start gap-2 text-sm">
                                <Checkbox name="data" value="1" />
                                Also delete the bucket and every backup in it
                            </label>
                            {errors.server && (
                                <div role="alert" className="space-y-2 text-sm">
                                    <p className="wrap-anywhere text-danger">{errors.server}</p>
                                    <p className="text-fg-muted">
                                        If Garage is already gone from the server, remove its destination on S3 storage
                                        instead.
                                    </p>
                                </div>
                            )}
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
