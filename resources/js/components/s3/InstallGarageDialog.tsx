import { Form } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import SelectField from '@/components/ui/SelectField';

export interface InstallTarget {
    uuid: string;
    name: string;
    host: string;
    runtime: 'podman' | 'docker';
}

/** Installs a single-node Garage on one of `servers` and adds it as a destination. */
export default function InstallGarageDialog({
    open,
    servers,
    onClose,
}: {
    open: boolean;
    servers: InstallTarget[];
    onClose: () => void;
}) {
    const [picked, setPicked] = useState<string | null>(null);
    const server = picked ?? servers.find(({ runtime }) => runtime === 'podman')?.uuid ?? '';

    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Install Garage"
            description="Runs a single-node S3 server as a rootless Podman Quadlet, creates the bucket and keys, and adds it as the last destination."
        >
            <Form action={`/servers/${server}/s3`} method="post" onSuccess={onClose} className="space-y-3">
                {({ errors, processing }) => (
                    <>
                        {servers.length > 1 && (
                            <SelectField
                                label="Server"
                                value={server}
                                onChange={(event) => setPicked(event.target.value)}
                                options={servers.map(({ uuid, name, host, runtime }) => ({
                                    value: uuid,
                                    label:
                                        runtime === 'docker'
                                            ? `${name} (runs Docker, needs Podman)`
                                            : `${name} (${host})`,
                                    disabled: runtime === 'docker',
                                }))}
                            />
                        )}
                        <Field label="Name" name="name" defaultValue="s3" maxLength={32} error={errors.name} />
                        <div className="grid gap-3 sm:grid-cols-2">
                            <Field label="Bucket" name="bucket" defaultValue="backups" error={errors.bucket} />
                            <Field
                                label="Port"
                                name="port"
                                type="number"
                                min={1024}
                                max={65535}
                                defaultValue="3900"
                                error={errors.port}
                            />
                        </div>
                        <p className="text-xs text-fg-muted">
                            It listens only on the server&apos;s WireGuard address, so the test passes only if the
                            hub&apos;s own machine is in the WireGuard network too.
                        </p>
                        <div className="flex justify-end gap-2 pt-1">
                            <Button type="button" variant="ghost" onClick={onClose}>
                                Cancel
                            </Button>
                            <Button disabled={processing || !server}>
                                {processing ? 'Installing, up to a minute…' : 'Install Garage'}
                            </Button>
                        </div>
                    </>
                )}
            </Form>
        </Dialog>
    );
}
