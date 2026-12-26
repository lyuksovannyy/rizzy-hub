import { Form } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import CloudflareField from '@/components/network/CloudflareField';
import DialogActions from '@/components/network/DialogActions';
import { protocolLabel, targetOf } from '@/components/network/hosts';
import type { Host, Protocol } from '@/components/network/hosts';
import ProxyField from '@/components/network/ProxyField';
import type { ProxyChoice } from '@/components/network/ProxyField';
import { Checkbox } from '@/components/ui/base/checkbox';
import Dialog from '@/components/ui/Dialog';
import SelectField from '@/components/ui/SelectField';
import { reachFor, reachLabel } from '@/lib/reach';

/** Routes a name to something the hub didn't deploy, through one of `proxies`. */
export default function OutsideRouteDialog({
    proxies,
    open,
    onClose,
}: {
    proxies: ProxyChoice[];
    open: boolean;
    onClose: () => void;
}) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Add an outside route"
            description={`Serves something the hub didn't deploy, such as a router or a system service, through ${
                proxies.length === 1 ? proxies[0].server : 'one of your proxies'
            }.`}
        >
            <OutsideRouteForm proxies={proxies} onClose={onClose} />
        </Dialog>
    );
}

/** Adds an outside route, or changes `host`. Mounted with its dialog, so every opening starts afresh. */
export function OutsideRouteForm({
    host,
    proxies,
    onClose,
}: {
    host?: Host;
    proxies: ProxyChoice[];
    onClose: () => void;
}) {
    const [protocol, setProtocol] = useState<Protocol>(host?.protocol ?? 'http');
    const [hostname, setHostname] = useState('');
    const [chosen, setChosen] = useState(host?.proxy ?? proxies[0]?.uuid ?? '');
    const reach = host?.scope ?? reachFor(hostname);
    const raw = protocol !== 'http';

    return (
        <Form
            action={host ? `/service-domains/${host.uuid}` : `/proxies/${chosen}/routes`}
            method={host ? 'put' : 'post'}
            options={{ preserveScroll: true }}
            onSuccess={onClose}
            className="space-y-4"
        >
            {({ errors, processing }) => (
                <>
                    {!host && (
                        <div>
                            <Field
                                label="Hostname"
                                name="hostname"
                                placeholder="nas.lan"
                                value={hostname}
                                onChange={(event) => setHostname(event.target.value)}
                                autoComplete="off"
                                autoCapitalize="none"
                                spellCheck={false}
                                required
                                error={errors.hostname}
                            />
                            <p className="mt-1.5 text-xs text-fg-muted">
                                {reach
                                    ? `Reach: ${reachLabel[reach]}`
                                    : '.lan and .home stay on your home network, .internal on WireGuard; the rest is on the internet.'}
                            </p>
                        </div>
                    )}
                    {(!host || raw) && (
                        <div className="grid gap-4 sm:grid-cols-2">
                            {!host && (
                                <SelectField
                                    label="Type"
                                    name="protocol"
                                    value={protocol}
                                    onChange={(event) => setProtocol(event.target.value as Protocol)}
                                    options={(['http', 'tcp', 'udp'] as const).map((value) => ({
                                        value,
                                        label: protocolLabel[value],
                                    }))}
                                    error={errors.protocol}
                                />
                            )}
                            {raw && (
                                <Field
                                    label="Public port (optional)"
                                    name="public_port"
                                    type="number"
                                    min={1}
                                    max={65535}
                                    defaultValue={host?.public_port}
                                    placeholder="same as the target"
                                    error={errors.public_port}
                                />
                            )}
                        </div>
                    )}
                    <Field
                        label="Target"
                        name="target"
                        defaultValue={host && `${targetOf(host, false)}:${host.port}`}
                        placeholder={raw ? '127.0.0.1:25565' : '127.0.0.1:8443'}
                        autoComplete="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        required
                        error={errors.target ?? errors.port}
                    />
                    {!raw && (
                        <label className="tap-line flex items-center gap-2 text-sm">
                            <Checkbox name="target_https" value="1" defaultChecked={host?.target_https} /> Target speaks
                            HTTPS (not verified)
                        </label>
                    )}
                    {/* The only proxy still has something to say when it can't serve the name. */}
                    {proxies.length > 1 || (reach === 'lan' && !proxies[0]?.lan_address) || errors.proxy ? (
                        <ProxyField
                            proxies={proxies}
                            value={chosen}
                            onChange={setChosen}
                            reach={reach}
                            host={host}
                            error={errors.proxy ?? (host && errors.hostname)}
                        />
                    ) : (
                        <input type="hidden" name="proxy" value={chosen} />
                    )}
                    {!raw && reach === 'public' && <CloudflareField host={host} />}
                    <details>
                        <summary className="tap cursor-pointer text-sm font-medium">Targets and ports</summary>
                        <p className="mt-2 text-xs text-fg-muted">
                            127.0.0.1 is the proxy&apos;s own machine. An address needs its port (127.0.0.1:8443,
                            [fd00::5]:8443); a name without one gets 443 when the target speaks HTTPS, otherwise 80. A
                            web interface still on port 80 or 443 must move first (Mailcow: HTTP_BIND and
                            HTTPS_BIND=127.0.0.1, HTTP_PORT=8080, HTTPS_PORT=8443). Ports another program already holds,
                            such as a mail server&apos;s own 25 or 993, are refused: those keep working without the
                            proxy.
                        </p>
                    </details>
                    <DialogActions
                        onClose={onClose}
                        processing={processing}
                        label={host ? 'Save changes' : 'Add route'}
                        busyLabel={host ? 'Saving…' : 'Adding…'}
                    />
                </>
            )}
        </Form>
    );
}
