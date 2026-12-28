import { useState } from 'react';

import OwnerName from '@/components/containers/OwnerName';
import { machineName } from '@/components/containers/fleet';
import Button from '@/components/ui/Button';
import PageHeader from '@/components/ui/PageHeader';
import WebTerminal from '@/components/WebTerminal';
import type { TerminalState } from '@/components/WebTerminal';
import AppLayout from '@/layouts/AppLayout';
import { filesUrl, volumeName, volumePath } from '@/lib/volumeFiles';
import type { Machine, Owner } from '@/types/containers';

const states: Record<TerminalState, string> = {
    connecting: 'Connecting…',
    open: 'Connected.',
    closed: 'Closed.',
};

export default function VolumeTerminal({
    machine,
    volume,
    owner,
    warnings = [],
}: {
    machine: Machine;
    volume: string;
    owner: Owner | null;
    /** What changing the files does to what runs on them; missing until its machine answered. */
    warnings?: string[];
}) {
    const base = volumePath(machine, volume);
    const [state, setState] = useState<TerminalState>('connecting');
    const [attempt, setAttempt] = useState(0);

    return (
        <AppLayout
            title={`${volume} terminal`}
            crumbs={[{ label: volumeName(volume, owner), href: filesUrl(base, '') }, { label: 'Terminal' }]}
        >
            <PageHeader
                icon="terminal"
                title="Terminal"
                description={
                    <span className="wrap-anywhere">
                        On the volume <span className="font-mono text-xs">{volume}</span> on {machineName(machine)}
                        {owner && (
                            <>
                                , part of <OwnerName owner={owner} />
                            </>
                        )}
                        . It runs in a container of its own that ends with this page.{' '}
                        <span role="status">{states[state]}</span>
                    </span>
                }
                actions={
                    <>
                        <Button variant="ghost" icon="folder" href={filesUrl(base, '')}>
                            Browse files
                        </Button>
                        {state === 'closed' && (
                            <Button type="button" onClick={() => setAttempt((n) => n + 1)}>
                                Open a new terminal
                            </Button>
                        )}
                    </>
                }
            />
            {warnings.map((warning) => (
                <p key={warning} className="max-w-prose text-sm text-warning">
                    {warning}
                </p>
            ))}
            <WebTerminal
                socket={`${base}/terminal/socket`}
                label={`Terminal on ${volume}`}
                attempt={attempt}
                onState={setState}
            />
        </AppLayout>
    );
}
