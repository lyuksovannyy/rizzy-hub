import { Form } from '@inertiajs/react';
import { useState } from 'react';

import Field from '@/components/Field';
import { channelKinds, notificationKinds } from '@/components/notifications/kinds';
import { Checkbox } from '@/components/ui/base/checkbox';
import Button from '@/components/ui/Button';
import Reason from '@/components/ui/Reason';
import SelectField from '@/components/ui/SelectField';
import type { ChannelKind, ChannelRow } from '@/types/notifications';

const hints: Record<ChannelKind, string> = {
    ntfy: 'Anyone who knows a topic on a public server can read it, so pick one nobody guesses.',
    telegram: 'Create a bot with @BotFather, then write to it once: a bot can’t start a chat.',
    discord: 'In Discord: channel settings, Integrations, Webhooks, Copy webhook URL.',
    webhook: 'The hub sends a JSON POST with id, kind, status, title, body, url and created_at.',
};

/** The fields each service shows its own errors under. */
const fields: Record<ChannelKind, string[]> = {
    ntfy: ['url', 'topic', 'token'],
    telegram: ['token', 'chat_id', 'thread_id'],
    discord: ['url'],
    webhook: ['url', 'token'],
};

/** Adds a channel, or edits the one given. What opens a channel is never sent back to the page. */
export default function ChannelForm({ row, onClose }: { row?: ChannelRow; onClose: () => void }) {
    const channel = row?.channel;
    const [kind, setKind] = useState<ChannelKind>(channel?.kind ?? 'ntfy');
    const [events, setEvents] = useState<string[]>(channel?.events ?? notificationKinds.map(({ value }) => value));
    const keeps = channel !== undefined && row?.readable === true;
    const secret = (label: string, optional = false) =>
        keeps ? `${label} (leave empty to keep it)` : optional ? `${label} (optional)` : label;

    return (
        <Form
            action={channel ? `/settings/notification-channels/${channel.uuid}` : '/settings/notification-channels'}
            method={channel ? 'put' : 'post'}
            transform={(data) => ({ ...data, kind, events, enabled: channel?.enabled ?? true })}
            onSuccess={onClose}
            options={{ preserveScroll: true }}
            className="space-y-3"
        >
            {({ errors, processing }) => (
                <>
                    {channel && !row?.readable && (
                        <Reason>
                            The hub can no longer read this channel&apos;s address, because APP_KEY has changed. Enter
                            it again.
                        </Reason>
                    )}
                    {!channel && (
                        <SelectField
                            label="Service"
                            data-autofocus
                            value={kind}
                            options={channelKinds}
                            onChange={(event) => setKind(event.target.value as ChannelKind)}
                            error={errors.kind}
                        />
                    )}
                    <Field
                        label="Name"
                        name="name"
                        placeholder="My phone"
                        maxLength={100}
                        defaultValue={channel?.name}
                        error={errors.name}
                    />
                    <div key={kind} className="space-y-3">
                        {kind === 'ntfy' && (
                            <>
                                <Field
                                    label="Server"
                                    name="url"
                                    type="url"
                                    defaultValue={row?.server ?? 'https://ntfy.sh'}
                                    error={errors.url}
                                />
                                <Field
                                    label={secret('Topic')}
                                    name="topic"
                                    autoComplete="off"
                                    placeholder="hub-x7Kq2v"
                                    error={errors.topic}
                                />
                                <Field
                                    label={secret('Access token', true)}
                                    name="token"
                                    type="password"
                                    autoComplete="off"
                                    error={errors.token}
                                />
                            </>
                        )}
                        {kind === 'telegram' && (
                            <>
                                <Field
                                    label={secret('Bot token')}
                                    name="token"
                                    type="password"
                                    autoComplete="off"
                                    error={errors.token}
                                />
                                <Field
                                    label="Chat ID"
                                    name="chat_id"
                                    placeholder="123456789"
                                    defaultValue={row?.chat_id ?? ''}
                                    error={errors.chat_id}
                                />
                                <Field
                                    label="Topic ID (optional)"
                                    name="thread_id"
                                    inputMode="numeric"
                                    defaultValue={row?.thread_id ?? ''}
                                    error={errors.thread_id}
                                />
                            </>
                        )}
                        {kind === 'discord' && (
                            <Field
                                label={secret('Webhook URL')}
                                name="url"
                                type="password"
                                autoComplete="off"
                                error={errors.url}
                            />
                        )}
                        {kind === 'webhook' && (
                            <>
                                <Field
                                    label={secret('Address')}
                                    name="url"
                                    type="url"
                                    autoComplete="off"
                                    placeholder="https://n8n.example.com/webhook/hub"
                                    error={errors.url}
                                />
                                <Field
                                    label={secret('Bearer token', true)}
                                    name="token"
                                    type="password"
                                    autoComplete="off"
                                    error={errors.token}
                                />
                            </>
                        )}
                        <p className="text-xs text-fg-muted">{hints[kind]}</p>
                    </div>
                    <fieldset>
                        <legend className="label">Tell it about</legend>
                        <div className="space-y-2">
                            {notificationKinds.map(({ value, label, when }) => (
                                <label key={value} className="flex items-start gap-2 text-sm">
                                    <Checkbox
                                        checked={events.includes(value)}
                                        onCheckedChange={(checked) =>
                                            setEvents((current) =>
                                                checked
                                                    ? [...current, value]
                                                    : current.filter((wanted) => wanted !== value),
                                            )
                                        }
                                    />
                                    <span className="min-w-0">
                                        {label}
                                        <span className="block text-xs text-fg-muted">{when}</span>
                                    </span>
                                </label>
                            ))}
                        </div>
                        {errors.events && (
                            <p role="alert" className="error">
                                {errors.events}
                            </p>
                        )}
                    </fieldset>
                    {Object.entries(errors)
                        .filter(([field]) => !['name', 'events', ...fields[kind]].includes(field))
                        .filter(([field]) => channel || field !== 'kind')
                        .map(([field, error]) => (
                            <p key={field} role="alert" className="error">
                                {error}
                            </p>
                        ))}
                    <div className="flex justify-end gap-2">
                        <Button type="button" variant="ghost" onClick={onClose}>
                            Cancel
                        </Button>
                        <Button disabled={processing}>
                            {processing ? 'Saving…' : channel ? 'Save channel' : 'Add channel'}
                        </Button>
                    </div>
                </>
            )}
        </Form>
    );
}
