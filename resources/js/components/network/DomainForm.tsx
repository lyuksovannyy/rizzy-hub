import { Form } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import CloudflareField from '@/components/network/CloudflareField';
import DialogActions from '@/components/network/DialogActions';
import { protocolLabel } from '@/components/network/hosts';
import type { Host, Protocol } from '@/components/network/hosts';
import ProxyField from '@/components/network/ProxyField';
import type { ProxyChoice } from '@/components/network/ProxyField';
import { Checkbox } from '@/components/ui/base/checkbox';
import SelectField from '@/components/ui/SelectField';
import { reachFor, reachLabel } from '@/lib/reach';

/** Attaches a domain to a service, or changes `host`. Mounted with its dialog, so every opening starts afresh. */
export function DomainForm({
    service,
    host,
    proxies,
    onClose,
}: {
    service: { uuid: string; internal_host?: string | null };
    host?: Host;
    proxies: ProxyChoice[];
    onClose: () => void;
}) {
    const [protocol, setProtocol] = useState<Protocol>(host?.protocol ?? 'http');
    const [wireguardOnly, setWireguardOnly] = useState(false);
    const [hostname, setHostname] = useState('');
    const [proxy, setProxy] = useState(host?.proxy ?? proxies[0]?.uuid ?? '');
    const reach = host?.scope ?? (wireguardOnly ? 'internal' : reachFor(hostname));
    const local = reach === 'lan' || reach === 'internal';
    const raw = protocol !== 'http';

    return (
        <Form
            action={host ? `/service-domains/${host.uuid}` : `/services/${service.uuid}/domains`}
            method={host ? 'put' : 'post'}
            options={{ preserveScroll: true }}
            onSuccess={onClose}
            className="space-y-4"
        >
            {({ errors, processing }) => (
                <>
                    {!host && (
                        <>
                            <div>
                                {wireguardOnly ? (
                                    <Field
                                        key="internal"
                                        label="Hostname"
                                        value={service.internal_host ?? 'chosen by the hub'}
                                        readOnly
                                        error={errors.hostname}
                                    />
                                ) : (
                                    <Field
                                        key="typed"
                                        label="Hostname"
                                        name="hostname"
                                        placeholder="web.example.com"
                                        value={hostname}
                                        onChange={(event) => setHostname(event.target.value)}
                                        autoComplete="off"
                                        autoCapitalize="none"
                                        spellCheck={false}
                                        required
                                        error={errors.hostname}
                                    />
                                )}
                                <p className="mt-1.5 text-xs text-fg-muted">
                                    {reach
                                        ? `Reach: ${reachLabel[reach]}`
                                        : 'Names ending in .lan or .home stay on your home network; the rest is on the internet.'}
                                </p>
                            </div>
                            <label className="tap-line flex items-center gap-2 text-sm">
                                <Checkbox
                                    name="wireguard_only"
                                    value="1"
                                    checked={wireguardOnly}
                                    onCheckedChange={(checked) => {
                                        setWireguardOnly(checked);
                                        if (checked && protocol === 'udp') setProtocol('tcp');
                                    }}
                                />
                                WireGuard only, under the service&apos;s .internal name
                            </label>
                        </>
                    )}
                    <div className="grid gap-4 sm:grid-cols-2">
                        {!host && (
                            <SelectField
                                label="Type"
                                name="protocol"
                                value={protocol}
                                onChange={(event) => setProtocol(event.target.value as Protocol)}
                                options={(['http', 'tcp', 'udp'] as const).map((value) => ({
                                    value,
                                    label:
                                        wireguardOnly && value === 'udp'
                                            ? `${protocolLabel.udp}, not over WireGuard`
                                            : protocolLabel[value],
                                    disabled: wireguardOnly && value === 'udp',
                                }))}
                                error={errors.protocol}
                            />
                        )}
                        <div>
                            <Field
                                label="Service port"
                                name="port"
                                type="number"
                                min={1}
                                max={65535}
                                defaultValue={host?.port}
                                required
                                error={errors.port}
                            />
                            <p className="mt-1.5 text-xs text-fg-muted">
                                Published on its server: 8080 for &quot;8080:80&quot;.
                            </p>
                        </div>
                        {raw && (
                            <Field
                                label="Public port (optional)"
                                name="public_port"
                                type="number"
                                min={1}
                                max={65535}
                                defaultValue={host?.public_port}
                                placeholder="same as the service port"
                                error={errors.public_port}
                            />
                        )}
                        {raw && !local && (
                            <Field
                                label="SRV service (optional)"
                                name="srv_service"
                                defaultValue={host?.srv_service ?? undefined}
                                placeholder="minecraft"
                                autoCapitalize="none"
                                spellCheck={false}
                                error={errors.srv_service}
                            />
                        )}
                    </div>
                    <ProxyField
                        proxies={proxies}
                        value={proxy}
                        onChange={setProxy}
                        reach={reach}
                        host={host}
                        error={errors.proxy ?? (host && errors.hostname)}
                    />
                    {!raw && !local && <CloudflareField host={host} />}
                    {!host && (
                        <p className="text-xs text-fg-muted">
                            {raw
                                ? local
                                    ? 'The port only listens on the proxy’s LAN or WireGuard address.'
                                    : 'Raw ports skip TLS and never go through Cloudflare.'
                                : local
                                  ? 'Signed by the hub’s own authority: install it once per device from the Public DNS tab in Network.'
                                  : 'Names in a connected DNS account get a wildcard certificate from the hub, others one from the proxy.'}
                        </p>
                    )}
                    <DialogActions
                        onClose={onClose}
                        processing={processing}
                        label={host ? 'Save changes' : 'Add domain'}
                        busyLabel={host ? 'Saving…' : 'Adding…'}
                    />
                </>
            )}
        </Form>
    );
}
