import { Form } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import DialogActions from '@/components/network/DialogActions';
import { notReady } from '@/components/servers/readiness';
import Dialog from '@/components/ui/Dialog';
import SelectField from '@/components/ui/SelectField';

export interface InstallTarget {
    uuid: string;
    name: string;
    host: string;
    runtime: 'podman' | 'docker';
    status: string;
}

const problemOf = ({ runtime, status }: InstallTarget) =>
    runtime === 'docker' ? 'runs Docker, needs Podman' : notReady(status);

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
    const server = picked ?? servers.find((target) => !problemOf(target))?.uuid ?? servers[0]?.uuid ?? '';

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
                                options={servers.map((target) => {
                                    const problem = problemOf(target);
                                    return {
                                        value: target.uuid,
                                        label: `${target.name} (${problem ?? target.host})`,
                                        disabled: problem !== null,
                                    };
                                })}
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
                        <DialogActions
                            onClose={onClose}
                            processing={processing}
                            error={errors.install}
                            label="Install Garage"
                            busyLabel="Installing, up to a minute…"
                        />
                    </>
                )}
            </Form>
        </Dialog>
    );
}
