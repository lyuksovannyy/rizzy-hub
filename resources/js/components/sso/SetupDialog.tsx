import { Form } from '@inertiajs/react';
import { useState } from 'react';

import DialogActions from '@/components/network/DialogActions';
import HostnameField from '@/components/network/HostnameField';
import { useHostnames } from '@/components/network/useHostnames';
import AdminFields from '@/components/sso/AdminFields';
import Dialog from '@/components/ui/Dialog';
import { BrandIcon } from '@/components/ui/Icon';
import SelectField from '@/components/ui/SelectField';
import type { AdminDefaults, ProxyOption, SetupHost } from '@/types/sso';

/** Installs Authentik with the admin typed here, the only moment one can be made. */
export default function SetupDialog({
    hosts,
    proxies,
    admin,
    open,
    onClose,
}: {
    hosts: SetupHost[];
    proxies: ProxyOption[];
    admin: AdminDefaults;
    open: boolean;
    onClose: () => void;
}) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            wide
            icon={<BrandIcon name="authentik" size={28} className="shrink-0" />}
            title="Set up Authentik"
            description="Installs it, makes your admin and deactivates the built-in akadmin. The hub can't add or reset an admin later, so keep the password."
            // The button that opened it is gone once the setup runs.
            finalFocus={() => document.getElementById('set-up-authentik') ?? document.getElementById('main')}
        >
            <SetupForm hosts={hosts} hasProxy={proxies.length > 0} admin={admin} onClose={onClose} />
        </Dialog>
    );
}

/** What its first host name is made of. */
const authentik = { uuid: null, name: 'auth', internal_host: null };

/** Mounted with its dialog, so every opening starts afresh. */
function SetupForm({
    hosts,
    hasProxy,
    admin,
    onClose,
}: {
    hosts: SetupHost[];
    hasProxy: boolean;
    admin: AdminDefaults;
    onClose: () => void;
}) {
    const [server, setServer] = useState(hosts.find((host) => !host.reason)?.key ?? '');
    const [hostname, setHostname] = useState('');
    const refused = hosts.filter((host) => host.reason);
    const { options, failed } = useHostnames(server || null, null, { open: hasProxy });

    return (
        <Form action="/sso" method="post" onSuccess={onClose} className="space-y-6">
            {({ errors, processing }) => (
                <>
                    <fieldset className="space-y-3">
                        <legend className="mb-3 text-sm font-medium">Where it runs</legend>
                        <div className="grid gap-3 sm:grid-cols-2">
                            <SelectField
                                label="Server"
                                name="server"
                                value={server}
                                onChange={(event) => setServer(event.target.value)}
                                options={hosts.map((host) => ({
                                    value: host.key,
                                    label: host.reason ? `${host.name} (not possible)` : host.name,
                                    disabled: !!host.reason,
                                }))}
                                hint={
                                    refused.length > 0 &&
                                    refused.map((host) => (
                                        <span key={host.key} className="mt-1 block wrap-anywhere">
                                            {host.reason}
                                        </span>
                                    ))
                                }
                                error={errors.server}
                            />
                            {hasProxy && (
                                <HostnameField
                                    label="Domain (recommended)"
                                    placeholder="auth.example.com"
                                    service={authentik}
                                    options={options}
                                    failed={failed}
                                    value={hostname}
                                    onChange={setHostname}
                                    internal={false}
                                    error={errors.hostname}
                                />
                            )}
                        </div>
                        <p className="text-xs text-fg-muted">
                            {hasProxy
                                ? 'Everyone who signs in is sent to this address, and the hub itself signs in over https only. A domain gives it both.'
                                : 'The hub itself signs in over https only. Add a proxy and give Authentik a domain later, and it can.'}
                        </p>
                    </fieldset>

                    <AdminFields admin={admin} errors={errors} />
                    <DialogActions
                        onClose={onClose}
                        processing={processing}
                        label="Set up Authentik"
                        busyLabel="Setting up…"
                    />
                </>
            )}
        </Form>
    );
}
