import { Link } from '@inertiajs/react';
import { useState } from 'react';

import InstallDialog from '@/components/apps/InstallDialog';
import {
    appSignIn,
    categoryLabel,
    detailOf,
    homeOf,
    installBlocked,
    MachineName,
    registrationTitle,
    ruleLabel,
    signInOptions,
    signOnLabel,
    useFollowInstalls,
} from '@/components/apps/parts';
import AddOutpostsDialog, { outpostsBlocked } from '@/components/sso/AddOutpostsDialog';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import Icon, { BrandIcon } from '@/components/ui/Icon';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping, RowAction } from '@/components/ui/list/DataList';
import PageHeader from '@/components/ui/PageHeader';
import Status from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import type { AppCategory, AppInstall, CatalogApp, ProxyOption, Topology } from '@/types/apps';
import type { OutpostOverview } from '@/types/outposts';

const optionsOf = <K extends string>(labels: Record<K, string>) =>
    (Object.keys(labels) as K[]).map((value) => ({ value, label: labels[value] }));

/** Beyond this a card links to the app's page instead. */
const SHOWN_INSTALLS = 4;

const columns: Column<CatalogApp>[] = [
    {
        id: 'name',
        label: 'App',
        value: (app) => app.name,
        cell: (app) => (
            <span className="inline-flex items-center gap-2.5">
                <BrandIcon name={app.key} size={20} />
                {app.name}
            </span>
        ),
        visibility: 'required',
        searchable: (app) => `${app.name} ${app.summary}`,
        sortable: true,
    },
    {
        id: 'servers',
        label: 'Installed on',
        value: (app) => app.installs.map((install) => install.host.name),
        cell: (app) => <Installs app={app} />,
        filter: { kind: 'multi' },
        searchable: true,
        mobile: 'secondary',
    },
    {
        id: 'installed',
        label: 'Installed',
        value: (app) => app.installs.length > 0,
        filter: { kind: 'boolean' },
        visibility: 'optIn',
    },
    {
        id: 'rule',
        label: 'Placement',
        value: (app) => app.topology,
        filter: { kind: 'multi', options: optionsOf<Topology>(ruleLabel) },
        sortable: true,
    },
    {
        id: 'sso',
        label: 'Sign-in',
        value: (app) => appSignIn(app)?.value,
        cell: (app) => <SignOnState app={app} />,
        filter: { kind: 'multi', options: signInOptions },
        sortable: true,
    },
    {
        id: 'category',
        label: 'Category',
        value: (app) => app.category,
        filter: { kind: 'multi', options: optionsOf<AppCategory>(categoryLabel) },
        visibility: 'optIn',
    },
];

const groupings: ListGrouping<CatalogApp>[] = [
    {
        id: 'category',
        label: 'Category',
        key: (app) => app.category,
        groups: optionsOf<AppCategory>(categoryLabel).map(({ value, label }) => ({ key: value, label })),
    },
    {
        id: 'installed',
        label: 'Installed',
        key: (app) => (app.installs.length > 0 ? 'yes' : 'no'),
        groups: [
            { key: 'yes', label: 'Installed' },
            { key: 'no', label: 'Not installed' },
        ],
    },
    {
        id: 'rule',
        label: 'Placement',
        key: (app) => app.topology,
        groups: optionsOf<Topology>(ruleLabel).map(({ value, label }) => ({ key: value, label })),
    },
];

export default function AppsIndex({
    catalog,
    proxies,
    outposts,
    username,
}: {
    catalog: CatalogApp[];
    proxies: ProxyOption[];
    /** Null without an Authentik. */
    outposts: OutpostOverview | null;
    username: string;
}) {
    const [chosen, setChosen] = useState<string | null>(null);
    const [open, setOpen] = useState(false);
    const [addingOutposts, setAddingOutposts] = useState(false);
    const installing = catalog.find((app) => app.key === chosen);
    useFollowInstalls(
        catalog.flatMap((app) => app.installs),
        'catalog',
    );

    const install = (app: CatalogApp): RowAction =>
        app.sign_on === 'provider'
            ? // Its admin account is asked for there.
              { label: 'Set up', href: homeOf(app) }
            : {
                  label: 'Install',
                  reason: installBlocked(app),
                  onSelect: () => {
                      setChosen(app.key);
                      setOpen(true);
                  },
              };
    const actionsOf = (app: CatalogApp) => {
        if (app.installs.length === 0) return { primary: install(app) };
        const more = app.topology === 'per_server' && !installBlocked(app);
        const outpost = app.topology === 'core_with_outposts' && outposts !== null && outposts;

        return {
            primary: { label: 'Manage', href: homeOf(app) } as RowAction,
            menu: [
                more && { ...install(app), label: 'Install on more servers' },
                outpost && {
                    label: 'Add outpost',
                    reason: outpostsBlocked(outpost),
                    onSelect: () => setAddingOutposts(true),
                },
            ],
        };
    };

    return (
        <AppLayout title="Apps">
            <PageHeader
                icon="apps"
                title="Apps"
                description="What the hub can install for you, how many copies there can be, and where they run."
            />

            <DataList
                id="apps"
                label="Apps"
                noun={['app', 'apps']}
                rowId={(app) => app.key}
                columns={columns}
                groupings={groupings}
                initial={{ group: 'category' }}
                source={{ kind: 'client', rows: catalog }}
                views={['cards', 'table']}
                href={detailOf}
                actions={actionsOf}
                renderCard={(app) => <AppCard app={app} actions={actionsOf(app)} />}
                empty={<EmptyState icon="apps" title="No apps" />}
            />

            {installing && (
                <InstallDialog
                    key={installing.key}
                    app={installing}
                    proxies={proxies}
                    username={username}
                    open={open}
                    onClose={() => setOpen(false)}
                />
            )}
            {outposts && (
                <AddOutpostsDialog outposts={outposts} open={addingOutposts} onClose={() => setAddingOutposts(false)} />
            )}
        </AppLayout>
    );
}

function AppCard({ app, actions }: { app: CatalogApp; actions: { primary: RowAction; menu?: (RowAction | false)[] } }) {
    const buttons = [actions.primary, ...(actions.menu ?? [])].filter((action) => !!action);

    return (
        <article className="card flex h-full flex-col gap-4 text-sm">
            <div className="flex items-start gap-3">
                <BrandIcon name={app.key} size={28} className="mt-0.5 shrink-0" />
                <div className="min-w-0">
                    <h3 className="text-base font-medium">
                        <Link href={detailOf(app)} className="hover:underline">
                            {app.name}
                        </Link>
                    </h3>
                    <p className="text-xs text-fg-muted">{ruleLabel[app.topology]}</p>
                </div>
            </div>
            <p className="text-fg-muted">{app.summary}</p>
            <div className="mt-auto space-y-3 border-t border-line pt-3">
                <Installs app={app} />
                <div className="flex items-center gap-2 text-xs text-fg-muted">
                    <Icon name="sso" size={14} className="shrink-0" />
                    <SignOnState app={app} />
                </div>
            </div>
            <div className="flex flex-wrap gap-2">
                {buttons.map((action, index) => (
                    <Button
                        key={action.label}
                        type="button"
                        variant="ghost"
                        icon={index === 0 && action.onSelect ? 'add' : undefined}
                        reason={action.reason}
                        href={action.reason ? undefined : action.href}
                        onClick={action.onSelect}
                        aria-label={`${action.label}: ${app.name}`}
                    >
                        {action.label}
                    </Button>
                ))}
            </div>
        </article>
    );
}

/** The machines it runs on, each with its state and the way in. */
function Installs({ app }: { app: CatalogApp }) {
    if (app.installs.length === 0) return <span className="text-fg-muted">Not installed</span>;
    const hidden = app.installs.length - SHOWN_INSTALLS;
    // A broken copy must not be the one that is left out.
    const sorted = [...app.installs].sort((a, b) => Number(b.status === 'failed') - Number(a.status === 'failed'));

    return (
        <ul className="space-y-1.5">
            {sorted.slice(0, SHOWN_INSTALLS).map((install) => (
                <InstallLine key={install.uuid} install={install} />
            ))}
            {hidden > 0 && (
                <li>
                    <Link href={detailOf(app)} className="text-accent-ink hover:underline">
                        {hidden} more
                    </Link>
                </li>
            )}
        </ul>
    );
}

function InstallLine({ install }: { install: AppInstall }) {
    return (
        <li className="flex flex-wrap items-center gap-x-3 gap-y-0.5">
            <Link
                href={`/services/${install.uuid}`}
                title={install.name}
                className="relative min-w-0 font-medium hover:underline"
            >
                <MachineName machine={install.host} />
            </Link>
            <Status value={install.status} />
            {install.main && <span className="text-xs text-fg-muted">main</span>}
            {install.role === 'outpost' && <span className="text-xs text-fg-muted">outpost</span>}
            {!install.managed && <span className="text-xs text-fg-muted">detected by its image</span>}
            {install.open_registration && (
                <span className="inline-flex items-center gap-1 text-xs text-warning">
                    <Icon name="warning" size={14} className="shrink-0" />
                    {registrationTitle(install.open_registration)}
                </span>
            )}
        </li>
    );
}

/** How its copies are wired to Authentik, or what single sign-on could do for it once installed. */
function SignOnState({ app }: { app: CatalogApp }) {
    const signIn = appSignIn(app);

    return signIn ? <Status {...signIn} /> : <span className="text-fg-muted">{signOnLabel[app.sign_on]}</span>;
}
