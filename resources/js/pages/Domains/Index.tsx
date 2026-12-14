import { Form, Link, router } from '@inertiajs/react';

import Field from '@/components/Field';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import AppLayout from '@/layouts/AppLayout';
import type { DnsProvider, DnsZone } from '@/types';
import { confirm } from '@/lib/confirm';
import Time from '@/components/ui/Time';
import Pagination, { usePagination } from '@/components/ui/Pagination';

interface ProviderZones {
    provider: DnsProvider;
    label: string;
    zones: DnsZone[];
    error: string | null;
}

interface KindOption {
    value: string;
    label: string;
    supported: boolean;
}

interface WildcardCertificate {
    id: number;
    name: string;
    expires_at: string | null;
    error: string | null;
}

export default function DomainsIndex({
    providers,
    kinds,
    certificates,
}: {
    providers: ProviderZones[];
    kinds: KindOption[];
    certificates: WildcardCertificate[];
}) {
    const providerPage = usePagination(providers, 'dns-providers');
    const certificatePage = usePagination(certificates, 'certificates');
    return (
        <AppLayout title="Domains">
            <PageHeader
                icon="domains"
                title="Domains"
                description="Public DNS zones at your providers, and the certificates the proxies hold for them."
            />
            <SectionNav section="network" label="Network" />
            <div className="grid gap-6 xl:grid-cols-[2fr_1fr]">
                <div className="space-y-4">
                    {providers.length === 0 && <p className="text-sm text-fg-subtle">No DNS provider connected yet.</p>}
                    {providerPage.items.map(({ provider, label, zones, error }) => (
                        <section key={provider.uuid} className="card space-y-3">
                            <div className="flex items-center gap-2">
                                <h2 className="font-medium">{provider.name}</h2>
                                <span className="text-xs text-fg-subtle">{label}</span>
                                <button
                                    className="tap ml-auto text-xs text-fg-subtle hover:text-danger"
                                    onClick={() =>
                                        void confirm(
                                            `Disconnect ${provider.name}? Records stay at ${label}; the hub just forgets the token.`,
                                        ).then((yes) => yes && router.delete(`/domains/providers/${provider.uuid}`))
                                    }
                                >
                                    Disconnect
                                </button>
                            </div>
                            {error && <p className="error">{error}</p>}
                            {!error && zones.length === 0 && (
                                <p className="text-sm text-fg-subtle">This token can&apos;t see any zones.</p>
                            )}
                            <div className="divide-y divide-line">
                                {zones.map((zone) => (
                                    <Link
                                        key={zone.id}
                                        href={`/domains/${provider.uuid}/zones/${zone.id}`}
                                        className="flex items-center gap-3 py-2 hover:text-accent-ink"
                                    >
                                        <span
                                            className={`h-2 w-2 rounded-full ${
                                                zone.status === 'active' ? 'bg-success' : 'bg-warning'
                                            }`}
                                        />
                                        <span className="font-medium">{zone.name}</span>
                                        <span className="ml-auto text-xs text-fg-subtle">{zone.status}</span>
                                    </Link>
                                ))}
                            </div>
                        </section>
                    ))}
                    <Pagination state={providerPage} label="DNS providers" />

                    <section className="card space-y-3">
                        <h2 className="font-medium">Certificates</h2>
                        <p className="text-sm text-fg-muted">
                            Names in a connected account get a wildcard from Let&apos;s Encrypt, issued by the hub so
                            the token never leaves it: web.example.com is covered by *.example.com, a.sub.example.com by
                            *.sub.example.com. They renew a month before expiry.
                        </p>
                        {certificates.length === 0 && <p className="text-sm text-fg-subtle">No wildcards yet.</p>}
                        {certificatePage.items.map((certificate) => (
                            <div key={certificate.id} className="flex flex-wrap items-center gap-3 text-sm">
                                <span className="font-mono">{certificate.name}</span>
                                <span className="text-xs text-fg-subtle">
                                    {certificate.expires_at ? (
                                        <>
                                            expires <Time value={certificate.expires_at} />
                                        </>
                                    ) : (
                                        'not issued yet'
                                    )}
                                </span>
                                {certificate.error && <span className="error">{certificate.error}</span>}
                            </div>
                        ))}
                        <Pagination state={certificatePage} label="Certificates" />
                        <p className="border-t border-line pt-3 text-sm text-fg-muted">
                            LAN and WireGuard-only names (.lan, .home, .internal) are signed by the hub&apos;s own
                            authority. Install it once on each device and they open without warnings; it can&apos;t sign
                            any other name.{' '}
                            <a href="/certificate-authority" className="text-accent-ink hover:underline">
                                Download the authority
                            </a>
                        </p>
                    </section>
                </div>

                <Form action="/domains/providers" method="post" resetOnSuccess className="card space-y-3 self-start">
                    {({ errors, processing }) => (
                        <>
                            <h2 className="font-medium">Connect a DNS provider</h2>
                            <label className="block">
                                <span className="label">Provider</span>
                                <select name="kind" className="input" defaultValue="cloudflare">
                                    {kinds.map((kind) => (
                                        <option key={kind.value} value={kind.value} disabled={!kind.supported}>
                                            {kind.label}
                                            {kind.supported ? '' : ' (later)'}
                                        </option>
                                    ))}
                                </select>
                                {errors.kind && <p className="error">{errors.kind}</p>}
                            </label>
                            <Field label="Name" name="name" placeholder="Personal" error={errors.name} />
                            <Field
                                label="API token"
                                name="token"
                                type="password"
                                autoComplete="off"
                                error={errors.token}
                            />
                            <p className="text-xs text-fg-subtle">
                                Create a Cloudflare API token with only <b>Zone › Zone › Read</b> and{' '}
                                <b>Zone › DNS › Edit</b>, limited to the zones you want here. Never use the Global API
                                Key. The token is stored encrypted.
                            </p>
                            <button className="btn w-full" disabled={processing}>
                                {processing ? 'Checking…' : 'Connect'}
                            </button>
                        </>
                    )}
                </Form>
            </div>
        </AppLayout>
    );
}
