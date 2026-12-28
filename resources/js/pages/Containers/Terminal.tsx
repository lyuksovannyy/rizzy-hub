import { useState } from 'react';

import ContainerName from '@/components/containers/ContainerName';
import OwnerName from '@/components/containers/OwnerName';
import { machineName } from '@/components/containers/fleet';

import Button from '@/components/ui/Button';
import PageHeader from '@/components/ui/PageHeader';
import WebTerminal from '@/components/WebTerminal';
import type { TerminalState } from '@/components/WebTerminal';
import AppLayout from '@/layouts/AppLayout';
import { shownName } from '@/lib/containers';
import type { Machine, Owner } from '@/types/containers';
import type { Display } from '@/types/look';

const states: Record<TerminalState, string> = {
    connecting: 'Connecting…',
    open: 'Connected',
    closed: 'Closed',
};

export default function ContainerTerminal({
    machine,
    name,
    display,
    owner,
}: {
    machine: Machine;
    name: string;
    /** Missing until its machine answered, for a container the hub did not deploy. */
    display?: Display | null;
    owner: Owner | null;
}) {
    const shown = shownName(name, display);
    const path = `/containers/${machine.id}/${encodeURIComponent(name)}`;
    const [state, setState] = useState<TerminalState>('connecting');
    const [attempt, setAttempt] = useState(0);

    return (
        <AppLayout title={`${shown} shell`} crumbs={[{ label: shown }, { label: 'Shell' }]}>
            <PageHeader
                icon="code"
                title="Shell"
                description={
                    <span className="wrap-anywhere">
                        <ContainerName name={name} display={display} lines="one" />
                        {shown !== name && <span className="font-mono text-xs"> {name}</span>} on {machineName(machine)}
                        {owner && (
                            <>
                                , part of <OwnerName owner={owner} />
                            </>
                        )}
                        . <span role="status">{states[state]}.</span> Leaving this page ends the shell and what runs in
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
                label={`Shell in ${shown}`}
                attempt={attempt}
                onState={setState}
            />
        </AppLayout>
    );
}
