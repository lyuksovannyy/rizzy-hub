import { Form, Link, router } from '@inertiajs/react';

import Field from '@/components/Field';
import AppLayout from '@/layouts/AppLayout';
import type { DnsProvider, DnsZone } from '@/types';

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

export default function DomainsIndex({ providers, kinds }: { providers: ProviderZones[]; kinds: KindOption[] }) {
    return (
        <AppLayout title="Domains">
            <div className="grid gap-6 md:grid-cols-[2fr_1fr]">
                <div className="space-y-4">
                    {providers.length === 0 && <p className="text-sm text-zinc-500">No DNS provider connected yet.</p>}
                    {providers.map(({ provider, label, zones, error }) => (
                        <section key={provider.id} className="card space-y-3">
                            <div className="flex items-center gap-2">
                                <h2 className="font-medium">{provider.name}</h2>
                                <span className="text-xs text-zinc-500">{label}</span>
                                <button
                                    className="ml-auto text-xs text-zinc-500 hover:text-red-400"
                                    onClick={() =>
                                        window.confirm(
                                            `Disconnect ${provider.name}? Records stay at ${label}; the hub just forgets the token.`,
                                        ) && router.delete(`/domains/providers/${provider.id}`)
                                    }
                                >
                                    Disconnect
                                </button>
                            </div>
                            {error && <p className="error">{error}</p>}
                            {!error && zones.length === 0 && (
                                <p className="text-sm text-zinc-500">This token can&apos;t see any zones.</p>
                            )}
                            <div className="divide-y divide-zinc-800">
                                {zones.map((zone) => (
                                    <Link
                                        key={zone.id}
                                        href={`/domains/${provider.id}/zones/${zone.id}`}
                                        className="flex items-center gap-3 py-2 hover:text-emerald-300"
                                    >
                                        <span
                                            className={`h-2 w-2 rounded-full ${
                                                zone.status === 'active' ? 'bg-emerald-500' : 'bg-amber-500'
                                            }`}
                                        />
                                        <span className="font-medium">{zone.name}</span>
                                        <span className="ml-auto text-xs text-zinc-500">{zone.status}</span>
                                    </Link>
                                ))}
                            </div>
                        </section>
                    ))}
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
                            <p className="text-xs text-zinc-500">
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
