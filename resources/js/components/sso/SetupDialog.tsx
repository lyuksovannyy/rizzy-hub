import { Form } from '@inertiajs/react';

import Field from '@/components/Field';
import DialogActions from '@/components/network/DialogActions';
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
    const first = hosts.find((host) => !host.reason);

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
            <Form action="/sso" method="post" onSuccess={onClose} className="space-y-6">
                {({ errors, processing }) => (
                    <>
                        <fieldset className="space-y-3">
                            <legend className="mb-3 text-sm font-medium">Where it runs</legend>
                            <div className="grid gap-3 sm:grid-cols-2">
                                <SelectField
                                    label="Server"
                                    name="server"
                                    defaultValue={first?.key}
                                    options={hosts.map((host) => ({
                                        value: host.key,
                                        label: host.reason ? `${host.name} (${host.reason})` : host.name,
                                        disabled: !!host.reason,
                                    }))}
                                    error={errors.server}
                                />
                                {proxies.length > 0 && (
                                    <Field
                                        label="Domain (recommended)"
                                        name="hostname"
                                        placeholder="auth.example.com"
                                        autoComplete="off"
                                        error={errors.hostname}
                                    />
                                )}
                            </div>
                            {proxies.length > 1 && (
                                <SelectField
                                    label="Proxy"
                                    name="proxy"
                                    options={proxies.map((proxy) => ({ value: proxy.uuid, label: proxy.server }))}
                                    error={errors.proxy}
                                />
                            )}
                            {proxies.length === 1 && <input type="hidden" name="proxy" value={proxies[0].uuid} />}
                            <p className="text-xs text-fg-muted">
                                {proxies.length > 0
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
                            error={proxies.length <= 1 ? errors.proxy : undefined}
                        />
                    </>
                )}
            </Form>
        </Dialog>
    );
}
