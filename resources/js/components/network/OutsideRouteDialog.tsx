import { Form } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import DialogActions from '@/components/network/DialogActions';
import { protocolLabel } from '@/components/network/hosts';
import type { Protocol } from '@/components/network/hosts';
import { Checkbox } from '@/components/ui/base/checkbox';
import Dialog from '@/components/ui/Dialog';
import SelectField from '@/components/ui/SelectField';
import { reachFor, reachLabel } from '@/lib/reach';

export interface ProxyChoice {
    uuid: string;
    /** The machine it runs on. */
    server: string;
    lan_address: string | null;
}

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

/** Mounted with its dialog, so every opening starts empty. */
function OutsideRouteForm({ proxies, onClose }: { proxies: ProxyChoice[]; onClose: () => void }) {
    const [protocol, setProtocol] = useState<Protocol>('http');
    const [hostname, setHostname] = useState('');
    const [chosen, setChosen] = useState(proxies[0]?.uuid ?? '');
    const proxy = proxies.find(({ uuid }) => uuid === chosen);
    const reach = reachFor(hostname);
    const raw = protocol !== 'http';

    return (
        <Form
            action={`/proxies/${chosen}/routes`}
            method="post"
            options={{ preserveScroll: true }}
            onSuccess={onClose}
            className="space-y-4"
        >
            {({ errors, processing }) => (
                <>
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
                    {proxies.length > 1 && (
                        <SelectField
                            label="Proxy"
                            value={chosen}
                            onChange={(event) => setChosen(event.target.value)}
                            options={proxies.map(({ uuid, server }) => ({ value: uuid, label: server }))}
                        />
                    )}
                    {errors.proxy ? (
                        <p role="alert" className="error">
                            {errors.proxy}
                        </p>
                    ) : (
                        reach === 'lan' &&
                        proxy &&
                        !proxy.lan_address && (
                            <p className="text-xs text-fg-muted">
                                {proxy.server} has no LAN address yet. Set it on the Proxies tab first.
                            </p>
                        )
                    )}
                    <div className="grid gap-4 sm:grid-cols-2">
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
                        {raw && (
                            <Field
                                label="Public port (optional)"
                                name="public_port"
                                type="number"
                                min={1}
                                max={65535}
                                placeholder="same as the target"
                                error={errors.public_port}
                            />
                        )}
                    </div>
                    <Field
                        label="Target"
                        name="target"
                        placeholder={raw ? '127.0.0.1:25565' : '127.0.0.1:8443'}
                        autoComplete="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        required
                        error={errors.target ?? errors.port}
                    />
                    {!raw && (
                        <label className="tap-line flex items-center gap-2 text-sm">
                            <Checkbox name="target_https" value="1" /> Target speaks HTTPS (not verified)
                        </label>
                    )}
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
                    <DialogActions onClose={onClose} processing={processing} label="Add route" busyLabel="Adding…" />
                </>
            )}
        </Form>
    );
}
