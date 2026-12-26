import { useState } from 'react';

import InstallDialog from '@/components/apps/InstallDialog';
import {
    installBlocked,
    MachineName,
    ruleLabel,
    SignIn,
    signInOf,
    signInOptions,
    signOnLabel,
    useFollowInstalls,
} from '@/components/apps/parts';
import UninstallAgentDialog from '@/components/apps/UninstallAgentDialog';
import OpenRegistrationNote from '@/components/apps/OpenRegistrationNote';
import Badge from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import { BrandIcon } from '@/components/ui/Icon';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import PageHeader, { PAGE_ICON_SIZE } from '@/components/ui/PageHeader';
import Status, { statusLabel } from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import type { AppInstall, CatalogApp, ProxyOption } from '@/types/apps';

const columns: Column<AppInstall>[] = [
    {
        id: 'name',
        label: 'Service',
        value: (install) => install.name,
        cell: (install) => (
            <span className="inline-flex flex-wrap items-center gap-2">
                {install.name}
                {install.main && <Badge tone="accent">Main</Badge>}
            </span>
        ),
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'server',
        label: 'Server',
        value: (install) => install.host.name,
        cell: (install) => <MachineName machine={install.host} />,
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
        mobile: 'secondary',
    },
    {
        id: 'status',
        label: 'Status',
        value: (install) => install.status,
        cell: (install) => (
            <span className="block space-y-0.5">
                <Status value={install.status} />
                {install.failure && (
                    <span className="line-clamp-2 max-w-80 text-xs wrap-anywhere text-danger" title={install.failure}>
                        {install.failure}
                    </span>
                )}
            </span>
        ),
        filter: {
            kind: 'multi',
            options: ['running', 'deploying', 'stopped', 'failed'].map((value) => ({
                value,
                label: statusLabel(value),
            })),
        },
        mobile: 'secondary',
    },
    {
        id: 'sign_in',
        label: 'Sign-in',
        value: (install) => signInOf(install.sign_in),
        cell: (install) => <SignIn signIn={install.sign_in} />,
        filter: { kind: 'multi', options: signInOptions },
    },
    {
        id: 'address',
        label: 'Address',
        value: (install) => install.url,
        searchable: true,
        mono: true,
    },
    {
        id: 'project',
        label: 'Project',
        value: (install) => install.project,
        filter: { kind: 'multi' },
        visibility: 'optIn',
    },
    {
        id: 'installed',
        label: 'Installed',
        value: (install) => install.created_at,
        filter: { kind: 'date' },
        sortable: true,
        visibility: 'optIn',
        nowrap: true,
    },
];

const groupings: ListGrouping<AppInstall>[] = [
    {
        id: 'origin',
        label: 'Installed by',
        key: (install) => (install.managed ? 'hub' : 'detected'),
        groups: [
            { key: 'hub', label: 'Installed by the hub' },
            { key: 'detected', label: 'Detected by their image' },
        ],
    },
];

/** One app of the catalog: the copies there are, and installing it. */
export default function AppShow({
    app,
    proxies,
    username,
}: {
    app: CatalogApp;
    proxies: ProxyOption[];
    username: string;
}) {
    const [installing, setInstalling] = useState(false);
    const [uninstalling, setUninstalling] = useState<AppInstall | null>(null);
    useFollowInstalls(app.installs, 'app');
    const blocked = installBlocked(app);
    const mixed = app.installs.some((install) => !install.managed);
    const offered = app.installs.length === 0 || (app.topology === 'per_server' && !blocked);
    const facts: [string, string][] = [
        ['Placement', app.blocked ? `${ruleLabel[app.topology]}. ${app.blocked}` : ruleLabel[app.topology]],
        ['Single sign-on', signOnLabel[app.sign_on]],
        ['First sign-in', app.first_login],
    ];

    return (
        <AppLayout title={app.name} crumbs={[{ label: app.name }]}>
            <PageHeader
                status={<BrandIcon name={app.key} size={PAGE_ICON_SIZE} />}
                title={app.name}
                description={app.summary}
                actions={
                    <>
                        {app.page && (
                            <Button variant="ghost" href={app.page}>
                                Manage on the AI page
                            </Button>
                        )}
                        {offered && (
                            <Button type="button" icon="add" onClick={() => setInstalling(true)}>
                                {app.installs.length > 0 ? 'Install on more servers' : `Install ${app.name}`}
                            </Button>
                        )}
                    </>
                }
            />

            {app.installs.map((install) => (
                <OpenRegistrationNote key={install.uuid} install={install} />
            ))}

            <DataList
                id="app-installs"
                label="Installed copies"
                noun={['copy', 'copies']}
                rowId={(install) => install.uuid}
                // T3 Code opens only through a link its own page makes.
                columns={app.page ? columns.filter((column) => column.id !== 'address') : columns}
                groupings={groupings}
                initial={{ group: mixed ? 'origin' : null }}
                source={{ kind: 'client', rows: app.installs }}
                href={(install) => `/services/${install.uuid}`}
                actions={(install) => ({
                    primary: install.url
                        ? {
                              label: 'Open',
                              href: install.url,
                              external: true,
                              reason: ['stopped', 'failed', 'new'].includes(install.status)
                                  ? "It isn't running."
                                  : null,
                          }
                        : null,
                    menu: [
                        app.sign_on !== 'provider' && {
                            label: 'Open single sign-on',
                            icon: 'sso',
                            hint: install.sign_in.problem ?? undefined,
                            href: '/sso',
                        },
                        { label: 'Open the service', icon: 'services', href: `/services/${install.uuid}` },
                        install.main !== null && {
                            label: 'Uninstall',
                            icon: 'delete',
                            danger: true,
                            reason: install.host.server ? null : 'Its server is no longer in the hub.',
                            onSelect: () => setUninstalling(install),
                        },
                    ],
                })}
                empty={
                    <EmptyState icon="apps" title={`${app.name} isn't installed`}>
                        {blocked ?? 'Install it on a server, and it runs there as a service like any other.'}
                    </EmptyState>
                }
            />

            <section className="card">
                <h2 className="sr-only">About {app.name}</h2>
                <dl className="grid gap-x-6 gap-y-3 text-sm sm:grid-cols-[auto_minmax(0,1fr)]">
                    {facts.map(([label, value]) => (
                        <div key={label} className="contents">
                            <dt className="text-fg-muted max-sm:-mb-2">{label}</dt>
                            <dd className="min-w-0 max-w-prose wrap-anywhere">{value}</dd>
                        </div>
                    ))}
                </dl>
            </section>

            <InstallDialog
                app={app}
                proxies={proxies}
                username={username}
                open={installing}
                onClose={() => setInstalling(false)}
            />
            <UninstallAgentDialog
                target={
                    uninstalling && {
                        server: uninstalling.host.server ?? '',
                        name: uninstalling.host.name,
                        main: uninstalling.main === true,
                        others: app.installs.length - 1,
                    }
                }
                onClose={() => setUninstalling(null)}
            />
        </AppLayout>
    );
}
