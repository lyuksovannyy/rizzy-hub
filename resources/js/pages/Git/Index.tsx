import { Form, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import type { GitProvider } from '@/types';
import { confirm } from '@/lib/confirm';
import Pagination, { usePagination } from '@/components/ui/Pagination';

interface ProviderRow {
    provider: GitProvider;
    label: string;
    services: number;
}

interface KindOption {
    value: 'github' | 'forgejo';
    label: string;
}

export default function GitIndex({ providers, kinds }: { providers: ProviderRow[]; kinds: KindOption[] }) {
    const [kind, setKind] = useState<KindOption['value']>('github');
    const page = usePagination(providers, 'git-providers');

    return (
        <AppLayout title="Git">
            <PageHeader
                icon="git"
                title="Git"
                description="Accounts the hub deploys from. A push to a connected repository redeploys its service."
            />
            <div className="grid gap-6 xl:grid-cols-[2fr_1fr]">
                <div className="space-y-3">
                    {providers.length === 0 && (
                        <p className="text-sm text-fg-subtle">
                            No Git account connected yet. Connect one, then pick a repository when adding a service.
                        </p>
                    )}
                    {page.items.map(({ provider, label, services }) => (
                        <section key={provider.uuid} className="card flex flex-wrap items-center gap-3">
                            <h2 className="font-medium">{provider.name}</h2>
                            <span className="text-xs text-fg-subtle">
                                {label} · {provider.account} · {provider.base_url}
                            </span>
                            <span className="ml-auto text-xs text-fg-subtle">
                                {services} service{services === 1 ? '' : 's'}
                            </span>
                            <button
                                className="tap text-xs text-fg-subtle hover:text-danger"
                                onClick={() =>
                                    void confirm(`Disconnect ${provider.name}? The hub forgets the token.`).then(
                                        (yes) =>
                                            yes && router.delete(`/git/${provider.uuid}`, { preserveScroll: true }),
                                    )
                                }
                            >
                                Disconnect
                            </button>
                        </section>
                    ))}
                    <Pagination state={page} label="Git accounts" />
                </div>

                <Form action="/git" method="post" resetOnSuccess className="card space-y-3 self-start">
                    {({ errors, processing }) => (
                        <>
                            <h2 className="font-medium">Connect a Git account</h2>
                            <label className="block">
                                <span className="label">Provider</span>
                                <select
                                    name="kind"
                                    className="input"
                                    value={kind}
                                    onChange={(e) => setKind(e.target.value as KindOption['value'])}
                                >
                                    {kinds.map((k) => (
                                        <option key={k.value} value={k.value}>
                                            {k.label}
                                        </option>
                                    ))}
                                </select>
                                {errors.kind && <p className="error">{errors.kind}</p>}
                            </label>
                            <Field
                                label="Name"
                                name="name"
                                placeholder={kind === 'github' ? 'GitHub' : 'Home Forgejo'}
                                error={errors.name}
                            />
                            <Field
                                label={kind === 'github' ? 'Address (leave empty for github.com)' : 'Address'}
                                name="base_url"
                                placeholder={kind === 'github' ? 'https://github.com' : 'https://git.example.com'}
                                error={errors.base_url}
                            />
                            <Field
                                label="Access token"
                                name="token"
                                type="password"
                                autoComplete="off"
                                error={errors.token}
                            />
                            <p className="text-xs text-fg-subtle">
                                {kind === 'github' ? (
                                    <>
                                        Use a fine-grained token limited to the repositories you deploy, with{' '}
                                        <b>Contents: Read-only</b> (Metadata is added automatically).
                                    </>
                                ) : (
                                    <>
                                        Create it under Settings › Applications with <b>read:repository</b> and{' '}
                                        <b>read:user</b>.
                                    </>
                                )}{' '}
                                The token is stored encrypted and only ever reads.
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
