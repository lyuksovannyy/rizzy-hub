import { useEffect, useState } from 'react';

import { markRead } from '@/components/NotificationBell';
import ChannelList from '@/components/notifications/ChannelList';
import { kindLabel, notificationKinds } from '@/components/notifications/kinds';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import DataList from '@/components/ui/list/DataList';
import type { Column, ListGrouping } from '@/components/ui/list/DataList';
import PageHeader from '@/components/ui/PageHeader';
import Status, { statusLabel } from '@/components/ui/Status';
import Tabs, { TabPanel, useTab } from '@/components/ui/Tabs';
import Time from '@/components/ui/Time';
import AppLayout from '@/layouts/AppLayout';
import { dayLabel } from '@/lib/history';
import type { ChannelRow, NotificationRow } from '@/types/notifications';

/** Back to normal: there is no reason to give. */
const fine = ['connected', 'running', 'valid', 'ok'];

const columns: Column<NotificationRow>[] = [
    {
        id: 'title',
        label: 'What happened',
        value: (row) => row.title,
        visibility: 'required',
        searchable: (row) => `${row.title} ${row.body ?? ''}`,
        cell: (row) => (
            <>
                <span className={row.unread ? 'font-semibold' : undefined}>
                    {row.title}
                    {row.unread && <span className="sr-only"> (new)</span>}
                </span>
                {row.body && !fine.includes(row.status) && (
                    // An inline block, which the underline of the name's link leaves out.
                    <span className="inline-block w-full align-top text-xs font-normal text-fg-muted">
                        <span className="line-clamp-1 wrap-anywhere" title={row.body}>
                            {row.body}
                        </span>
                    </span>
                )}
            </>
        ),
    },
    {
        id: 'status',
        label: 'Status',
        value: (row) => row.status,
        cell: (row) => <Status value={row.status} />,
        filter: {
            kind: 'multi',
            options: [
                'failed',
                'unreachable',
                'expired',
                'needs-attention',
                'partial',
                'unhealthy',
                'expiring',
                'warn',
                ...fine,
            ].map((value) => ({ value, label: statusLabel(value) })),
        },
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'when',
        label: 'When',
        value: (row) => row.created_at,
        filter: { kind: 'date' },
        sortable: true,
        mobile: 'secondary',
        nowrap: true,
    },
    {
        id: 'kind',
        label: 'About',
        value: (row) => row.kind,
        cell: (row) => kindLabel(row.kind),
        filter: { kind: 'multi', options: notificationKinds },
        nowrap: true,
    },
    {
        id: 'unread',
        label: 'New',
        value: (row) => row.unread,
        filter: { kind: 'boolean' },
        visibility: 'optIn',
    },
];

const groupingsFor = (rows: NotificationRow[]): ListGrouping<NotificationRow>[] => [
    {
        id: 'day',
        label: 'Day',
        key: (row) => row.day,
        // Spelled out so that the newest day comes first: they arrive in that order.
        groups: [...new Set(rows.map((row) => row.day))].map((day) => ({ key: day, label: dayLabel(day) })),
    },
    {
        id: 'kind',
        label: 'About',
        key: (row) => row.kind,
        groups: notificationKinds.map(({ value, label }) => ({ key: value, label })),
    },
];

const tabKeys = ['history', 'channels'] as const;

export default function NotificationsIndex({
    notifications,
    keptDays,
    channels,
}: {
    notifications: NotificationRow[];
    keptDays: number;
    channels: ChannelRow[];
}) {
    const [tab, setTab] = useTab(tabKeys, 'history');
    const [adding, setAdding] = useState(false);

    return (
        <AppLayout title="Notifications">
            <PageHeader
                icon="bell"
                title="Notifications"
                description="What broke, what works again, and where the hub tells you."
                actions={
                    // On both tabs, so that changing them moves nothing.
                    channels.length > 0 && (
                        <Button
                            type="button"
                            icon="add"
                            onClick={() => {
                                setTab('channels');
                                setAdding(true);
                            }}
                        >
                            Add channel
                        </Button>
                    )
                }
            />
            <Tabs
                label="Notifications"
                tabs={[
                    { key: 'history', label: 'History', icon: 'clock' },
                    { key: 'channels', label: 'Channels', icon: 'bell', count: channels.length },
                ]}
                value={tab}
                onChange={setTab}
            >
                <TabPanel tab="history">
                    <History notifications={notifications} keptDays={keptDays} />
                </TabPanel>
                <TabPanel tab="channels">
                    <ChannelList channels={channels} adding={adding} onAdding={setAdding} />
                </TabPanel>
            </Tabs>
        </AppLayout>
    );
}

function History({ notifications, keptDays }: { notifications: NotificationRow[]; keptDays: number }) {
    const newest = notifications[0];

    // Read once they were on the screen; the rows keep their mark until the next visit.
    useEffect(() => {
        if (newest?.unread) {
            void markRead(newest.uuid);
        }
    }, [newest?.uuid, newest?.unread]);

    return (
        <div className="space-y-3">
            {notifications.length > 0 && (
                <p className="text-sm text-fg-muted">Kept for {keptDays} days, the newest 500 at most.</p>
            )}
            <DataList
                id="notifications"
                label="Notifications"
                noun={['notification', 'notifications']}
                rowId={(row) => row.uuid}
                columns={columns}
                groupings={groupingsFor(notifications)}
                initial={{ group: 'day', sort: [{ id: 'when', desc: true }] }}
                source={{ kind: 'client', rows: notifications }}
                href={(row) => row.path}
                expand={(row) => <Details row={row} />}
                empty={
                    <EmptyState icon="bell" title="Nothing has gone wrong yet">
                        The hub checks every server and its containers every five minutes, and says here when one stops
                        working, a disk fills up, or a deploy or backup fails.
                    </EmptyState>
                }
            />
        </div>
    );
}

function Details({ row }: { row: NotificationRow }) {
    return (
        <div className="space-y-3 text-sm">
            {row.body && <p className="max-w-prose wrap-anywhere">{row.body}</p>}
            {row.deliveries.length === 0 ? (
                <p className="text-fg-muted">Not sent anywhere: no channel was set up for this.</p>
            ) : (
                <ul className="space-y-1">
                    {row.deliveries.map((delivery, index) => (
                        <li key={index} className="flex flex-wrap items-baseline gap-x-2">
                            <span className="font-medium">{delivery.channel ?? 'Removed channel'}</span>
                            {delivery.sent_at ? (
                                <span className="text-fg-muted">
                                    sent <Time value={delivery.sent_at} />
                                </span>
                            ) : (
                                <span className="min-w-0 wrap-anywhere text-fg-muted">
                                    {delivery.attempts === 0
                                        ? 'not sent, because an earlier message did not arrive'
                                        : `not delivered after ${delivery.attempts} ${delivery.attempts === 1 ? 'try' : 'tries'}`}
                                    {delivery.error && `: ${delivery.error}`}
                                </span>
                            )}
                        </li>
                    ))}
                </ul>
            )}
        </div>
    );
}
