import type { ReactNode } from 'react';

import CheckList from '@/components/servers/CheckList';
import Button from '@/components/ui/Button';
import CopyBlock from '@/components/ui/CopyBlock';
import Status from '@/components/ui/Status';
import type { Preflight, Server } from '@/types';

export type ServerTask = 'checks' | 'setups' | 'wireguard' | 'restores';

/** The three steps that make a machine ready, one after the other. */
export default function SetupTab({
    server,
    preflight,
    running,
    onRun,
    wireguard,
}: {
    server: Server;
    preflight: Preflight | null;
    /** What was asked of the server and hasn't answered yet. */
    running: ServerTask | null;
    onRun: (task: ServerTask) => void;
    wireguard: ReactNode;
}) {
    const reached = server.status === 'ready' || server.status === 'needs-attention';
    const fixable = preflight?.checks.some(
        ({ status, key }) => status !== 'ok' && ['linger', 'socket', 'restart', 'quadlet'].includes(key),
    );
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
                {preflight && <CheckList preflight={preflight} checkedAt={server.checked_at} />}
            </section>

            {wireguard}
        </>
    );
}
