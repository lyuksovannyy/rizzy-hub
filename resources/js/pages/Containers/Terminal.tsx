import { useState } from 'react';

import Button from '@/components/ui/Button';
import PageHeader from '@/components/ui/PageHeader';
import WebTerminal from '@/components/WebTerminal';
import type { TerminalState } from '@/components/WebTerminal';
import AppLayout from '@/layouts/AppLayout';
import type { Machine } from '@/types/containers';

const states: Record<TerminalState, string> = {
    connecting: 'Connecting…',
    open: 'Connected',
    closed: 'Closed',
};

export default function ContainerTerminal({ machine, name }: { machine: Machine; name: string }) {
    const path = `/containers/${machine.id}/${encodeURIComponent(name)}`;
    const [state, setState] = useState<TerminalState>('connecting');
    const [attempt, setAttempt] = useState(0);

    return (
        <AppLayout title={`${name} shell`} crumbs={[{ label: name }, { label: 'Shell' }]}>
            <PageHeader
                icon="code"
                title="Shell"
                description={
                    <span className="wrap-anywhere">
                        <span className="font-mono">{name}</span> on {machine.name}.{' '}
                        <span role="status">{states[state]}.</span> Leaving this page ends the shell and what runs in
                        it.
                    </span>
                }
                actions={
                    <>
                        {state === 'closed' && (
                            <Button type="button" onClick={() => setAttempt((n) => n + 1)}>
                                Open a new shell
                            </Button>
                        )}
                        <Button variant="ghost" icon="note" href={`${path}/logs`}>
                            Logs
                        </Button>
                    </>
                }
            />
            <WebTerminal
                socket={`${path}/terminal/socket`}
                label={`Shell in ${name}`}
                attempt={attempt}
                onState={setState}
            />
        </AppLayout>
    );
}
