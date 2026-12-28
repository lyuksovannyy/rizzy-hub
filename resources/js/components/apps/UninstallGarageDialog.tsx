import { Form } from '@inertiajs/react';
import { useState } from 'react';

import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import { useLast } from '@/lib/last';
import type { AppInstall } from '@/types/apps';

const onlyThere = ({ only_copies: count }: AppInstall) =>
    !count
        ? 'No backup is only there.'
        : count === 1
          ? "1 backup is only there, and the hub can't restore it any more."
          : `${count} backups are only there, and the hub can't restore them any more.`;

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
    const [data, setData] = useState(false);
    const [asked, setAsked] = useState(target);
    if (asked !== target) {
        setAsked(target);
        if (target) setData(false);
    }
    const lost = shown?.only_copies ?? 0;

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
                                It stops, and its destination {shown.name} leaves S3 storage. {onlyThere(shown)} The
                                files stay on {shown.host.name} unless you tick the box.
                            </p>
                            <label className="flex items-start gap-2 text-sm">
                                <Checkbox name="data" value="1" checked={data} onCheckedChange={setData} />
                                Also delete the bucket and every backup in it
                            </label>
                            {data && lost > 0 && (
                                <p role="alert" className="text-sm text-danger">
                                    {lost === 1
                                        ? 'This deletes the only copy of 1 backup.'
                                        : `This deletes the only copies of ${lost} backups.`}
                                </p>
                            )}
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
