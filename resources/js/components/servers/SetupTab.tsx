import type { ReactNode } from 'react';

import CheckList, { needsSetup } from '@/components/servers/CheckList';
import Button from '@/components/ui/Button';
import CopyBlock from '@/components/ui/CopyBlock';
import Reason from '@/components/ui/Reason';
import Status from '@/components/ui/Status';
import { confirm } from '@/lib/confirm';
import type { Preflight, Server } from '@/types';

export type ServerTask = 'checks' | 'setups' | 'wireguard' | 'restores';

/** The three steps that make a machine ready, one after the other, and the way back after replacing it. */
export default function SetupTab({
    server,
    preflight,
    restorable,
    running,
    onRun,
    wireguard,
}: {
    server: Server;
    preflight: Preflight | null;
    /** Names of what has a backup to restore. */
    restorable: string[];
    /** What was asked of the server and hasn't answered yet. */
    running: ServerTask | null;
    onRun: (task: ServerTask) => void;
    wireguard: ReactNode;
}) {
    const reached = server.status === 'ready' || server.status === 'needs-attention';
    const fixable = needsSetup(preflight);
    const authorize = `mkdir -p ~/.ssh && echo '${server.public_key}' >> ~/.ssh/authorized_keys && chmod 600 ~/.ssh/authorized_keys`;

    return (
        <>
            <section className="card space-y-3">
                <div className="flex flex-wrap items-center gap-3">
                    <h2 className="text-base font-medium">1. Let the hub in</h2>
                    {reached && (
                        <span className="ml-auto text-sm">
                            <Status value="connected" />
                        </span>
                    )}
                </div>
                <p className="max-w-prose text-sm text-fg-muted">
                    Run this once on the server as <code>{server.username}</code>. It lets this hub&apos;s own key sign
                    in as that user, and nothing else.
                </p>
                <CopyBlock text={authorize} />
                {server.local && (
                    <>
                        <p className="max-w-prose text-sm text-fg-muted">
                            This is the machine the hub runs on. The hub still talks to it over SSH, at{' '}
                            <code>{server.host}</code>, because from inside its container it can&apos;t reach the
                            host&apos;s systemd any other way. If no SSH server runs here yet, start one once as root
                            (on Debian and Ubuntu the unit is <code>ssh</code>):
                        </p>
                        <CopyBlock text="sudo systemctl enable --now sshd" />
                        <p className="max-w-prose text-xs text-fg-muted">
                            That opens port 22 on your network too, so allow keys only (PasswordAuthentication no). If
                            the check can&apos;t connect, set the real address to this machine&apos;s LAN IP.
                        </p>
                    </>
                )}
            </section>

            <section className="card space-y-3">
                <div className="flex flex-wrap items-center gap-3">
                    <h2 className="text-base font-medium">2. Check it</h2>
                    <span className="text-sm">
                        <Status value={running === 'checks' ? 'checking' : server.status} kind="server" />
                    </span>
                    <div className="ml-auto flex flex-wrap gap-2">
                        <Button
                            type="button"
                            variant={fixable || server.status === 'ready' ? 'ghost' : 'primary'}
                            disabled={running !== null}
                            onClick={() => onRun('checks')}
                        >
                            {running === 'checks' ? 'Checking…' : 'Check server'}
                        </Button>
                        {fixable && (
                            <Button type="button" disabled={running !== null} onClick={() => onRun('setups')}>
                                {running === 'setups' ? 'Setting up…' : 'Set up'}
                            </Button>
                        )}
                    </div>
                </div>
                <p className="max-w-prose text-sm text-fg-muted">
                    {server.runtime === 'docker'
                        ? 'The check only reads. The hub drives Docker as this user and never installs packages, touches sshd or firewalls, or uses sudo.'
                        : 'The check only reads. Set up turns on the Podman socket, restart on boot, lingering and the Quadlet folder for this user. It never installs packages, touches sshd or firewalls, or uses sudo.'}{' '}
                    Anything that needs root shows the command for you to run.
                </p>
                {preflight && <CheckList preflight={preflight} server={server} />}
            </section>

            {wireguard}

            <Restore server={server} restorable={restorable} running={running} onRun={onRun} />
        </>
    );
}

function Restore({
    server,
    restorable,
    running,
    onRun,
}: {
    server: Server;
    restorable: string[];
    running: ServerTask | null;
    onRun: (task: ServerTask) => void;
}) {
    const nothing = restorable.length === 0 ? 'Nothing on this server has a finished backup.' : null;
    const restore = async () => {
        const question = `Restore the newest backup of ${restorable.join(', ')} onto ${server.name}? Their current volumes there are overwritten.`;
        if (await confirm(question, { action: 'Restore all' })) onRun('restores');
    };

    return (
        <section className="card space-y-3">
            <div className="flex flex-wrap items-center gap-3">
                <h2 className="text-base font-medium">Restore after replacing the machine</h2>
                <Button
                    type="button"
                    variant="danger"
                    className="ml-auto"
                    disabled={running !== null}
                    reason={nothing}
                    onClick={() => void restore()}
                >
                    {running === 'restores' ? 'Starting…' : 'Restore all'}
                </Button>
            </div>
            <p className="max-w-prose text-sm text-fg-muted">
                Once the new machine is checked and on WireGuard, this overwrites the volumes there with the newest
                backup{nothing ? '' : ` of ${restorable.join(', ')}`} and deploys everything again.
            </p>
            <Reason>{nothing}</Reason>
        </section>
    );
}
