import { Form } from '@inertiajs/react';

import DialogActions from '@/components/network/DialogActions';
import type { Host } from '@/components/network/hosts';
import Dialog from '@/components/ui/Dialog';
import SelectField from '@/components/ui/SelectField';

/** An Authentik install that can stand in front of a host. */
export interface AuthentikInstall {
    uuid: string;
    name: string;
    project: string | null;
    /** Why nothing new can be connected to it. */
    blocked: string | null;
}

/** Why a host's sign-in can't be changed. */
export function guardReason(host: Host, installs: AuthentikInstall[]): string | null {
    if (host.protocol !== 'http') return 'Only HTTPS hosts can ask for a sign-in.';
    if (host.guard === 'open' && installs.length === 0) return 'Set up Authentik on the Single sign-on page first.';
    return null;
}

/** Puts Authentik's sign-in in front of a host, or takes it away. */
export default function GuardDialog({
    host,
    installs,
    onClose,
}: {
    /** Null while closed. */
    host: Host | null;
    installs: AuthentikInstall[];
    onClose: () => void;
}) {
    return (
        <Dialog
            open={host !== null}
            onClose={onClose}
            title="Change the sign-in"
            description={host && <span className="wrap-anywhere">What a visitor of {host.hostname} meets first.</span>}
        >
            {host && <GuardForm host={host} installs={installs} onClose={onClose} />}
        </Dialog>
    );
}

function GuardForm({ host, installs, onClose }: { host: Host; installs: AuthentikInstall[]; onClose: () => void }) {
    const lost = host.guard !== 'open' && !host.authentik;
    const blocked = installs.find((install) => install.blocked && install.uuid !== host.authentik)?.blocked;

    return (
        <Form
            action={`/service-domains/${host.uuid}/guard`}
            method="put"
            options={{ preserveScroll: true }}
            onSuccess={onClose}
            className="space-y-4"
        >
            {({ errors, processing }) => (
                <>
                    <SelectField
                        label="Sign-in"
                        name="authentik"
                        defaultValue={host.authentik ?? (lost ? 'gone' : '')}
                        options={[
                            // Not disabled: a disabled choice isn't sent, and nothing sent means no sign-in.
                            ...(lost ? [{ value: 'gone', label: 'Closed: its Authentik is gone' }] : []),
                            { value: '', label: 'None, whoever reaches it gets in' },
                            ...installs.map((install) => ({
                                value: install.uuid,
                                label: `${install.name}${install.project ? ` (${install.project})` : ''}${install.blocked ? ', not ready' : ''}`,
                                disabled: !!install.blocked && install.uuid !== host.authentik,
                            })),
                        ]}
                        hint={
                            blocked ??
                            'The proxy asks Authentik about every request. If Authentik is down, the host answers 503.'
                        }
                        error={errors.authentik}
                    />
                    <DialogActions onClose={onClose} processing={processing} label="Save sign-in" busyLabel="Saving…" />
                </>
            )}
        </Form>
    );
}
