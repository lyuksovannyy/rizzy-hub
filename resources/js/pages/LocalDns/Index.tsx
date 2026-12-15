import { Form, Link } from '@inertiajs/react';

import Field from '@/components/Field';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import AppLayout from '@/layouts/AppLayout';
import Pagination, { usePagination } from '@/components/ui/Pagination';
import { Checkbox } from '@/components/ui/base/checkbox';

interface DnsServer {
    proxy: {
        uuid: string;
        lan_address: string | null;
        dns: boolean;
        dns_upstream: string;
    };
    server: { uuid: string; name: string; wg_address: string | null };
}

interface LocalName {
    hostname: string;
    address: string;
}

export default function LocalDnsIndex({ servers, names }: { servers: DnsServer[]; names: LocalName[] }) {
    const resolvers = servers
        .filter(({ proxy }) => proxy.dns)
        .flatMap(({ proxy, server }) => [proxy.lan_address, server.wg_address])
        .filter(Boolean);
    const namePage = usePagination(names, 'local-names');
    const serverPage = usePagination(servers, 'dns-servers');

    return (
        <AppLayout title="Local DNS">
            <PageHeader
                icon="localDns"
                title="Local DNS"
                description={
                    <>
                        The hub&apos;s own DNS server for .lan, .home and .internal names. Public records live under{' '}
                        <Link href="/domains" className="underline">
                            Domains
                        </Link>
                        .
                    </>
                }
            />
            <SectionNav section="network" label="Network" />

            <section className="card space-y-2 text-sm text-fg-muted">
                <p>
                    {resolvers.length > 0
                        ? `Point your router's DNS, or a single device's, at ${resolvers.join(' or ')}.`
                        : 'Turn a DNS server on below, then point your router or a device at it.'}{' '}
                    If that machine goes down, so does name lookup for whoever uses it, so run a second one on another
                    proxy and give the router both. Every DNS server answers every local name.
                </p>
                <p>
                    Trust the hub&apos;s authority once per device so local HTTPS names open without warnings:{' '}
                    <a href="/certificate-authority" className="text-accent-ink hover:underline">
                        download it
                    </a>
                    .
                </p>
            </section>

            {servers.length === 0 ? (
                <p className="text-sm text-fg-subtle">
                    A DNS server runs next to a reverse proxy.{' '}
                    <Link href="/proxies" className="underline">
                        Add a proxy
                    </Link>{' '}
                    first.
                </p>
            ) : (
                <>
                    {serverPage.items.map((entry) => (
                        <DnsServerForm key={entry.proxy.uuid} entry={entry} />
                    ))}
                    <Pagination state={serverPage} label="DNS servers" />
                </>
            )}

            <section className="card space-y-2">
                <h2 className="font-medium">Names it answers</h2>
                {names.length === 0 && <p className="text-sm text-fg-subtle">No local names yet.</p>}
                {namePage.items.map((name) => (
                    <div key={`${name.address}-${name.hostname}`} className="flex gap-3 font-mono text-sm">
                        <span>{name.hostname}</span>
                        <span className="text-fg-subtle">{name.address}</span>
                    </div>
                ))}
                <Pagination state={namePage} label="Local names" />
            </section>
        </AppLayout>
    );
}

function DnsServerForm({ entry: { proxy, server } }: { entry: DnsServer }) {
    return (
        <Form
            action={`/local-dns/${proxy.uuid}`}
            method="put"
            options={{ preserveScroll: true }}
            className="card space-y-3"
        >
            {({ errors, processing }) => (
                <>
                    <div className="flex items-center gap-3">
                        <h2 className="font-medium">{server.name}</h2>
                        <span className="font-mono text-xs text-fg-subtle">
                            {[proxy.lan_address, server.wg_address].filter(Boolean).join(' · ')}
                        </span>
                    </div>
                    <label className="flex items-center gap-2 text-sm">
                        <Checkbox name="dns" value="1" defaultChecked={proxy.dns} /> Run a DNS server here (CoreDNS)
                        that answers every local name and forwards the rest
                    </label>
                    <div className="grid gap-2 sm:grid-cols-[1fr_auto] sm:items-end">
                        <Field
                            label="Forward other names to"
                            name="dns_upstream"
                            defaultValue={proxy.dns_upstream}
                            error={errors.dns_upstream}
                        />
                        <button className="btn" disabled={processing}>
                            {processing ? 'Saving…' : 'Save'}
                        </button>
                    </div>
                    {!proxy.lan_address && (
                        <p className="text-xs text-fg-subtle">
                            Without a LAN address (set on the Proxy page) it only answers over WireGuard.
                        </p>
                    )}
                </>
            )}
        </Form>
    );
}
