import { Form, Link } from '@inertiajs/react';
import type { CSSProperties } from 'react';
import { useState } from 'react';

import Field from '@/components/Field';
import StatusDot, { ServerStatus, statusLabel } from '@/components/StatusDot';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import Icon, { BrandIcon } from '@/components/ui/Icon';
import PageHeader, { PAGE_ICON_SIZE } from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import Pagination, { usePagination } from '@/components/ui/Pagination';

interface CatalogApp {
    key: string;
    name: string;
    summary: string;
    first_login: string;
}

interface Install {
    uuid: string;
    name: string;
    status: string;
    project: string;
    url: string | null;
}

interface Host {
    key: string;
    name: string;
    status: string | null;
    reason: string | null;
    installs: Install[];
}

interface ProxyOption {
    uuid: string;
    server: string;
}

export default function AppShow({ app, hosts, proxies }: { app: CatalogApp; hosts: Host[]; proxies: ProxyOption[] }) {
    const [installOn, setInstallOn] = useState<Host | null>(null);
    const installed = hosts.filter((host) => host.installs.length > 0).length;
    const page = usePagination(hosts, 'app-hosts');

    return (
        <AppLayout title={app.name}>
            <PageHeader
                status={<BrandIcon name={app.key} size={PAGE_ICON_SIZE} />}
                title={app.name}
                description={app.summary}
            />

            <p className="text-sm text-fg-muted">
                {installed === 0
                    ? `${app.name} isn't installed anywhere yet.`
                    : `Installed on ${installed} of ${hosts.length} ${hosts.length === 1 ? 'machine' : 'machines'}.`}
            </p>

            <ul className="card divide-y divide-line p-0">
                {page.items.map((host, index) => (
                    <li
                        key={host.key}
                        className="space-y-2 px-5 py-4"
                        style={{ animationDelay: `${Math.min(index, 8) * 30}ms` } as CSSProperties}
                    >
                        <div className="flex flex-wrap items-center gap-2">
                            <Icon name={host.key === 'local' ? 'system' : 'servers'} className="text-fg-muted" />
                            <span className="min-w-0 font-medium break-words">{host.name}</span>
                            {host.status && <ServerStatus status={host.status} />}
                            {host.installs.length === 0 && !host.reason && (
                                <Button
                                    variant="ghost"
                                    icon="add"
                                    className="ml-auto"
                                    onClick={() => setInstallOn(host)}
                                >
                                    Install here
                                </Button>
                            )}
                        </div>

                        {host.installs.length === 0 ? (
                            <p className="text-sm text-fg-muted">
                                {host.reason ??
                                    `${app.name} is not installed on ${host.key === 'local' ? 'this machine' : host.name}.`}
                            </p>
                        ) : (
                            host.installs.map((install) => (
                                <div key={install.uuid} className="flex flex-wrap items-center gap-x-3 gap-y-1 pl-6">
                                    <StatusDot status={install.status} />
                                    <Link
                                        href={`/services/${install.uuid}`}
                                        className="min-w-0 font-medium break-words hover:text-accent-ink"
                                    >
                                        {install.name}
                                    </Link>
                                    <span className="text-xs text-fg-subtle">
                                        {statusLabel(install.status)} · in {install.project}
                                    </span>
                                    {install.url && (
                                        <a
                                            href={install.url}
                                            target="_blank"
                                            rel="noreferrer"
                                            className="tap ml-auto inline-flex items-center gap-1 text-sm text-accent-ink hover:underline"
                                        >
                                            Open
                                            <Icon name="link" size={14} />
                                        </a>
                                    )}
                                </div>
                            ))
                        )}
                    </li>
                ))}
            </ul>
            <Pagination state={page} label="Machines" />

            <InstallDialog app={app} host={installOn} proxies={proxies} onClose={() => setInstallOn(null)} />
        </AppLayout>
    );
}

function InstallDialog({
    app,
    host,
    proxies,
    onClose,
}: {
    app: CatalogApp;
    host: Host | null;
    proxies: ProxyOption[];
    onClose: () => void;
}) {
    return (
        <Dialog open={host !== null} onClose={onClose} title={`Install ${app.name} on ${host?.name ?? ''}`}>
            {host && (
                <Form action={`/apps/${app.key}/installs`} method="post" className="space-y-3">
                    {({ errors, processing }) => (
                        <>
                            <input type="hidden" name="server" value={host.key} />
                            {errors.server && <p className="error">{errors.server}</p>}
                            {proxies.length > 0 && (
                                <div className="grid gap-3 sm:grid-cols-[3fr_2fr]">
                                    <Field
                                        label="Domain (optional)"
                                        name="hostname"
                                        placeholder={`${app.key}.example.com`}
                                        error={errors.hostname}
                                    />
                                    <label className="block">
                                        <span className="label">Proxy</span>
                                        <select name="proxy" className="input">
                                            {proxies.map((proxy) => (
                                                <option key={proxy.uuid} value={proxy.uuid}>
                                                    {proxy.server}
                                                </option>
                                            ))}
                                        </select>
                                        {errors.proxy && <p className="error">{errors.proxy}</p>}
                                    </label>
                                </div>
                            )}
                            <p className="text-sm text-fg-muted">
                                Pinned images and fresh secrets; its database is backed up with the rest.{' '}
                                {app.first_login}
                            </p>
                            <div className="flex justify-end gap-2 pt-1">
                                <Button type="button" variant="ghost" onClick={onClose}>
                                    Cancel
                                </Button>
                                <Button data-autofocus disabled={processing}>
                                    Install
                                </Button>
                            </div>
                        </>
                    )}
                </Form>
            )}
        </Dialog>
    );
}
