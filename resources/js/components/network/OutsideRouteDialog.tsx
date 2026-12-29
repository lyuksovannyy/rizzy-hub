import { Form } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import DialogActions from '@/components/network/DialogActions';
import FixedHostname from '@/components/network/FixedHostname';
import HostnameField from '@/components/network/HostnameField';
import { protocolLabel, targetOf } from '@/components/network/hosts';
import type { Host, Protocol, ProxyChoice } from '@/components/network/hosts';
import { ADD_MIDDLEWARE, useMiddlewares } from '@/components/network/MiddlewareFields';
import PublicPortField from '@/components/network/PublicPortField';
import { useCloudflare } from '@/components/network/useCloudflare';
import { useHostnames } from '@/components/network/useHostnames';
import { NOBODY, useOutsidePortCheck } from '@/components/network/usePortCheck';
import { Checkbox } from '@/components/ui/base/checkbox';
import Dialog from '@/components/ui/Dialog';
import SelectField from '@/components/ui/SelectField';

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
    const [creating, setCreating] = useState(false);

    return (
        <Dialog
            open={open}
            onClose={onClose}
            title={creating ? ADD_MIDDLEWARE : 'Add an outside route'}
            description={
                creating
                    ? undefined
                    : `Serves something the hub didn't deploy, such as a router or a system service, through ${
                          proxies.length === 1 ? proxies[0].server : 'one of your proxies'
                      }.`
            }
        >
            <OutsideRouteForm proxies={proxies} onCreating={setCreating} onClose={onClose} />
        </Dialog>
    );
}

/** Adds an outside route, or changes `host`. Mounted with its dialog, so every opening starts afresh. */
export function OutsideRouteForm({
    host,
    proxies,
    onCreating,
    onClose,
}: {
    host?: Host;
    proxies: ProxyChoice[];
    onCreating: (creating: boolean) => void;
    onClose: () => void;
}) {
    const [protocol, setProtocol] = useState<Protocol>(host?.protocol ?? 'http');
    const [hostname, setHostname] = useState(host?.hostname ?? '');
    const [chosen, setChosen] = useState(host?.proxy ?? proxies[0]?.uuid ?? '');
    const proxy = proxies.find(({ uuid }) => uuid === chosen);
    const unreachable =
        proxy && !proxy.address && host?.scope !== 'lan' && host?.scope !== 'internal'
            ? `${proxy.server} has no public address, so the internet can’t reach this name.`
            : undefined;
    const raw = protocol !== 'http';
    const { options, failed } = useHostnames(null, null, { host });
    const [publicPort, setPublicPort] = useState(String(host?.public_port ?? ''));
    const [target, setTarget] = useState(host ? `${targetOf(host, false)}:${host.port}` : '');
    const check = useOutsidePortCheck(chosen, { protocol, target, publicPort, hostname, options, host });
    const [proxiedError, setProxiedError] = useState<string>();
    const { proxied, mark, note, noteId } = useCloudflare({ hostname, protocol, options, host, error: proxiedError });
    const middlewares = useMiddlewares({ host, protocol, proxied, onCreating });

    return (
        <>
            <Form
                action={host ? `/service-domains/${host.uuid}` : `/proxies/${chosen}/routes`}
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
                                server={proxy?.server}
                                problem={unreachable}
                                trailing={mark}
                                note={note}
                                noteId={noteId}
                                error={errors.hostname}
                            />
                        ) : (
                            <HostnameField
                                placeholder="nas.lan"
                                service={NOBODY}
                                options={options}
                                failed={failed}
                                value={hostname}
                                onChange={setHostname}
                                protocol={protocol}
                                anyDomain
                                servedBy={
                                    proxy && {
                                        public: unreachable ? { problem: unreachable } : proxy,
                                        lan: proxy,
                                        internal: proxy,
                                    }
                                }
                                trailing={mark}
                                note={note}
                                noteId={noteId}
                                error={errors.hostname}
                            />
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
                                    <PublicPortField
                                        value={publicPort}
                                        onChange={setPublicPort}
                                        finding={check.public_finding}
                                        asked={check.public_asked}
                                        placeholder="same as the target"
                                        error={errors.public_port}
                                    />
                                )}
                            </div>
                        )}
                        {proxies.length > 1 || errors.proxy ? (
                            <SelectField
                                label="Reached from"
                                name="proxy"
                                value={chosen}
                                onChange={(event) => setChosen(event.target.value)}
                                options={proxies.map(({ uuid, server, address }) => ({
                                    value: uuid,
                                    label: `${server} (${address ?? 'no public address'})`,
                                }))}
                                hint={
                                    host && proxy && proxy.uuid !== host.proxy && !unreachable
                                        ? moveHint(host, proxy)
                                        : 'Its proxy passes the route on, and 127.0.0.1 below is that machine.'
                                }
                                error={errors.proxy}
                            />
                        ) : (
                            <input type="hidden" name="proxy" value={chosen} />
                        )}
                        <Field
                            label="Target"
                            name="target"
                            value={target}
                            onChange={(event) => setTarget(event.target.value)}
                            placeholder={raw ? '127.0.0.1:25565' : '127.0.0.1:8443'}
                            autoComplete="off"
                            autoCapitalize="none"
                            spellCheck={false}
                            required
                            error={errors.target ?? errors.port}
                        />
                        {!raw && (
                            <label className="tap-line flex items-center gap-2 text-sm">
                                <Checkbox name="target_https" value="1" defaultChecked={host?.target_https} /> Target
                                speaks HTTPS (not verified)
                            </label>
                        )}
                        <details>
                            <summary className="tap cursor-pointer text-sm font-medium">Targets and ports</summary>
                            <p className="mt-2 text-xs text-fg-muted">
                                127.0.0.1 is the proxy&apos;s own machine. An address needs its port (127.0.0.1:8443,
                                [fd00::5]:8443); a name without one gets 443 when the target speaks HTTPS, otherwise 80.
                                A web interface still on port 80 or 443 must move first (Mailcow: HTTP_BIND and
                                HTTPS_BIND=127.0.0.1, HTTP_PORT=8080, HTTPS_PORT=8443). Ports another program already
                                holds, such as a mail server&apos;s own 25 or 993, are refused: those keep working
                                without the proxy.
                            </p>
                        </details>
                        {middlewares.fields(errors)}
                        <DialogActions
                            onClose={onClose}
                            processing={processing}
                            label={host ? 'Save changes' : 'Add route'}
                            busyLabel={host ? 'Saving…' : 'Adding…'}
                        />
                    </>
                )}
            </Form>
            {middlewares.creator}
        </>
    );
}

/** What another proxy, one that can serve it, means for a host that answers already. */
function moveHint(host: Host, to: ProxyChoice): string {
    const moves = `${to.server} serves it before ${host.server.name} stops.`;
    if (host.scope !== 'public') return moves;
    if (host.records.length > 0) return `${moves} Its DNS records follow.`;
    return `${moves} You keep its DNS records, so point them at ${to.address} right after.`;
}
