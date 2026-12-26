import type { Host } from '@/components/network/hosts';
import SelectField from '@/components/ui/SelectField';
import type { Reach } from '@/lib/reach';

export interface ProxyChoice {
    uuid: string;
    /** The machine it runs on. */
    server: string;
    /** Where the internet reaches it. */
    address: string | null;
    lan_address: string | null;
}

/** Which proxy serves a name. For a `host` that exists already it says what moving it does. */
export default function ProxyField({
    proxies,
    value,
    onChange,
    reach,
    host,
    error,
}: {
    proxies: ProxyChoice[];
    value: string;
    onChange: (uuid: string) => void;
    /** Null until a name says it. */
    reach: Reach | null;
    host?: Host;
    error?: string;
}) {
    const chosen = proxies.find(({ uuid }) => uuid === value);

    return (
        <SelectField
            label="Proxy"
            name="proxy"
            value={value}
            onChange={(event) => onChange(event.target.value)}
            options={proxies.map((proxy) => {
                const address =
                    reach === 'lan'
                        ? (proxy.lan_address ?? 'no LAN address')
                        : reach === 'internal'
                          ? null
                          : proxy.address;
                return { value: proxy.uuid, label: address ? `${proxy.server} (${address})` : proxy.server };
            })}
            hint={
                reach === 'lan' && chosen && !chosen.lan_address
                    ? `${chosen.server} has no LAN address yet. Set it on the Proxies tab first.`
                    : host && chosen && chosen.uuid !== host.proxy && moveHint(host, chosen)
            }
            error={error}
        />
    );
}

function moveHint(host: Host, to: ProxyChoice): string {
    const moves = `${to.server} serves it before ${host.server.name} stops.`;
    if (host.scope !== 'public') return moves;
    if (!to.address) return `${to.server} has no public address, so the internet can’t reach it there.`;
    if (host.records.length > 0) return `${moves} Its DNS records follow.`;
    return `${moves} You keep its DNS records, so point them at ${to.address} right after.`;
}
