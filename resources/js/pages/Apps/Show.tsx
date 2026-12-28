import { router } from '@inertiajs/react';
import { useEffect, useState } from 'react';

import CodingAgents from '@/components/apps/CodingAgents';
import InstallDialog from '@/components/apps/InstallDialog';
import {
    installBlocked,
    MachineName,
    openBlocked,
    refusals,
    ruleLabel,
    SignIn,
    signInOf,
    signInOptions,
    signOnLabel,
    useFollowInstalls,
} from '@/components/apps/parts';
import UninstallAgentDialog from '@/components/apps/UninstallAgentDialog';
import UninstallGarageDialog from '@/components/apps/UninstallGarageDialog';
import OpenRegistrationNote from '@/components/apps/OpenRegistrationNote';
import Badge from '@/components/ui/Badge';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import EntityName from '@/components/ui/EntityName';
import { BrandIcon } from '@/components/ui/Icon';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import PageHeader, { PAGE_ICON_SIZE } from '@/components/ui/PageHeader';
import Status, { statusLabel } from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import type { AppInstall, CatalogApp, HarnessChoice, ProxyOption } from '@/types/apps';

const columns: Column<AppInstall>[] = [
    {
        id: 'name',
        label: 'Name',
        value: (install) => install.name,
        cell: (install) => (
            <span className="inline-flex flex-wrap items-center gap-2">
                <EntityName name={install.name} look={install} fallback="services" />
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
        // All that the cell says, so the column has room for it on one line.
        value: ({ host }) => (host.local ? `${host.name} (this machine)` : host.name),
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
            options: ['running', 'updating', 'deploying', 'stopped', 'failed'].map((value) => ({
                value,
                label: statusLabel(value),
            })),
        },
        mobile: 'secondary',
    },
    {
        id: 'address',
        label: 'Address',
        value: (install) => install.url,
        searchable: true,
        mono: true,
    },
    {
        id: 'link',
        label: 'Link',
        value: (install) => install.link,
        cell: (install) => <span className="line-clamp-2">{install.link}</span>,
        searchable: true,
    },
    {
        id: 'sign_in',
        label: 'Sign-in',
        value: (install) => install.sign_in && signInOf(install.sign_in),
        cell: (install) => <SignIn signIn={install.sign_in} />,
        filter: { kind: 'multi', options: signInOptions },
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

/** A link that failed says why at length: two lines stay in view, the row opens to all of it. */
const isLong = ({ link }: AppInstall) => (link?.length ?? 0) > 80;
const failedLink = columns.map((column) =>
    column.id === 'link' ? { ...column, mobile: 'secondary' as const } : column,
);

/** An S3 server is no service: nothing to sign in to, and no project. */
const notForStorage = ['link', 'sign_in', 'project'];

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
    harnesses,
    proxies,
    username,
}: {
    app: CatalogApp;
    /** The coding agents of T3 Code; null for every other app. */
    harnesses: HarnessChoice[] | null;
    proxies: ProxyOption[];
    username: string;
}) {
    const [uninstalling, setUninstalling] = useState<AppInstall | null>(null);
    useFollowInstalls(app.installs, 'app');
    const blocked = installBlocked(app);
    // Its copies are linked, and only the main one opens, through a pairing link the hub makes.
    const linked = harnesses !== null;
    const explained = linked && app.installs.some(isLong);
    const refused = app.topology === 'per_server' ? refusals(app) : [];
    const mixed = app.installs.some((install) => !install.managed);
    const offered = app.installs.length === 0 || (app.topology === 'per_server' && !blocked);
    const storage = app.sign_on === 'none';
    // A page that offers to install the app links here with `?install=1`.
    const [installing, setInstalling] = useState(
        () => offered && new URLSearchParams(window.location.search).has('install'),
    );
    // Asked for once: a reload or a step back shows the page.
    useEffect(() => {
        const url = new URL(window.location.href);
        if (!url.searchParams.has('install')) return;
        url.searchParams.delete('install');
        window.history.replaceState(window.history.state, '', url);
    }, []);
    const facts: [string, string][] = [
        ['Where it can run', app.blocked ? `${ruleLabel[app.topology]}. ${app.blocked}` : ruleLabel[app.topology]],
        ...(storage ? [] : [['Single sign-on', signOnLabel[app.sign_on]] as [string, string]]),
        [storage ? 'Sign-in' : 'First sign-in', app.first_login],
    ];

    const openMain = (install: AppInstall) => ({
        label: 'Open',
        reason: openBlocked(install),
        onSelect: () => router.post(`/ai/servers/${install.host.server}/sign-in`),
    });

    const openUrl = (install: AppInstall) =>
        install.url
            ? {
                  label: 'Open',
                  href: install.url,
                  external: true,
                  reason: ['stopped', 'failed', 'new'].includes(install.status) ? "It isn't running." : null,
              }
            : null;

    return (
        <AppLayout title={app.name} crumbs={[{ label: app.name }]}>
            <PageHeader
                status={<BrandIcon name={app.key} size={PAGE_ICON_SIZE} />}
                title={app.name}
                description={app.summary}
                actions={
                    <>
                        {linked && app.installs.length > 1 && (
                            <Button
                                type="button"
                                variant="ghost"
                                onClick={() => router.post('/ai/pairings', {}, { preserveScroll: true })}
                            >
                                Link copies now
                            </Button>
                        )}
                        {offered && (
                            <Button id="install-app" type="button" icon="add" onClick={() => setInstalling(true)}>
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
                columns={
                    explained
                        ? failedLink
                        : columns.filter(({ id }) => !(storage ? notForStorage : linked ? [] : ['link']).includes(id))
                }
                expand={
                    explained
                        ? (install) => (
                              <p className="max-w-prose text-sm wrap-anywhere text-fg-muted">
                                  {install.link ?? 'Not linked yet.'}
                              </p>
                          )
                        : undefined
                }
                groupings={groupings}
                initial={{ group: mixed ? 'origin' : null }}
                source={{ kind: 'client', rows: app.installs }}
                href={(install) => install.page}
                actions={(install) => ({
                    primary: linked ? (install.main ? openMain(install) : null) : storage ? null : openUrl(install),
                    menu: [
                        app.sign_on !== 'provider' &&
                            install.sign_in !== null && {
                                label: 'Open Single sign-on',
                                icon: 'sso',
                                hint: install.sign_in?.problem ?? undefined,
                                href: '/sso',
                            },
                        storage
                            ? { label: 'Open S3 storage', icon: 's3', href: install.page }
                            : { label: 'Open the service', icon: 'services', href: install.page },
                        install.main === false && {
                            label: 'Make main',
                            icon: 'ai',
                            hint: 'The one you open; it links to the others',
                            onSelect: () =>
                                router.put(`/ai/servers/${install.host.server}/main`, {}, { preserveScroll: true }),
                        },
                        (install.main !== null || storage) && {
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
                        {blocked ??
                            (storage
                                ? 'Install it on a server, and the hub keeps backups there.'
                                : 'Install it on a server, and it runs there as a service like any other.')}
                    </EmptyState>
                }
            />

            {harnesses && app.installs.length > 0 && <CodingAgents harnesses={harnesses} />}

            <section className="card space-y-4 text-sm">
                <h2 className="sr-only">About {app.name}</h2>
                <dl className="grid gap-x-6 gap-y-3 sm:grid-cols-[auto_minmax(0,1fr)]">
                    {facts.map(([label, value]) => (
                        <div key={label} className="contents">
                            <dt className="text-fg-muted max-sm:-mb-2">{label}</dt>
                            <dd className="min-w-0 max-w-prose wrap-anywhere">{value}</dd>
                        </div>
                    ))}
                    {refused.length > 0 && (
                        <div className="contents">
                            <dt className="text-fg-muted max-sm:-mb-2">Can&apos;t go on</dt>
                            <dd className="min-w-0 max-w-prose wrap-anywhere">
                                <ul className="space-y-1">
                                    {refused.map((reason) => (
                                        <li key={reason}>{reason}</li>
                                    ))}
                                </ul>
                            </dd>
                        </div>
                    )}
                </dl>
                {linked && (
                    <details className="border-t border-line pt-4">
                        <summary className="tap cursor-pointer font-medium">How the copies work together</summary>
                        <div className="mt-2 max-w-prose space-y-2 text-fg-muted">
                            <p>
                                You open only the main copy, and pick there which server an agent works on. Open signs
                                this browser in with a one-time link. The other copies listen on WireGuard alone. To
                                open the main one from a device outside WireGuard, give its service a public or LAN
                                domain.
                            </p>
                            <p>
                                Each copy is linked to the main one as soon as it starts, and the links are checked
                                every hour. A server that joins the WireGuard network later gets a copy by itself.
                            </p>
                            <p>Every copy needs your own Claude or ChatGPT sign-in. The hub never sees those tokens.</p>
                        </div>
                    </details>
                )}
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
                    uninstalling && !storage
                        ? {
                              server: uninstalling.host.server ?? '',
                              name: uninstalling.host.name,
                              main: uninstalling.main === true,
                              others: app.installs.length - 1,
                              stored: uninstalling.stored ?? { count: 0, on: [] },
                          }
                        : null
                }
                onClose={() => setUninstalling(null)}
            />
            <UninstallGarageDialog target={storage ? uninstalling : null} onClose={() => setUninstalling(null)} />
        </AppLayout>
    );
}
