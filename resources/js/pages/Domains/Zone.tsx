import { router } from '@inertiajs/react';
import { type FormEvent, useState } from 'react';

import PageHeader from '@/components/ui/PageHeader';
import { statusLabel } from '@/components/StatusDot';
import AppLayout from '@/layouts/AppLayout';
import type { DnsProvider, DnsRecord, DnsZone, ManagedDnsRecord } from '@/types';
import { confirm } from '@/lib/confirm';
import Pagination, { usePagination } from '@/components/ui/Pagination';
import { Checkbox } from '@/components/ui/base/checkbox';

interface Props {
    provider: DnsProvider;
    zone_id: string;
    zone: DnsZone | null;
    records: DnsRecord[];
    managed: ManagedDnsRecord[];
    error: string | null;
    editable_types: string[];
    proxiable_types: string[];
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

const contentHint: Record<string, string> = {
    A: '203.0.113.7',
    AAAA: '2001:db8::7',
    CNAME: 'target.example.com',
    TXT: 'v=spf1 -all',
    MX: 'mail.example.com',
    SRV: 'Target host, e.g. mc.example.com',
};

function relative(name: string, zone: string) {
    if (name === zone) return '@';
    return name.endsWith(`.${zone}`) ? name.slice(0, -(zone.length + 1)) : name;
}

function draftOf(record: DnsRecord, zone: string): Draft {
    const data = record.data ?? {};
    const srv = record.type === 'SRV';

    return {
        type: record.type,
        name: relative(record.name, zone),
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

export default function DomainsZone(props: Props) {
    const { provider, zone, records, managed, error, editable_types, proxiable_types } = props;
    const zoneName = zone?.name ?? props.zone_id;
    const base = `/domains/${provider.uuid}/zones/${props.zone_id}/records`;
    const owners = new Map(managed.map((m) => [m.record_id, m.owner]));

    const [draft, setDraft] = useState<Draft>(blank);
    const [editing, setEditing] = useState<string | null>(null);
    const [errors, setErrors] = useState<Record<string, string>>({});
    const [busy, setBusy] = useState(false);
    const page = usePagination(records, 'dns-records');

    const set = <K extends keyof Draft>(key: K, value: Draft[K]) => setDraft((d) => ({ ...d, [key]: value }));
    const canProxy = proxiable_types.includes(draft.type);
    const reset = () => {
        setDraft(blank);
        setEditing(null);
        setErrors({});
    };
    const options = {
        preserveScroll: true,
        onStart: () => setBusy(true),
        onFinish: () => setBusy(false),
        onError: (e: Record<string, string>) => setErrors(e),
        onSuccess: reset,
    };

    const submit = (event: FormEvent) => {
        event.preventDefault();
        if (editing) {
            router.put(`${base}/${editing}`, payload(draft), options);
        } else {
            router.post(base, payload(draft), options);
        }
    };

    const toggleProxy = (record: DnsRecord) =>
        router.put(`${base}/${record.id}`, payload({ ...draftOf(record, zoneName), proxied: !record.proxied }), {
            preserveScroll: true,
        });

    const remove = (record: DnsRecord) =>
        void confirm(`Delete ${record.type} ${record.name}?`).then(
            (yes) => yes && router.delete(`${base}/${record.id}`, { preserveScroll: true }),
        );

    return (
        <AppLayout title={zoneName} wide>
            <PageHeader
                back={{ href: '/domains', label: 'Domains' }}
                icon="domains"
                title={zoneName}
                description={zone ? `${provider.name} · ${statusLabel(zone.status)}` : provider.name}
            />

            {error && <p className="error">{error}</p>}

            {zone && (
                <form onSubmit={submit} className="card space-y-3">
                    <h2 className="font-medium">{editing ? 'Edit record' : 'Add a record'}</h2>
                    <div className="grid gap-2 md:grid-cols-[7rem_1fr_2fr_7rem_auto]">
                        <label className="block">
                            <span className="label">Type</span>
                            <select
                                className="input"
                                value={draft.type}
                                disabled={editing !== null}
                                title={
                                    editing !== null
                                        ? 'A record keeps its type. Delete it and add a new one to change it.'
                                        : undefined
                                }
                                onChange={(e) => set('type', e.target.value)}
                            >
                                {editable_types.map((type) => (
                                    <option key={type}>{type}</option>
                                ))}
                            </select>
                        </label>
                        <label className="block">
                            <span className="label">Name</span>
                            <input
                                className="input"
                                value={draft.name}
                                placeholder={draft.type === 'SRV' ? '_minecraft._tcp.play' : '@ or web'}
                                onChange={(e) => set('name', e.target.value)}
                            />
                            {errors.name && <p className="error">{errors.name}</p>}
                        </label>
                        <label className="block">
                            <span className="label">{draft.type === 'SRV' ? 'Target' : 'Content'}</span>
                            <input
                                className="input"
                                value={draft.content}
                                placeholder={contentHint[draft.type]}
                                onChange={(e) => set('content', e.target.value)}
                            />
                            {errors.content && <p className="error">{errors.content}</p>}
                        </label>
                        <label className="block">
                            <span className="label">TTL</span>
                            <select
                                className="input"
                                value={draft.ttl}
                                disabled={canProxy && draft.proxied}
                                title={canProxy && draft.proxied ? 'Proxied records always use Auto TTL.' : undefined}
                                onChange={(e) => set('ttl', Number(e.target.value))}
                            >
                                {ttls.map(([value, label]) => (
                                    <option key={value} value={value}>
                                        {label}
                                    </option>
                                ))}
                                {!ttls.some(([value]) => value === draft.ttl) && (
                                    <option value={draft.ttl}>{draft.ttl}s</option>
                                )}
                            </select>
                            {canProxy && draft.proxied && (
                                <p className="mt-1 text-xs text-fg-subtle">Auto while proxied.</p>
                            )}
                            {errors.ttl && <p className="error">{errors.ttl}</p>}
                        </label>
                        <div className="flex items-end">
                            {canProxy ? (
                                <label className="flex h-[38px] items-center gap-2 text-sm">
                                    <Checkbox
                                        checked={draft.proxied}
                                        onCheckedChange={(checked) => set('proxied', checked)}
                                    />
                                    Proxied
                                </label>
                            ) : (
                                <span className="h-[38px] text-xs leading-[38px] text-fg-subtle">DNS only</span>
                            )}
                        </div>
                    </div>
                    {(draft.type === 'MX' || draft.type === 'SRV') && (
                        <div className="grid gap-2 md:grid-cols-3">
                            <NumberField label="Priority" value={draft.priority} onChange={(v) => set('priority', v)} />
                            {draft.type === 'SRV' && (
                                <>
                                    <NumberField
                                        label="Weight"
                                        value={draft.weight}
                                        onChange={(v) => set('weight', v)}
                                    />
                                    <NumberField
                                        label="Port"
                                        value={draft.port}
                                        error={errors.port}
                                        onChange={(v) => set('port', v)}
                                    />
                                </>
                            )}
                        </div>
                    )}
                    <div className="flex gap-2">
                        <button className="btn" disabled={busy}>
                            {busy ? 'Saving…' : editing ? 'Save' : 'Add record'}
                        </button>
                        {editing && (
                            <button type="button" className="btn-ghost" onClick={reset}>
                                Cancel
                            </button>
                        )}
                    </div>
                </form>
            )}

            {zone && (
                <div className="card overflow-x-auto p-0">
                    <table className="w-full text-sm">
                        <thead className="text-left text-xs text-fg-subtle uppercase">
                            <tr className="border-b border-line">
                                <th className="px-4 py-2">Type</th>
                                <th className="px-4 py-2">Name</th>
                                <th className="px-4 py-2">Content</th>
                                <th className="px-4 py-2">Proxy</th>
                                <th className="px-4 py-2">TTL</th>
                                <th className="px-4 py-2" />
                            </tr>
                        </thead>
                        <tbody className="divide-y divide-line">
                            {records.length === 0 && (
                                <tr>
                                    <td colSpan={6} className="px-4 py-3 text-fg-subtle">
                                        No records yet.
                                    </td>
                                </tr>
                            )}
                            {page.items.map((record) => {
                                const owner = owners.get(record.id);
                                const editable = !owner && editable_types.includes(record.type);

                                return (
                                    <tr key={record.id} className={editing === record.id ? 'bg-surface-2/50' : ''}>
                                        <td className="px-4 py-2 font-mono text-xs">{record.type}</td>
                                        <td className="px-4 py-2">{relative(record.name, zoneName)}</td>
                                        <td
                                            className="max-w-md truncate px-4 py-2 font-mono text-xs text-fg"
                                            title={record.content}
                                        >
                                            {record.type === 'MX' && record.priority !== null && `${record.priority} `}
                                            {record.type === 'SRV' &&
                                                record.data?.priority !== undefined &&
                                                `${record.data.priority} `}
                                            {record.content}
                                        </td>
                                        <td className="px-4 py-2">
                                            {record.proxiable ? (
                                                <button
                                                    disabled={!!owner}
                                                    title={
                                                        owner
                                                            ? `Managed by ${owner}, change it there.`
                                                            : record.proxied
                                                              ? 'Switch to DNS only'
                                                              : 'Proxy through Cloudflare'
                                                    }
                                                    onClick={() => toggleProxy(record)}
                                                    className={`tap rounded-full px-2 py-0.5 text-xs ${
                                                        record.proxied
                                                            ? 'bg-orange-500/20 text-orange-300'
                                                            : 'bg-surface-2 text-fg-muted'
                                                    }`}
                                                >
                                                    {record.proxied ? 'Proxied' : 'DNS only'}
                                                </button>
                                            ) : (
                                                <span className="text-xs text-fg-subtle">DNS only</span>
                                            )}
                                        </td>
                                        <td className="px-4 py-2 text-xs text-fg-muted">
                                            {ttls.find(([value]) => value === record.ttl)?.[1] ?? `${record.ttl}s`}
                                        </td>
                                        <td className="px-4 py-2 text-right whitespace-nowrap">
                                            {owner ? (
                                                <span className="text-xs text-accent-ink">managed by {owner}</span>
                                            ) : (
                                                <span className="flex justify-end gap-3 text-xs">
                                                    {editable && (
                                                        <button
                                                            className="tap px-1 text-fg-muted hover:text-fg"
                                                            onClick={() => {
                                                                setEditing(record.id);
                                                                setErrors({});
                                                                setDraft(draftOf(record, zoneName));
                                                            }}
                                                        >
                                                            Edit
                                                        </button>
                                                    )}
                                                    <button
                                                        className="tap px-1 text-fg-subtle hover:text-danger"
                                                        onClick={() => remove(record)}
                                                    >
                                                        Delete
                                                    </button>
                                                </span>
                                            )}
                                        </td>
                                    </tr>
                                );
                            })}
                        </tbody>
                    </table>
                </div>
            )}
            {zone && <Pagination state={page} label="DNS records" />}
        </AppLayout>
    );
}

function NumberField({
    label,
    value,
    error,
    onChange,
}: {
    label: string;
    value: string;
    error?: string;
    onChange: (value: string) => void;
}) {
    return (
        <label className="block">
            <span className="label">{label}</span>
            <input
                className="input"
                type="number"
                min={0}
                max={65535}
                value={value}
                onChange={(e) => onChange(e.target.value)}
            />
            {error && <p className="error">{error}</p>}
        </label>
    );
}
