import { router } from '@inertiajs/react';
import { useState } from 'react';

import ChannelForm from '@/components/notifications/ChannelForm';
import { channelKinds, channelLabel, notificationKinds } from '@/components/notifications/kinds';
import SettingsTabs from '@/components/SettingsTabs';
import Button from '@/components/ui/Button';
import Dialog from '@/components/ui/Dialog';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column } from '@/components/ui/list/DataList';
import PageHeader from '@/components/ui/PageHeader';
import Status, { statusLabel } from '@/components/ui/Status';
import AppLayout from '@/layouts/AppLayout';
import type { ChannelRow } from '@/types/notifications';

/** Whether the last message arrived: what an owner has to know before relying on it. */
function condition({ channel, readable }: ChannelRow): string {
    if (!channel.enabled) return 'off';
    if (!readable || channel.last_error) return 'failed';
    return channel.last_sent_at ? 'ok' : 'on';
}

const columns: Column<ChannelRow>[] = [
    {
        id: 'name',
        label: 'Channel',
        value: ({ channel }) => channel.name,
        visibility: 'required',
        searchable: true,
        sortable: true,
    },
    {
        id: 'service',
        label: 'Service',
        value: ({ channel }) => channel.kind,
        cell: ({ channel }) => channelLabel(channel.kind),
        filter: { kind: 'multi', options: channelKinds },
        searchable: ({ channel }) => channelLabel(channel.kind),
        sortable: true,
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'status',
        label: 'Status',
        value: condition,
        cell: (row) => (
            <div className="min-w-0">
                <Status value={condition(row)} />
                {row.channel.enabled && row.channel.last_error && (
                    <p className="mt-0.5 max-w-prose text-xs wrap-anywhere text-fg-muted">{row.channel.last_error}</p>
                )}
            </div>
        ),
        filter: {
            kind: 'multi',
            options: ['failed', 'ok', 'on', 'off'].map((value) => ({ value, label: statusLabel(value) })),
        },
        mobile: 'secondary',
    },
    {
        id: 'events',
        label: 'Told about',
        value: ({ channel }) => channel.events,
        cell: ({ channel }) =>
            channel.events.length === notificationKinds.length
                ? 'Everything'
                : notificationKinds
                      .filter(({ value }) => channel.events.includes(value))
                      .map(({ label }) => label)
                      .join(', '),
        filter: { kind: 'multi', options: notificationKinds },
    },
    {
        id: 'sent',
        label: 'Last message',
        value: ({ channel }) => channel.last_sent_at,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
    },
    {
        id: 'address',
        label: 'Goes to',
        value: ({ channel }) => channel.address,
        mono: true,
        searchable: true,
        visibility: 'optIn',
    },
    {
        id: 'created',
        label: 'Added',
        value: ({ channel }) => channel.created_at,
        filter: { kind: 'date' },
        sortable: true,
        nowrap: true,
        visibility: 'optIn',
    },
];

export default function Notifications({ channels }: { channels: ChannelRow[] }) {
    const [adding, setAdding] = useState(false);
    // The row stays while its dialog fades out, or the dialog would empty and shrink first.
    const [edited, setEdited] = useState<ChannelRow | null>(null);
    const [editing, setEditing] = useState(false);
    const edit = (row: ChannelRow) => {
        setEdited(row);
        setEditing(true);
    };
    const [testing, setTesting] = useState<string[]>([]);
    const add = (
        <Button type="button" onClick={() => setAdding(true)}>
            Add channel
        </Button>
    );

    const test = ({ channel: { uuid } }: ChannelRow) =>
        router.post(
            `/settings/notification-channels/${uuid}/tests`,
            {},
            {
                preserveScroll: true,
                async: true,
                onStart: () => setTesting((current) => [...current, uuid]),
                onFinish: () => setTesting((current) => current.filter((busy) => busy !== uuid)),
            },
        );
    const turn = ({ channel, server, chat_id, thread_id }: ChannelRow, enabled: boolean) =>
        router.put(
            `/settings/notification-channels/${channel.uuid}`,
            {
                name: channel.name,
                kind: channel.kind,
                events: channel.events,
                url: server,
                chat_id,
                thread_id,
                enabled,
            },
            { preserveScroll: true },
        );

    return (
        <AppLayout title="Notifications">
            <PageHeader
                icon="settings"
                title="Notifications"
                description="Where the hub sends word when something breaks, and when it works again. Messages name servers and services and quote the error."
                actions={channels.length > 0 && add}
            />
            <SettingsTabs />
            <DataList
                id="notification-channels"
                label="Notification channels"
                noun={['channel', 'channels']}
                rowId={({ channel }) => channel.uuid}
                columns={columns}
                initial={{ sort: [{ id: 'name', desc: false }] }}
                source={{ kind: 'client', rows: channels }}
                pending={({ channel }) => (testing.includes(channel.uuid) ? 'checking' : null)}
                actions={(row) => {
                    const lost = row.readable ? null : 'Enter its address again first: open Edit.';
                    return {
                        primary: { label: 'Send test', icon: 'activity', onSelect: () => test(row), reason: lost },
                        menu: [
                            { label: 'Edit', icon: 'note', onSelect: () => edit(row) },
                            row.channel.enabled
                                ? { label: 'Turn off', icon: 'close', onSelect: () => turn(row, false), reason: lost }
                                : { label: 'Turn on', icon: 'check', onSelect: () => turn(row, true), reason: lost },
                            {
                                label: 'Remove',
                                icon: 'delete',
                                danger: true,
                                confirm: `Remove ${row.channel.name}? The hub forgets its address and stops sending to it.`,
                                onSelect: () =>
                                    router.delete(`/settings/notification-channels/${row.channel.uuid}`, {
                                        preserveScroll: true,
                                    }),
                            },
                        ],
                    };
                }}
                empty={
                    <EmptyState icon="bell" title="Nobody hears of trouble yet">
                        <p>
                            The hub lists what goes wrong under the bell. Add ntfy, Telegram, Discord or a webhook to
                            hear of it while the hub is closed.
                        </p>
                        <div className="mt-4">{add}</div>
                    </EmptyState>
                }
            />

            <Dialog open={adding} onClose={() => setAdding(false)} title="Add channel">
                <ChannelForm onClose={() => setAdding(false)} />
            </Dialog>
            <Dialog
                open={editing}
                onClose={() => setEditing(false)}
                title={`Edit ${edited?.channel.name ?? ''}`}
                description={edited && channelLabel(edited.channel.kind)}
            >
                {edited && <ChannelForm key={edited.channel.uuid} row={edited} onClose={() => setEditing(false)} />}
            </Dialog>
        </AppLayout>
    );
}
