import { router } from '@inertiajs/react';
import { useState } from 'react';
import type { FormEvent } from 'react';

import Field from '@/components/Field';
import DialogActions from '@/components/network/DialogActions';
import { fullName, relativeName } from '@/components/network/domains';
import { Unread } from '@/components/network/useDeferred';
import { usePending } from '@/components/network/usePending';
import Badge from '@/components/ui/Badge';
import { Checkbox } from '@/components/ui/base/checkbox';
import Breakable from '@/components/ui/Breakable';
import Button from '@/components/ui/Button';
import Dialog, { DialogFor } from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import PageHeader from '@/components/ui/PageHeader';
import SelectField from '@/components/ui/SelectField';
import { statusLabel } from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import type { DnsRecord, DnsZone } from '@/types';

/** A record the hub keeps itself, and for whom. */
interface Managed {
    record_id: string;
    /** In words: "the service Blog". */
    owner: string;
    service: string | null;
}

interface Props {
    provider: { uuid: string; name: string };
    zone_id: string;
    zone: DnsZone | null;
    /** What it was called when its account last answered. */
    zone_name: string | null;
    records: DnsRecord[];
    managed: Managed[];
    error: string | null;
    editable_types: string[];
    proxiable_types: string[];
}

interface Row {
    record: DnsRecord;
    /** Without the zone, as people say it: `web`, or `@` for the zone itself. */
    name: string;
    managed: Managed | null;
}

interface Draft {
    type: string;
    name: string;
    content: string;
    ttl: number;
    proxied: boolean;
    priority: string;
    weight: string;
    port: string;
}

const blank: Draft = { type: 'A', name: '', content: '', ttl: 1, proxied: false, priority: '', weight: '', port: '' };

const ttls = [
    [1, 'Auto'],
    [60, '1 min'],
    [300, '5 min'],
    [3600, '1 hour'],
    [86400, '1 day'],
] as const;

const ttlLabel = (ttl: number) => ttls.find(([value]) => value === ttl)?.[1] ?? `${ttl} s`;

const contentExample: Record<string, string> = {
    A: '203.0.113.7',
    AAAA: '2001:db8::7',
    CNAME: 'target.example.com',
    TXT: 'v=spf1 -all',
    MX: 'mail.example.com',
    SRV: 'mc.example.com',
};

const contentLabel: Record<string, string> = {
    A: 'IPv4 address',
    AAAA: 'IPv6 address',
    CNAME: 'Points at',
    TXT: 'Text',
    MX: 'Mail server',
    SRV: 'Target host',
};

/** Addresses and names first, which is what people come for; types missing here follow by name. */
const typeOrder = ['A', 'AAAA', 'CNAME', 'MX', 'SRV', 'TXT', 'CAA', 'NS'];

function draftOf(record: DnsRecord, zone: string): Draft {
    const data = record.data ?? {};
    const srv = record.type === 'SRV';

    return {
        type: record.type,
        name: relativeName(record.name, zone),
        content: srv ? String(data.target ?? '') : record.content,
        ttl: record.ttl,
        proxied: record.proxied,
        priority: String((srv ? data.priority : record.priority) ?? ''),
        weight: String(data.weight ?? ''),
        port: String(data.port ?? ''),
    };
}

function payload(draft: Draft) {
    const number = (value: string) => (value === '' ? null : Number(value));

    return {
        ...draft,
        priority: number(draft.priority),
        weight: number(draft.weight),
        port: number(draft.port),
    };
}

/** What it answers, with the priority in front as zone files have it. */
function contentOf({ type, content, priority, data }: DnsRecord): string {
    const first = type === 'MX' ? priority : type === 'SRV' ? data?.priority : null;
    return `${first ?? ''} ${content}`.trim();
}

const columns: Column<Row>[] = [
    {
        id: 'name',
        label: 'Name',
        value: ({ name }) => name,
        // The full name too, so one pasted from elsewhere is found.
        searchable: ({ name, record }) => `${name} ${record.name}`,
        visibility: 'required',
        sortable: true,
        mono: true,
    },
    {
        id: 'type',
        label: 'Type',
        value: ({ record }) => record.type,
        filter: { kind: 'multi' },
        sortable: true,
        mono: true,
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'content',
        label: 'Content',
        value: ({ record }) => contentOf(record),
        // A DKIM key runs to ten lines; the opened row has all of it.
        cell: ({ record }) => (
            <span title={contentOf(record)} className="line-clamp-2 max-w-md">
                <Breakable>{contentOf(record)}</Breakable>
            </span>
        ),
        searchable: true,
        sortable: true,
        mono: true,
        mobile: 'secondary',
    },
    {
        id: 'proxied',
        label: 'Traffic',
        value: ({ record }) => record.proxied,
        cell: ({ record }) =>
            record.proxied ? <Badge tone="accent">Proxied</Badge> : <span className="text-fg-muted">DNS only</span>,
        filter: { kind: 'boolean', yes: 'Proxied', no: 'DNS only' },
        nowrap: true,
    },
    {
        id: 'ttl',
        label: 'TTL',
        value: ({ record }) => record.ttl,
        cell: ({ record }) => ttlLabel(record.ttl),
        sortable: true,
        nowrap: true,
    },
    {
        id: 'managed',
        label: 'Kept by the hub',
        value: ({ managed }) => managed !== null,
        cell: ({ managed }) => (managed ? `For ${managed.owner}` : <span className="text-fg-muted">No, by you</span>),
        filter: { kind: 'boolean' },
        searchable: ({ managed }) => managed?.owner ?? '',
        searchLabel: 'owner',
    },
    {
        id: 'comment',
        label: 'Comment',
        value: ({ record }) => record.comment,
        searchable: true,
        visibility: 'optIn',
    },
];

export default function DomainsZone(props: Props) {
    const { provider, zone, records, error, editable_types } = props;
    const zoneName = props.zone_name ?? 'DNS zone';
    const base = `/domains/${provider.uuid}/zones/${props.zone_id}/records`;
    const [editing, setEditing] = useState<DnsRecord | 'new' | null>(null);
    const [pending, during] = usePending();
    const [asking, setAsking] = useState(false);

    const kept = new Map(props.managed.map((managed) => [managed.record_id, managed]));
    const rows = records.map((record): Row => ({
        record,
        name: relativeName(record.name, zoneName),
        managed: kept.get(record.id) ?? null,
    }));
    const groupings: ListGrouping<Row>[] = [
        {
            id: 'type',
            label: 'Type',
            key: ({ record }) => record.type,
            groups: typeOrder.map((key) => ({ key, label: `${key} records` })),
            format: (key) => `${key} records`,
        },
        { id: 'name', label: 'Name', key: ({ name }) => name },
        {
            id: 'managed',
            label: 'Kept by',
            key: ({ managed }) => (managed ? 'hub' : 'you'),
            groups: [
                { key: 'you', label: 'Kept by you' },
                { key: 'hub', label: 'Kept by the hub' },
            ],
        },
    ];
    const add = (
        <Button type="button" icon="add" onClick={() => setEditing('new')}>
            Add record
        </Button>
    );

    return (
        <AppLayout title={zoneName} crumbs={[{ label: zoneName }]}>
            <PageHeader
                icon="domains"
                title={zoneName}
                description={zone ? `${provider.name} · ${statusLabel(zone.status)}` : provider.name}
                actions={zone && records.length > 0 && add}
            />

            <DataList
                id="dns-records"
                label="DNS records"
                noun={['record', 'records']}
                rowId={({ record }) => record.id}
                columns={columns}
                groupings={groupings}
                initial={{ group: 'type', sort: [{ id: 'name', desc: false }] }}
                source={{ kind: 'client', rows }}
                pending={({ record }) => pending(record.id)}
                actions={({ record, managed }) => {
                    const reason = managed ? `Kept by the hub for ${managed.owner}. Change it there.` : null;
                    return {
                        primary: managed?.service
                            ? { label: 'Open the service', href: `/services/${managed.service}?tab=domains` }
                            : {
                                  label: 'Edit',
                                  reason:
                                      reason ??
                                      (editable_types.includes(record.type)
                                          ? null
                                          : `${record.type} records can only be changed at the provider.`),
                                  onSelect: () => setEditing(record),
                              },
                        menu: [
                            record.proxiable && {
                                label: record.proxied ? 'Switch to DNS only' : 'Proxy through Cloudflare',
                                icon: 'proxy',
                                hint: record.proxied
                                    ? 'Visitors see the real address'
                                    : 'Cloudflare answers and hides the real address',
                                reason,
                                onSelect: () =>
                                    router.put(
                                        `${base}/${record.id}`,
                                        payload({ ...draftOf(record, zoneName), proxied: !record.proxied }),
                                        {
                                            ...during(record.id, 'saving'),
                                            // No form is open to show why it was refused.
                                            onError: (errors) => router.flash('error', Object.values(errors)[0]),
                                        },
                                    ),
                            },
                            {
                                label: 'Delete',
                                icon: 'delete',
                                danger: true,
                                confirm: `Delete ${record.type} ${record.name}? Whatever uses that name stops finding it.`,
                                reason,
                                onSelect: () => router.delete(`${base}/${record.id}`, during(record.id, 'removing')),
                            },
                        ],
                    };
                }}
                expand={({ record }) => (
                    <dl className="space-y-2 text-sm">
                        {[
                            ['Full name', record.name],
                            ['Full content', contentOf(record)],
                        ].map(([label, value]) => (
                            <div key={label}>
                                <dt className="text-xs text-fg-muted">{label}</dt>
                                <dd className="font-mono wrap-anywhere select-all">{value}</dd>
                            </div>
                        ))}
                    </dl>
                )}
                error={
                    error && (
                        <Unread
                            asking={asking}
                            onRetry={() =>
                                router.reload({ onStart: () => setAsking(true), onFinish: () => setAsking(false) })
                            }
                        >
                            Could not read {zone ? 'the records' : 'this zone'} from {provider.name}: {error}
                        </Unread>
                    )
                }
                empty={
                    <EmptyState icon="domains" title="No records yet">
                        <p className="mb-4">Records say where the names of {zoneName} lead.</p>
                        {add}
                    </EmptyState>
                }
            />

            <DialogFor value={editing}>
                {(shown) => (
                    <Dialog
                        open
                        onClose={() => setEditing(null)}
                        title={shown === 'new' ? 'Add a record' : `Edit the ${shown.type} record`}
                        description={
                            shown === 'new'
                                ? `In ${zoneName}, at ${provider.name}.`
                                : 'A record keeps its type. Delete it and add a new one to change it.'
                        }
                    >
                        <RecordForm
                            record={shown === 'new' ? null : shown}
                            zone={zoneName}
                            base={base}
                            types={props.editable_types}
                            proxiable={props.proxiable_types}
                            onClose={() => setEditing(null)}
                        />
                    </Dialog>
                )}
            </DialogFor>
        </AppLayout>
    );
}

function RecordForm({
    record,
    zone,
    base,
    types,
    proxiable,
    onClose,
}: {
    /** Null to add one. */
    record: DnsRecord | null;
    zone: string;
    base: string;
    types: string[];
    proxiable: string[];
    onClose: () => void;
}) {
    const [draft, setDraft] = useState<Draft>(() => (record ? draftOf(record, zone) : blank));
    const [errors, setErrors] = useState<Record<string, string>>({});
    const [busy, setBusy] = useState(false);
    const set = <K extends keyof Draft>(key: K, value: Draft[K]) => setDraft((d) => ({ ...d, [key]: value }));
    const canProxy = proxiable.includes(draft.type);
    const autoTtl = canProxy && draft.proxied;
    const srv = draft.type === 'SRV';

    const submit = (event: FormEvent) => {
        event.preventDefault();
        const options = {
            preserveScroll: true,
            onStart: () => setBusy(true),
            onFinish: () => setBusy(false),
            onError: setErrors,
            onSuccess: onClose,
        };
        if (record) {
            router.put(`${base}/${record.id}`, payload(draft), options);
        } else {
            router.post(base, payload(draft), options);
        }
    };
    const number = (key: 'priority' | 'weight' | 'port', label: string, required: boolean) => (
        <Field
            label={required ? label : `${label} (optional)`}
            type="number"
            min={0}
            max={65535}
            required={required}
            value={draft[key]}
            onChange={(event) => set(key, event.target.value)}
            error={errors[key]}
        />
    );

    return (
        <form onSubmit={submit} className="space-y-4">
            <div className="grid gap-4 sm:grid-cols-[8rem_1fr]">
                {record ? null : (
                    <SelectField
                        label="Type"
                        value={draft.type}
                        onChange={(event) => set('type', event.target.value)}
                        options={types.map((type) => ({ value: type, label: type }))}
                        error={errors.type}
                    />
                )}
                <div className={record ? 'sm:col-span-2' : undefined}>
                    <Field
                        label="Name"
                        value={draft.name}
                        placeholder={srv ? '_minecraft._tcp.play' : 'web'}
                        autoComplete="off"
                        autoCapitalize="none"
                        spellCheck={false}
                        required
                        onChange={(event) => set('name', event.target.value)}
                        error={errors.name}
                    />
                    <p className="mt-1.5 text-xs wrap-anywhere text-fg-muted">
                        {fullName(draft.name, zone) === zone ? `@ is ${zone} itself` : fullName(draft.name, zone)}
                    </p>
                </div>
            </div>
            <Field
                label={contentLabel[draft.type] ?? 'Content'}
                value={draft.content}
                placeholder={contentExample[draft.type]}
                autoComplete="off"
                autoCapitalize="none"
                spellCheck={false}
                required
                onChange={(event) => set('content', event.target.value)}
                error={errors.content}
            />
            {(srv || draft.type === 'MX') && (
                <div className="grid gap-4 sm:grid-cols-3">
                    {number('priority', 'Priority', srv)}
                    {srv && number('weight', 'Weight', true)}
                    {srv && number('port', 'Port', true)}
                </div>
            )}
            {canProxy && (
                <label className="tap-line flex items-center gap-2 text-sm">
                    <Checkbox checked={draft.proxied} onCheckedChange={(checked) => set('proxied', checked)} />
                    Proxy through Cloudflare
                </label>
            )}
            <SelectField
                label="TTL"
                value={autoTtl ? 1 : draft.ttl}
                disabled={autoTtl}
                onChange={(event) => set('ttl', Number(event.target.value))}
                options={[
                    ...ttls.map(([value, label]) => ({ value: String(value), label })),
                    ...(ttls.some(([value]) => value === draft.ttl)
                        ? []
                        : [{ value: String(draft.ttl), label: ttlLabel(draft.ttl) }]),
                ]}
                hint={autoTtl ? 'Proxied records always use Auto.' : undefined}
                error={errors.ttl}
            />
            <DialogActions
                onClose={onClose}
                processing={busy}
                error={errors.record}
                label={record ? 'Save record' : 'Add record'}
                busyLabel={record ? 'Saving…' : 'Adding…'}
            />
        </form>
    );
}
