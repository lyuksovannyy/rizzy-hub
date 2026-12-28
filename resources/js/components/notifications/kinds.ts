import type { ChannelKind, NotificationKind } from '@/types/notifications';

/** What a notification can be about, the most urgent first, and when the hub sends one. */
export const notificationKinds: { value: NotificationKind; label: string; when: string }[] = [
    { value: 'servers', label: 'Servers', when: 'A server or its container engine stops answering' },
    { value: 'containers', label: 'Containers', when: 'One that should run is down, unhealthy or keeps restarting' },
    { value: 'disks', label: 'Disks', when: 'A disk is 90% full' },
    {
        value: 'backups',
        label: 'Backups',
        when: 'One fails, is missed, gets too old or lacks a copy, or a destination stops answering',
    },
    { value: 'deploys', label: 'Deploys', when: 'A deploy, stop, restore or removal fails' },
    { value: 'certificates', label: 'Certificates', when: 'One ends within 14 days and was not renewed' },
];

export const channelKinds: { value: ChannelKind; label: string }[] = [
    { value: 'ntfy', label: 'ntfy' },
    { value: 'telegram', label: 'Telegram' },
    { value: 'discord', label: 'Discord' },
    { value: 'webhook', label: 'Webhook' },
];

export const kindLabel = (kind: NotificationKind) =>
    notificationKinds.find((known) => known.value === kind)?.label ?? kind;

export const channelLabel = (kind: ChannelKind) => channelKinds.find((known) => known.value === kind)?.label ?? kind;
