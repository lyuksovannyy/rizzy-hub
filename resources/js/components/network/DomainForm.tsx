import { Form } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import DialogActions from '@/components/network/DialogActions';
import FixedHostname from '@/components/network/FixedHostname';
import HostnameField from '@/components/network/HostnameField';
import { protocolLabel } from '@/components/network/hosts';
import type { Host, Protocol } from '@/components/network/hosts';
import { useMiddlewares } from '@/components/network/MiddlewareFields';
import PortField from '@/components/network/PortField';
import { offeredPorts, pairOf } from '@/components/network/ports';
import PublicPortField from '@/components/network/PublicPortField';
import { useCloudflare } from '@/components/network/useCloudflare';
import { useHostnames } from '@/components/network/useHostnames';
import { usePortCheck } from '@/components/network/usePortCheck';
import SelectField from '@/components/ui/SelectField';
import { reachFor } from '@/lib/reach';

/** Attaches a domain to a service, or changes `host`. Mounted with its dialog, so every opening starts afresh. */
export function DomainForm({
    service,
    machine = null,
    host,
    onCreating,
    onClose,
}: {
    service: { uuid: string; name: string; internal_host?: string | null };
    /** Where a new domain leads: `local`, or a server's UUID. */
    machine?: string | null;
    host?: Host;
    onCreating: (creating: boolean) => void;
    onClose: () => void;
}) {
    const named = { ...service, internal_host: service.internal_host ?? null };
    const { options, failed } = useHostnames(machine, service.uuid, { host });
    const [protocol, setProtocol] = useState<Protocol>(host?.protocol ?? 'http');
    const [hostname, setHostname] = useState(host?.hostname ?? '');
    // Until somebody types one it is the only port there is, if there is only one.
    const [typedPort, setTypedPort] = useState(host ? pairOf(host) : null);
    const [publicPort, setPublicPort] = useState(String(host?.public_port ?? ''));
    const ports = options?.ports ?? [];
    const offered = offeredPorts(ports, protocol);
    const port = typedPort ?? (offered.length === 1 ? offered[0] : '');
    const reach = host?.scope ?? reachFor(hostname);
    const raw = protocol !== 'http';
    const check = usePortCheck(named, { port, protocol, publicPort, hostname, options, host });
    const [proxiedError, setProxiedError] = useState<string>();
    const { proxied, mark, note, noteId } = useCloudflare({ hostname, protocol, options, host, error: proxiedError });
    const middlewares = useMiddlewares({ host, protocol, proxied, onCreating });

    return (
        <>
            <Form
                action={host ? `/service-domains/${host.uuid}` : `/services/${service.uuid}/domains`}
                method={host ? 'put' : 'post'}
                transform={(data) => ({ ...data, ...middlewares.changes })}
                hidden={middlewares.creating}
                options={{ preserveScroll: true }}
                onSuccess={onClose}
                onError={(errors) => setProxiedError(errors.proxied)}
                className="space-y-4"
            >
                {({ errors, processing }) => (
                    <>
                        {host ? (
                            <FixedHostname
                                host={host}
                                trailing={mark}
                                note={note}
                                noteId={noteId}
                                error={errors.hostname}
                            />
                        ) : (
                            <HostnameField
                                service={named}
                                options={options}
                                failed={failed}
                                value={hostname}
                                onChange={setHostname}
                                protocol={protocol}
                                trailing={mark}
                                note={note}
                                noteId={noteId}
                                error={errors.hostname}
                            />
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
                                            reach === 'internal' && value === 'udp'
                                                ? `${protocolLabel.udp}, not over WireGuard`
                                                : protocolLabel[value],
                                    }))}
                                    hint={reach && typeHint(raw, reach === 'public')}
                                    error={errors.protocol}
                                />
                            )}
                            <PortField
                                value={port}
                                onChange={setTypedPort}
                                ports={ports}
                                isRead={options !== null}
                                protocol={protocol}
                                finding={check.finding}
                                isChecked={check.is_checked}
                                error={errors.port}
                            />
                            {raw && (
                                <PublicPortField
                                    value={publicPort}
                                    onChange={setPublicPort}
                                    finding={check.public_finding}
                                    about={check.public_about}
                                    error={errors.public_port}
                                />
                            )}
                            {raw && reach !== 'lan' && reach !== 'internal' && (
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
                        {middlewares.fields(errors)}
                        <DialogActions
                            onClose={onClose}
                            processing={processing}
                            label={host ? 'Save changes' : 'Add domain'}
                            busyLabel={host ? 'Saving…' : 'Adding…'}
                        />
                    </>
                )}
            </Form>
            {middlewares.creator}
        </>
    );
}

/** What keeps the connection safe. */
function typeHint(raw: boolean, isPublic: boolean): string {
    if (raw) return isPublic ? 'Raw ports skip TLS.' : 'Only the proxy’s LAN and WireGuard addresses listen on it.';
    return isPublic
        ? 'The certificate comes by itself.'
        : 'Signed by the hub’s own authority: install that once per device, from Public DNS in Network.';
}
