import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import HostList, { protocolLabel } from '@/components/network/HostList';
import type { Protocol, ProxyRoute } from '@/components/network/HostList';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import LogView from '@/components/ui/LogView';
import Menu, { MenuItem, MenuSeparator } from '@/components/ui/Menu';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import SelectField from '@/components/ui/SelectField';
import Status from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import AppLayout from '@/layouts/AppLayout';
import { confirm } from '@/lib/confirm';
import { reachFor, reachLabel } from '@/lib/reach';

interface Proxy {
    uuid: string;
    acme_email: string | null;
    lan_address: string | null;
    status: string;
    status_detail: string | null;
    synced_at: string | null;
}

interface ProxyEntry {
    proxy: Proxy;
    server: { uuid: string; name: string; wg_address: string | null };
    publicAddress: string | null;
    routes: ProxyRoute[];
}

interface Machine {
    uuid: string;
    name: string;
    host: string;
}

export default function ProxiesIndex({ proxies, machines }: { proxies: ProxyEntry[]; machines: Machine[] }) {
    const [installing, setInstalling] = useState(false);
    const hosts = proxies.flatMap(({ server, routes }) => routes.map((route) => ({ ...route, server })));
    const add = machines.length > 0 && (
        <Button type="button" icon="add" onClick={() => setInstalling(true)}>
            Add proxy
        </Button>
    );

    return (
        <AppLayout title="Proxy">
            <PageHeader
                icon="proxy"
                title="Proxy"
                description="Hostnames ending in .lan or .home stay on your home network, .internal ones on WireGuard; every other name is served to the internet."
                actions={proxies.length > 0 && add}
            />
            <SectionNav section="network" label="Network" />

            {proxies.length === 0 ? (
                <EmptyState icon="proxy" title="No proxy yet">
                    {add ? (
                        <>
                            <p className="mb-4">
                                A proxy takes the traffic for your domains and passes it to the services behind them.
                            </p>
                            {add}
                        </>
                    ) : (
                        <p>
                            A proxy needs a machine on WireGuard. Add a server and connect it on the{' '}
                            <Link href="/servers" className="underline">
                                Servers
                            </Link>{' '}
                            page first.
                        </p>
                    )}
                </EmptyState>
            ) : (
                <>
                    <section aria-label="Proxies" className="space-y-3">
                        {proxies.map((entry) => (
                            <ProxyCard key={entry.proxy.uuid} entry={entry} />
                        ))}
                    </section>
                    <section aria-labelledby="hosts-title" className="space-y-3">
                        <h2 id="hosts-title" className="text-base font-medium">
                            Hosts
                        </h2>
                        <HostList hosts={hosts} />
                    </section>
                </>
            )}

            <InstallDialog machines={machines} open={installing} onClose={() => setInstalling(false)} />
        </AppLayout>
    );
}

function DialogActions({ onClose, processing, label }: { onClose: () => void; processing: boolean; label: string }) {
    return (
        <div className="flex justify-end gap-2">
            <Button type="button" variant="ghost" onClick={onClose}>
                Cancel
            </Button>
            <Button disabled={processing}>{label}</Button>
        </div>
    );
}

function InstallDialog({ machines, open, onClose }: { machines: Machine[]; open: boolean; onClose: () => void }) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Add a proxy"
            description="Installs Traefik on that machine. It serves domains on ports 80 and 443, reaches services over WireGuard, and gets and renews certificates itself."
        >
            <Form
                action="/proxies"
                method="post"
                options={{ preserveScroll: true }}
                onSuccess={onClose}
                className="space-y-4"
            >
                {({ errors, processing }) => (
                    <>
                        <SelectField
                            label="Machine that routes the traffic"
                            name="server"
                            options={machines.map(({ uuid, name, host }) => ({
                                value: uuid,
                                label: `${name} (${host})`,
                            }))}
                            hint="Pick one with open ports, such as your VPS. Services on machines without open ports are reached through it."
                            error={errors.server}
                        />
                        <Field
                            label="Email for Let's Encrypt (optional)"
                            name="acme_email"
                            type="email"
                            error={errors.acme_email}
                        />
                        <details>
                            <summary className="tap cursor-pointer text-sm font-medium">What the machine needs</summary>
                            <p className="mt-2 text-xs text-fg-muted">
                                WireGuard connected. The rizzy-wg helper lets the hub&apos;s user bind ports 80 and up
                                and opens the proxy&apos;s ports in iptables; on a VPS, also allow TCP 80 and 443 in the
                                provider&apos;s firewall (Oracle: the subnet&apos;s security list).
                            </p>
                        </details>
                        <DialogActions
                            onClose={onClose}
                            processing={processing}
                            label={processing ? 'Installing…' : 'Install proxy'}
                        />
                    </>
                )}
            </Form>
        </Dialog>
    );
}

function ProxyCard({ entry: { proxy, server, publicAddress, routes } }: { entry: ProxyEntry }) {
    const [busy, setBusy] = useState(false);
    const [dialog, setDialog] = useState<'route' | 'lan' | null>(null);
    const close = () => setDialog(null);
    const inUse = routes.some(({ domain }) => !domain.managed);

    const push = () =>
        router.post(
            `/proxies/${proxy.uuid}/syncs`,
            {},
            { onStart: () => setBusy(true), onFinish: () => setBusy(false), preserveScroll: true },
        );
    const remove = async () => {
        const question = `Remove the proxy on ${server.name}? The names it serves stop answering at once. Its certificates stay on the server.`;
        if (await confirm(question, { action: 'Remove' })) {
            router.delete(`/proxies/${proxy.uuid}`, { preserveScroll: true });
        }
    };

    return (
        <section className="card space-y-3">
            <div className="flex flex-wrap items-center gap-x-4 gap-y-3">
                <div className="min-w-0 flex-1 basis-72 space-y-1">
                    <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
                        <h2 className="min-w-0 text-base font-medium">
                            <Link href={`/servers/${server.uuid}`} className="hover:underline">
                                {server.name}
                            </Link>
                        </h2>
                        <Status value={proxy.status} variant="badge" />
                    </div>
                    <p className="text-xs text-fg-muted">
                        {publicAddress ? (
                            <>
                                Internet names point at <span className="font-mono">{publicAddress}</span>
                            </>
                        ) : (
                            'Internet names have no address: set a public endpoint on the server'
                        )}
                        {proxy.lan_address && (
                            <>
                                {' '}
                                · LAN names at <span className="font-mono">{proxy.lan_address}</span>
                            </>
                        )}
                        {proxy.synced_at && (
                            <>
                                {' '}
                                · pushed <Time value={proxy.synced_at} />
                            </>
                        )}
                    </p>
                </div>
                <div className="flex flex-wrap items-center gap-2">
                    <Button type="button" variant="ghost" onClick={() => setDialog('route')}>
                        Add outside route
                    </Button>
                    <Button type="button" variant="ghost" disabled={busy} onClick={push}>
                        {busy ? 'Pushing…' : 'Push config'}
                    </Button>
                    <Menu label={`More for the proxy on ${server.name}`}>
                        {() => (
                            <>
                                <MenuItem icon="localDns" onSelect={() => setDialog('lan')}>
                                    {proxy.lan_address ? 'Change the LAN address' : 'Set the LAN address'}
                                </MenuItem>
                                <MenuSeparator />
                                <MenuItem
                                    icon="delete"
                                    danger
                                    disabled={inUse}
                                    hint={inUse ? 'Hosts still use it. Remove them first.' : undefined}
                                    onSelect={() => void remove()}
                                >
                                    Remove proxy
                                </MenuItem>
                            </>
                        )}
                    </Menu>
                </div>
            </div>
            {proxy.status_detail && <LogView label="Last error" text={proxy.status_detail} className="max-h-40" />}

            <OutsideRouteDialog proxy={proxy} server={server.name} open={dialog === 'route'} onClose={close} />
            <LanAddressDialog proxy={proxy} server={server.name} open={dialog === 'lan'} onClose={close} />
        </section>
    );
}

interface ProxyDialog {
    proxy: Proxy;
    server: string;
    open: boolean;
    onClose: () => void;
}

function LanAddressDialog({ proxy, server, open, onClose }: ProxyDialog) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title={`LAN address of ${server}`}
            description="Where .lan and .home names lead: this machine's own address on your home network."
        >
            <Form
                action={`/proxies/${proxy.uuid}`}
                method="put"
                options={{ preserveScroll: true }}
                onSuccess={onClose}
                className="space-y-4"
            >
                {({ errors, processing }) => (
                    <>
                        <Field
                            label="LAN address"
                            name="lan_address"
                            placeholder="192.168.1.5"
                            defaultValue={proxy.lan_address ?? ''}
                            error={errors.lan_address}
                        />
                        <DialogActions
                            onClose={onClose}
                            processing={processing}
                            label={processing ? 'Saving…' : 'Save address'}
                        />
                    </>
                )}
            </Form>
        </Dialog>
    );
}

function OutsideRouteDialog({ proxy, server, open, onClose }: ProxyDialog) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Add an outside route"
            description={`Serves something the hub didn't deploy, such as a router or a system service, through ${server}.`}
        >
            <OutsideRouteForm proxy={proxy} onClose={onClose} />
        </Dialog>
    );
}

/** Mounted with its dialog, so every opening starts empty. */
function OutsideRouteForm({ proxy, onClose }: { proxy: Proxy; onClose: () => void }) {
    const [protocol, setProtocol] = useState<Protocol>('http');
    const [hostname, setHostname] = useState('');
    const reach = reachFor(hostname);
    const raw = protocol !== 'http';

    return (
        <Form
            action={`/proxies/${proxy.uuid}/routes`}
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
                            spellCheck={false}
                            required
                            error={errors.hostname}
                        />
                        <p className="mt-1.5 text-xs text-fg-muted">
                            {reach ? `Reach: ${reachLabel[reach]}` : 'The ending decides who can reach it.'}
                        </p>
                    </div>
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
                            127.0.0.1 is this proxy&apos;s machine. An address needs its port (127.0.0.1:8443,
                            [fd00::5]:8443); a name without one gets 443 when the target speaks HTTPS, otherwise 80. A
                            web interface still on port 80 or 443 must move first (Mailcow: HTTP_BIND and
                            HTTPS_BIND=127.0.0.1, HTTP_PORT=8080, HTTPS_PORT=8443). Ports another program already holds,
                            such as a mail server&apos;s own 25 or 993, are refused: those keep working without the
                            proxy.
                        </p>
                    </details>
                    {errors.proxy && (
                        <p role="alert" className="error">
                            {errors.proxy}
                        </p>
                    )}
                    <DialogActions
                        onClose={onClose}
                        processing={processing}
                        label={processing ? 'Adding…' : 'Add route'}
                    />
                </>
            )}
        </Form>
    );
}
