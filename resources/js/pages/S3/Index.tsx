import { Form, Link, router } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import PageHeader from '@/components/ui/PageHeader';
import SectionNav from '@/components/ui/SectionNav';
import AppLayout from '@/layouts/AppLayout';
import type { S3Destination, Server } from '@/types';
import { confirm } from '@/lib/confirm';
import Pagination, { usePagination } from '@/components/ui/Pagination';
import { Checkbox } from '@/components/ui/base/checkbox';

const dot: Record<string, string> = { ok: 'bg-success', failed: 'bg-danger' };

export default function S3Index({
    destinations,
    servers,
    warnings,
}: {
    destinations: S3Destination[];
    servers: Server[];
    warnings: Record<string, string>;
}) {
    const [busy, setBusy] = useState<string | null>(null);
    const page = usePagination(destinations, 's3');
    const options = { preserveScroll: true, onFinish: () => setBusy(null) };
    const check = (d: S3Destination) => {
        setBusy(d.uuid);
        router.post(`/s3/${d.uuid}/checks`, {}, options);
    };
    const move = (d: S3Destination, direction: 'up' | 'down') =>
        router.put(`/s3/${d.uuid}/priority`, { direction }, { preserveScroll: true });

    return (
        <AppLayout title="S3">
            <PageHeader
                icon="s3"
                title="S3 destinations"
                description="Backups go to every destination, top of the list first. Without one, backups stay off."
            />
            <SectionNav section="backups" label="Backups" />
            <div className="grid gap-6 xl:grid-cols-[2fr_1fr]">
                <div className="space-y-3">
                    {destinations.length === 0 && (
                        <p className="card text-sm text-fg-subtle">
                            No destinations yet. Add an S3-compatible bucket, or install one on a server.
                        </p>
                    )}
                    {destinations.length === 1 && (
                        <p className="text-sm text-warning">
                            One destination is one copy. Add a second one on another machine for a real backup.
                        </p>
                    )}
                    {page.items.map((d, index) => (
                        <div key={d.uuid} className="card space-y-2">
                            <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
                                <span className="w-5 text-center text-xs text-fg-subtle">
                                    {(page.page - 1) * page.size + index + 1}
                                </span>
                                <span
                                    title={d.status}
                                    className={`h-2 w-2 shrink-0 rounded-full ${dot[d.status] ?? 'bg-warning'}`}
                                />
                                <span className="min-w-0 font-medium break-words">{d.name}</span>
                                <span
                                    title={`${d.endpoint}/${d.bucket}`}
                                    className="min-w-0 flex-1 basis-48 truncate text-sm text-fg-subtle"
                                >
                                    {d.endpoint}/{d.bucket}
                                </span>
                                <div className="ml-auto flex flex-wrap gap-1">
                                    <button
                                        className="btn-ghost px-2"
                                        disabled={index === 0}
                                        onClick={() => move(d, 'up')}
                                        title="Higher priority"
                                    >
                                        ↑
                                    </button>
                                    <button
                                        className="btn-ghost px-2"
                                        disabled={index === destinations.length - 1}
                                        onClick={() => move(d, 'down')}
                                        title="Lower priority"
                                    >
                                        ↓
                                    </button>
                                    <button className="btn-ghost" disabled={busy !== null} onClick={() => check(d)}>
                                        {busy === d.uuid ? 'Testing…' : 'Test'}
                                    </button>
                                    <Link href={`/s3/${d.uuid}/edit`} className="btn-ghost">
                                        Edit
                                    </Link>
                                    <button
                                        className="btn-danger"
                                        onClick={() =>
                                            void confirm(
                                                `Remove ${d.name} from the hub? The bucket and its data stay where they are.`,
                                            ).then(
                                                (yes) =>
                                                    yes && router.delete(`/s3/${d.uuid}`, { preserveScroll: true }),
                                            )
                                        }
                                    >
                                        Remove
                                    </button>
                                </div>
                            </div>
                            {d.status === 'failed' && d.status_detail && (
                                <p className="pl-8 text-xs text-danger">{d.status_detail}</p>
                            )}
                            {warnings[d.uuid] && <p className="pl-8 text-xs text-warning">⚠ {warnings[d.uuid]}</p>}
                        </div>
                    ))}
                    <Pagination state={page} label="Destinations" />
                </div>

                <div className="space-y-6">
                    <Form action="/s3" method="post" className="card space-y-3" resetOnSuccess>
                        {({ errors, processing }) => (
                            <>
                                <h2 className="font-medium">Add a destination</h2>
                                <p className="text-xs text-fg-subtle">
                                    Any S3-compatible service: AWS, Backblaze B2, Cloudflare R2, Garage, MinIO. The keys
                                    need write and delete access to the bucket. The secret is stored encrypted.
                                </p>
                                <Field
                                    label="Name"
                                    name="name"
                                    placeholder="b2-offsite"
                                    maxLength={100}
                                    error={errors.name}
                                />
                                <Field
                                    label="Endpoint"
                                    name="endpoint"
                                    placeholder="https://s3.eu-central-003.backblazeb2.com"
                                    error={errors.endpoint}
                                />
                                <div className="grid grid-cols-2 gap-2">
                                    <Field label="Bucket" name="bucket" placeholder="backups" error={errors.bucket} />
                                    <Field label="Region" name="region" placeholder="us-east-1" error={errors.region} />
                                </div>
                                <Field label="Access key" name="access_key" error={errors.access_key} />
                                <Field
                                    label="Secret key"
                                    name="secret_key"
                                    type="password"
                                    autoComplete="off"
                                    error={errors.secret_key}
                                />
                                <label className="flex items-center gap-2 text-sm text-fg-muted">
                                    <Checkbox name="path_style" value="1" defaultChecked />
                                    Path-style URLs (leave on for self-hosted S3)
                                </label>
                                <button className="btn w-full" disabled={processing}>
                                    Add
                                </button>
                            </>
                        )}
                    </Form>

                    <InstallForm servers={servers} />
                </div>
            </div>
        </AppLayout>
    );
}

function InstallForm({ servers }: { servers: Server[] }) {
    const [server, setServer] = useState<string>(servers[0]?.uuid ?? '');

    if (servers.length === 0) {
        return (
            <div className="card space-y-2 text-sm text-fg-subtle">
                <h2 className="font-medium text-fg">Install S3 on a server</h2>
                <p>
                    <Link href="/servers" className="underline">
                        Add a server
                    </Link>{' '}
                    first, then install Garage on it in one click.
                </p>
            </div>
        );
    }

    return (
        <Form action={`/servers/${server}/s3`} method="post" className="card space-y-3">
            {({ errors, processing }) => (
                <>
                    <h2 className="font-medium">Install S3 on a server</h2>
                    <p className="text-xs text-fg-subtle">
                        Runs a single-node Garage as a rootless Podman Quadlet for the server&apos;s SSH user, creates
                        the bucket and keys, and adds it here. It listens only on the server&apos;s WireGuard address,
                        so the connection test only passes if the hub&apos;s own machine is in the WireGuard network
                        too.
                    </p>
                    <label className="block">
                        <span className="label">Server</span>
                        <select className="input" value={server} onChange={(e) => setServer(e.target.value)}>
                            {servers.map((s) => (
                                <option key={s.uuid} value={s.uuid}>
                                    {s.name} ({s.host})
                                </option>
                            ))}
                        </select>
                    </label>
                    <div className="grid grid-cols-3 gap-2">
                        <Field label="Name" name="name" defaultValue="s3" error={errors.name} />
                        <Field label="Port" name="port" type="number" defaultValue="3900" error={errors.port} />
                        <Field label="Bucket" name="bucket" defaultValue="backups" error={errors.bucket} />
                    </div>
                    <button className="btn w-full" disabled={processing}>
                        {processing ? 'Installing… (pulling the image can take a minute)' : 'Install Garage'}
                    </button>
                </>
            )}
        </Form>
    );
}
