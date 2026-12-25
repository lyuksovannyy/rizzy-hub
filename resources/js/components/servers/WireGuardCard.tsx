import { Form } from '@inertiajs/react';

import Field from '@/components/Field';
import Button from '@/components/ui/Button';
import CopyBlock from '@/components/ui/CopyBlock';
import Reason from '@/components/ui/Reason';
import type { Server } from '@/types';
import type { Gateway } from '@/types/inventories';

/** The server's place in the hub's network: connecting it, and making it the gateway. */
export default function WireGuardCard({
    title,
    server,
    gateway,
    bootstrap,
    bootstrapScript,
    primary,
    busy,
    connecting,
    onConnect,
}: {
    title: string;
    server: Server;
    gateway: Gateway | null;
    bootstrap: string;
    bootstrapScript: string;
    /** Whether connecting is the next thing to do on the page. */
    primary: boolean;
    busy: boolean;
    connecting: boolean;
    onConnect: () => void;
}) {
    const noGateway = gateway ? null : 'Choose a gateway below first.';

    return (
        <section className="card space-y-3">
            <div className="flex flex-wrap items-center gap-3">
                <h2 className="text-base font-medium">{title}</h2>
                <Button
                    type="button"
                    variant={primary ? 'primary' : 'ghost'}
                    className="ml-auto"
                    disabled={busy}
                    reason={noGateway}
                    onClick={onConnect}
                >
                    {connecting ? 'Connecting…' : 'Connect WireGuard'}
                </Button>
            </div>
            <Reason>{noGateway}</Reason>
            <p className="max-w-prose text-sm text-fg-muted">
                {server.wg_address ? (
                    <>
                        This server&apos;s permanent address is <code className="text-fg">{server.wg_address}</code>.
                        Point apps at it, never at the real address.
                    </>
                ) : (
                    'Connecting gives this server a permanent address. Point apps at that, never at the real address.'
                )}{' '}
                {gateway &&
                    (server.wg_gateway
                        ? `This is the gateway: every other server dials ${gateway.endpoint}.`
                        : `It dials the gateway, ${gateway.name}.`)}{' '}
                {server.wg_address && 'Connecting again is safe.'}
            </p>
            <details className="text-sm">
                <summary className="flex cursor-pointer items-center">If it asks for root</summary>
                <div className="mt-3 space-y-3 text-fg-muted">
                    <p className="max-w-prose">
                        WireGuard needs root once. Connect installs it by itself if <code>{server.username}</code> has
                        passwordless sudo. Otherwise run this on the server, then connect again:
                    </p>
                    <CopyBlock text={bootstrap} />
                    <p className="max-w-prose">
                        It installs wireguard-tools, a helper at <code>/usr/local/sbin/rizzy-wg</code>, and a sudoers
                        rule that lets {server.username} run that helper and nothing else as root. The helper only
                        writes <code>/etc/wireguard/rizzy.conf</code>, restarts that one interface, and refuses any
                        config line that could run a command. On the gateway it also turns on IP forwarding and adds two
                        iptables rules: for its UDP port, and for traffic between servers.
                    </p>
                    <pre
                        tabIndex={0}
                        aria-label="The script that runs as root"
                        className="max-h-96 overflow-auto rounded-lg border border-line bg-code p-3 font-mono text-xs text-fg"
                    >
                        {bootstrapScript}
                    </pre>
                </div>
            </details>
            <Form
                action={`/servers/${server.uuid}/gateway`}
                method="put"
                options={{ preserveScroll: true }}
                className="space-y-3 border-t border-line pt-3"
            >
                {({ errors, processing }) => (
                    <>
                        <div className="flex flex-wrap items-end gap-3">
                            <div className="min-w-0 flex-1 basis-64">
                                <Field
                                    label="Public endpoint (optional)"
                                    name="endpoint"
                                    defaultValue={server.wg_endpoint ?? ''}
                                    placeholder={`${server.host}:51820`}
                                    error={errors.endpoint}
                                />
                            </div>
                            <Button variant="ghost" disabled={processing}>
                                {processing ? 'Saving…' : server.wg_gateway ? 'Save endpoint' : 'Make this the gateway'}
                            </Button>
                        </div>
                        <p className="max-w-prose text-xs text-fg-muted">
                            The gateway is the one machine the others can dial: a VPS, or a home server behind a
                            forwarded port. Open UDP 51820 to it, in the provider&apos;s firewall too. After changing
                            it, use Sync network on the Servers page.
                        </p>
                    </>
                )}
            </Form>
        </section>
    );
}
