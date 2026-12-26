import { useState } from 'react';

import Button from '@/components/ui/Button';
import PageHeader from '@/components/ui/PageHeader';
import { statusLabel } from '@/components/ui/Status';
import WebTerminal from '@/components/WebTerminal';
import type { TerminalState } from '@/components/WebTerminal';
import AppLayout from '@/layouts/AppLayout';
import type { Server } from '@/types';

export default function ServerTerminal({ server, tmux }: { server: Server; tmux: boolean | null }) {
    const [status, setStatus] = useState<TerminalState>('connecting');
    const [attempt, setAttempt] = useState(0);

    return (
        <AppLayout
            title={`${server.name} terminal`}
            crumbs={[{ label: server.name, href: `/servers/${server.uuid}` }, { label: 'Terminal' }]}
        >
            <PageHeader
                icon="code"
                title="Terminal"
                description={
                    <>
                        <span className="font-mono">
                            {server.username}@{server.host}
                        </span>
                        ,{' '}
                        <span role="status">
                            {status !== 'open'
                                ? statusLabel(status)
                                : tmux
                                  ? 'Connected, tmux session "rizzy"'
                                  : 'Connected'}
                        </span>
                    </>
                }
                actions={
                    status === 'closed' && (
                        <Button type="button" onClick={() => setAttempt((n) => n + 1)}>
                            Reconnect
                        </Button>
                    )
                }
            />
            {tmux === false && (
                <p className="max-w-prose text-sm text-warning">
                    tmux isn&apos;t installed on this server, so the shell ends when you close this tab. Check server on
                    the server page shows the command that installs it.
                </p>
            )}
            <WebTerminal
                socket={`/servers/${server.uuid}/terminal/socket`}
                label={`Terminal on ${server.name}`}
                attempt={attempt}
                onState={setStatus}
            />
        </AppLayout>
    );
}
