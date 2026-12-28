import { Form, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import DialogActions from '@/components/network/DialogActions';
import { hostsWhere } from '@/components/network/domains';
import { useDeferred } from '@/components/network/useDeferred';
import { usePending } from '@/components/network/usePending';
import MachineName from '@/components/servers/MachineName';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import LogView from '@/components/ui/LogView';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import SelectField from '@/components/ui/SelectField';
import Status, { statusLabel } from '@/components/ui/Status';
import Time from '@/components/ui/Time';
import AppLayout from '@/layouts/AppLayout';
import { download } from '@/lib/unsavedText';
import type { DnsZone } from '@/types';
import type { Machine } from '@/types/inventories';

interface Account {
    uuid: string;
    name: string;
    /** Where it is, e.g. Cloudflare. */
    label: string;
}

/** What one account's token can see, or why it couldn't be asked. */
interface AccountZones {
    account: string;
    zones: (DnsZone & { managed_records: number })[];
    error: string | null;
}

interface Zone extends DnsZone {
    managed_records: number;
    account: Account;
}

interface KindOption {
    value: string;
    label: string;
    supported: boolean;
}

interface Certificate {
    kind: 'wildcard' | 'local' | 'authority';
    names: string[];
    /** The proxy a local certificate is for. */
    server: Machine;
    state: string;
    expires_at: string | null;
    /** Why the last attempt to get or renew it failed. */
    error: string | null;
}

const zoneColumns: Column<Zone>[] = [
    {
        id: 'zone',
        label: 'Zone',
        value: (zone) => zone.name,
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'status',
        label: 'Status',
        value: (zone) => zone.status,
        cell: (zone) => <Status value={zone.status} />,
        filter: {
            kind: 'multi',
            options: ['active', 'pending'].map((value) => ({ value, label: statusLabel(value) })),
        },
        sortable: true,
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'account',
        label: 'Account',
        value: (zone) => zone.account.name,
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
    },
    {
        id: 'managed',
        label: 'Records kept by the hub',
        value: (zone) => zone.managed_records,
        sortable: true,
        align: 'end',
    },
];

const states = ['failed', 'expired', 'expiring', 'waiting', 'valid'];
const kinds: Certificate['kind'][] = ['wildcard', 'local', 'authority'];
const issuers: Record<Certificate['kind'], string> = {
    wildcard: 'Let’s Encrypt',
    local: 'The hub’s authority',
    authority: 'Itself',
};

const certificateColumns: Column<Certificate>[] = [
    {
        id: 'names',
        label: 'Names',
        value: ({ kind, names }) => (kind === 'authority' ? 'The hub’s authority' : names.join(', ')),
        cell: ({ kind, names }) =>
            kind === 'authority' ? (
                <span className="font-sans">The hub’s authority</span>
            ) : (
                <>
                    {names.slice(0, 2).join(', ')}
                    {names.length > 2 && <span className="font-sans text-fg-muted"> and {names.length - 2} more</span>}
                </>
            ),
        visibility: 'required',
        searchable: true,
        sortable: true,
        mono: true,
    },
    {
        id: 'state',
        label: 'Status',
        value: ({ state }) => state,
        cell: ({ state, error }) =>
            // Still good, but the next one didn't come.
            error && state === 'valid' ? <Status value="warn" detail="renewal failed" /> : <Status value={state} />,
        filter: { kind: 'multi', options: states.map((value) => ({ value, label: statusLabel(value) })) },
        sortable: true,
        sortValue: ({ state }) => states.indexOf(state),
        mobile: 'secondary',
    },
    {
        id: 'expires',
        label: 'Expires',
        value: ({ expires_at }) => expires_at,
        cell: ({ expires_at }) =>
            expires_at ? <Time value={expires_at} /> : <span className="text-fg-muted">Not issued yet</span>,
        filter: { kind: 'date' },
        sortable: true,
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'issuer',
        label: 'Signed by',
        value: ({ kind }) => kind,
        cell: ({ kind }) => issuers[kind],
        filter: { kind: 'multi', options: kinds.map((value) => ({ value, label: issuers[value] })) },
        sortable: true,
        nowrap: true,
    },
    {
        id: 'proxy',
        label: 'For the proxy on',
        value: ({ server }) => server?.name,
        cell: ({ kind, server }) =>
            server ? (
                <MachineName server={server} />
            ) : (
                <span className="text-fg-muted">{kind === 'local' ? 'Gone' : 'All'}</span>
            ),
        filter: { kind: 'multi' },
        searchable: true,
        sortable: true,
    },
];

const certificateGroupings: ListGrouping<Certificate>[] = [
    {
        id: 'kind',
        label: 'Kind',
        key: ({ kind }) => kind,
        groups: [
            { key: 'wildcard', label: 'Internet names' },
            { key: 'authority', label: 'The hub’s authority' },
            { key: 'local', label: 'Local names', collapsed: true },
        ],
    },
    { id: 'proxy', label: 'Proxy', key: ({ server }) => server?.name ?? 'All proxies' },
];

export default function DomainsIndex({
    accounts,
    kinds,
    certificates,
    zones,
}: {
    accounts: Account[];
    kinds: KindOption[];
    certificates: Certificate[];
    /** Read live from each account, so missing at first. */
    zones?: AccountZones[];
}) {
    const [connecting, setConnecting] = useState(false);
    const [pending, during] = usePending();
    const { known, error: unread } = useDeferred('zones', zones, 'the zones of your DNS accounts');
    const waiting = !known && !unread;

    const answers = new Map(known?.map((answer) => [answer.account, answer]));
    const rows = accounts.flatMap((account) =>
        (answers.get(account.uuid)?.zones ?? []).map((zone): Zone => ({ ...zone, account })),
    );
    const connect = (
        <Button type="button" icon="add" onClick={() => setConnecting(true)}>
            Connect a DNS account
        </Button>
    );

    const accountColumns: Column<Account>[] = [
        {
            id: 'account',
            label: 'Account',
            value: ({ name }) => name,
            visibility: 'required',
            searchable: true,
            sortable: true,
        },
        {
            id: 'status',
            label: 'Status',
            value: ({ uuid }) => {
                const answer = answers.get(uuid);
                return !answer ? (waiting ? 'checking' : 'unknown') : answer.error ? 'failed' : 'connected';
            },
            cell: ({ uuid }) => {
                const answer = answers.get(uuid);
                if (!answer) return <Status value={waiting ? 'checking' : 'unknown'} />;
                return answer.error ? (
                    <span className="block max-w-prose">
                        <Status value="failed" />
                        <span className="block text-xs text-fg-muted">
                            <Breakable>{answer.error}</Breakable>
                        </span>
                    </span>
                ) : (
                    <Status value="connected" />
                );
            },
            filter: {
                kind: 'multi',
                options: ['connected', 'failed'].map((value) => ({ value, label: statusLabel(value) })),
            },
            mobile: 'secondary',
        },
        {
            id: 'zones',
            label: 'Zones',
            value: ({ uuid }) => {
                const answer = answers.get(uuid);
                return answer && !answer.error ? answer.zones.length : null;
            },
            sortable: true,
            align: 'end',
        },
        {
            id: 'kind',
            label: 'Provider',
            value: ({ label }) => label,
            filter: { kind: 'select' },
            searchable: true,
            sortable: true,
        },
    ];
    const zoneGroupings: ListGrouping<Zone>[] = [
        {
            id: 'account',
            label: 'Account',
            key: ({ account }) => account.uuid,
            // An account that couldn't be read, or holds nothing, keeps its place.
            groups: accounts.map(({ uuid, name, label }) => ({
                key: uuid,
                label: name.includes(label) ? name : `${name} (${label})`,
                keepEmpty: true,
            })),
            // That it failed and why stands once, at the account in the list below.
            detail: ({ key }) => answers.get(key)?.error && 'Not read, see DNS accounts',
        },
    ];

    return (
        <AppLayout title="Public DNS">
            <PageHeader
                icon="domains"
                title="Public DNS"
                description="The zones in your DNS accounts, and the certificates the hub keeps."
                actions={accounts.length > 0 && connect}
            />
            <SectionNav section="network" label="Network" />

            {accounts.length === 0 ? (
                <EmptyState icon="domains" title="No DNS account yet">
                    <p className="mb-4">
                        With one connected, the hub makes the DNS records and certificates of your services&apos;
                        domains itself.
                    </p>
                    {connect}
                </EmptyState>
            ) : (
                <>
                    <section aria-labelledby="zones-title" className="space-y-3">
                        <h2 id="zones-title" className="text-base font-medium">
                            Zones
                        </h2>
                        <DataList
                            id="zones"
                            label="Zones"
                            noun={['zone', 'zones']}
                            rowId={(zone) => `${zone.account.uuid}:${zone.id}`}
                            columns={zoneColumns}
                            groupings={zoneGroupings}
                            initial={{ group: 'account', sort: [{ id: 'zone', desc: false }] }}
                            source={{ kind: 'client', rows }}
                            loading={waiting}
                            error={unread}
                            href={(zone) => `/domains/${zone.account.uuid}/zones/${zone.id}`}
                            actions={(zone) => ({
                                primary: { label: 'Show hosts', href: hostsWhere('domain', zone.name) },
                            })}
                            empty={
                                <EmptyState icon="domains" title="No zones">
                                    The tokens of your DNS accounts can&apos;t see any zone. Allow them the zones you
                                    want here at the provider.
                                </EmptyState>
                            }
                        />
                    </section>
                    <section aria-labelledby="accounts-title" className="space-y-3">
                        <h2 id="accounts-title" className="text-base font-medium">
                            DNS accounts
                        </h2>
                        <DataList
                            id="dns-providers"
                            label="DNS accounts"
                            noun={['account', 'accounts']}
                            rowId={({ uuid }) => uuid}
                            columns={accountColumns}
                            initial={{ sort: [{ id: 'account', desc: false }] }}
                            source={{ kind: 'client', rows: accounts }}
                            pending={({ uuid }) => pending(uuid)}
                            actions={({ uuid, name, label }) => ({
                                menu: [
                                    {
                                        label: 'Disconnect',
                                        icon: 'delete',
                                        danger: true,
                                        confirm: `Disconnect ${name}? Its records stay at ${label}, but the hub forgets the token and stops keeping records and certificates there.`,
                                        onSelect: () =>
                                            router.delete(`/domains/providers/${uuid}`, during(uuid, 'removing')),
                                    },
                                ],
                            })}
                            empty={null}
                        />
                    </section>
                </>
            )}

            <section aria-labelledby="certificates-title" className="space-y-3">
                <div className="space-y-1">
                    <h2 id="certificates-title" className="text-base font-medium">
                        Certificates
                    </h2>
                    <p className="max-w-prose text-sm text-fg-muted">
                        The hub renews these a month before they expire. Names outside your DNS accounts get theirs from
                        the proxy, which renews them itself and doesn&apos;t report here.
                    </p>
                </div>
                <DataList
                    id="certificates"
                    label="Certificates"
                    noun={['certificate', 'certificates']}
                    rowId={({ kind, server, names }) => [kind, server?.uuid, ...names].join(' ')}
                    columns={certificateColumns}
                    groupings={certificateGroupings}
                    initial={{ group: 'kind', sort: [{ id: 'names', desc: false }] }}
                    source={{ kind: 'client', rows: certificates }}
                    actions={({ kind }) => ({
                        // `external`, because a download is not a page of the panel.
                        primary:
                            kind === 'authority'
                                ? { label: 'Download', href: '/certificate-authority', external: true }
                                : null,
                    })}
                    expand={({ names, error }) => (
                        <div className="space-y-3">
                            {(names.length > 2 || !error) && (
                                <p className="font-mono text-sm wrap-anywhere">{names.join(', ')}</p>
                            )}
                            {error && <LogView label="Last error" text={error} className="max-h-40" />}
                        </div>
                    )}
                    openInitially={({ error }) => error !== null}
                    empty={
                        <EmptyState icon="lock" title="No certificates yet">
                            The first one is made when a host needs it.
                        </EmptyState>
                    }
                />
                <details className="max-w-prose text-sm">
                    <summary className="tap cursor-pointer font-medium">Which certificate covers what</summary>
                    <p className="mt-2 text-fg-muted">
                        Names in a connected account share a wildcard, issued by the hub so the token never leaves it:
                        web.example.com is covered by *.example.com, a.sub.example.com by *.sub.example.com. Names
                        ending in .lan, .home or .internal are signed by the hub&apos;s own authority. Install it once
                        on each device and they open without warnings; it can&apos;t sign any other name.{' '}
                        <button
                            type="button"
                            onClick={() => download('/certificate-authority')}
                            className="text-accent-ink hover:underline"
                        >
                            Download the authority
                        </button>
                        .
                    </p>
                </details>
            </section>

            <ConnectDialog kinds={kinds} open={connecting} onClose={() => setConnecting(false)} />
        </AppLayout>
    );
}

function ConnectDialog({ kinds, open, onClose }: { kinds: KindOption[]; open: boolean; onClose: () => void }) {
    return (
        <Dialog
            open={open}
            onClose={onClose}
            title="Connect a DNS account"
            description="The hub checks the token before it saves it, and stores it encrypted."
        >
            <Form
                action="/domains/providers"
                method="post"
                options={{ preserveScroll: true }}
                onSuccess={onClose}
                className="space-y-4"
            >
                {({ errors, processing }) => (
                    <>
                        <SelectField
                            label="Provider"
                            name="kind"
                            defaultValue="cloudflare"
                            options={kinds.map(({ value, label, supported }) => ({
                                value,
                                label: supported ? label : `${label} (not supported yet)`,
                                disabled: !supported,
                            }))}
                            error={errors.kind}
                        />
                        <Field
                            label="Name"
                            name="name"
                            placeholder="Personal"
                            maxLength={100}
                            required
                            error={errors.name}
                        />
                        <div>
                            <Field
                                label="API token"
                                name="token"
                                type="password"
                                autoComplete="off"
                                required
                                error={errors.token}
                            />
                            <p className="mt-1.5 text-xs text-fg-muted">
                                A Cloudflare API token with only Zone › Zone › Read and Zone › DNS › Edit, limited to
                                the zones you want here. Never the Global API Key.
                            </p>
                        </div>
                        <DialogActions
                            onClose={onClose}
                            processing={processing}
                            label="Connect account"
                            busyLabel="Checking…"
                        />
                    </>
                )}
            </Form>
        </Dialog>
    );
}
