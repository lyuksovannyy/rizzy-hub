export type NotificationKind = 'servers' | 'disks' | 'containers' | 'certificates' | 'deploys' | 'backups';

export interface HubNotification {
    uuid: string;
    kind: NotificationKind;
    /** One of `ui/Status`'s words. */
    status: string;
    title: string;
    body: string | null;
    /** The hub's page about it. */
    path: string | null;
    created_at: string;
    unread: boolean;
}

export interface NotificationRow extends HubNotification {
    /** The day it came, in the hub's time zone. */
    day: string;
    deliveries: Delivery[];
}

/** One notification on its way to one channel. */
export interface Delivery {
    channel: string | null;
    sent_at: string | null;
    attempts: number;
    error: string | null;
}

export type ChannelKind = 'ntfy' | 'telegram' | 'discord' | 'webhook';

export interface NotificationChannel {
    uuid: string;
    name: string;
    kind: ChannelKind;
    /** The part of the address that is no secret. */
    address: string;
    events: NotificationKind[];
    enabled: boolean;
    last_sent_at: string | null;
    last_error: string | null;
    created_at: string;
}

export interface ChannelRow {
    channel: NotificationChannel;
    /** False once APP_KEY changed: its address and tokens have to be typed again. */
    readable: boolean;
    server: string | null;
    chat_id: string | null;
    thread_id: number | null;
}
