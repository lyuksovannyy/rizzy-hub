import { router } from '@inertiajs/react';
import { useState } from 'react';

import ConnectionList from '@/components/sso/ConnectionList';
import { isMoving, isWireable, whoGetsIn } from '@/components/sso/connections';
import Outposts from '@/components/sso/Outposts';
import RefusedMachines from '@/components/sso/RefusedMachines';
import SetupCard, { isSettingUp } from '@/components/sso/SetupCard';
import SetupDialog from '@/components/sso/SetupDialog';
import Button from '@/components/ui/Button';
import EmptyState from '@/components/ui/EmptyState';
import PageHeader from '@/components/ui/PageHeader';
import AppLayout from '@/layouts/AppLayout';
import { useFollow } from '@/lib/useFollow';
import type { OutpostOverview } from '@/types/outposts';
import type { AdminDefaults, Connection, NextStep, Provider, ProxyOption, SetupHost } from '@/types/sso';

/** Authentik's setup, and everything that signs in through it. */
export default function SsoShow({
    providers,
    connections,
    wiring_runs,
    passwords_off,
    hosts,
    proxies,
    admin,
    outposts,
    next_steps,
}: {
    providers: Provider[];
    connections: Connection[];
    wiring_runs: boolean;
    /** Password logins to the hub are turned off. */
    passwords_off: boolean;
    hosts: SetupHost[];
    proxies: ProxyOption[];
    admin: AdminDefaults;
    outposts: OutpostOverview | null;
    next_steps?: Record<string, NextStep>;
}) {
    const [settingUp, setSettingUp] = useState(false);
    const [starting, setStarting] = useState(false);
    useFollow(wiring_runs || providers.some((provider) => isSettingUp(provider.setup)), [
        'providers',
        'connections',
        'wiring_runs',
    ]);
    const ready = providers.find((provider) => provider.setup.state === 'ready');
    const moving = connections.filter(isMoving);
    const wireable = connections.filter(isWireable);
    const noPlace = hosts.every((host) => host.problem);

    const wireAll = () =>
        router.post(
            `/sso/${ready?.uuid}/wirings`,
            {},
            { preserveScroll: true, onStart: () => setStarting(true), onFinish: () => setStarting(false) },
        );

    return (
        <AppLayout title="Single sign-on" crumbs={[{ label: 'Single sign-on' }]}>
            <PageHeader
                icon="sso"
                title="Single sign-on"
                description="One account for the hub, your apps and their domains, through Authentik."
                actions={
                    ready &&
                    !wiring_runs &&
                    wireable.length > 0 && (
                        <Button type="button" icon="sso" disabled={starting} onClick={wireAll}>
                            {starting ? 'Starting…' : 'Connect everything'}
                        </Button>
                    )
                }
            />

            {providers.length === 0 && (
                <>
                    <EmptyState icon="sso" title="Authentik isn't set up">
                        <p>
                            {noPlace
                                ? 'No machine can run Authentik right now.'
                                : 'Set it up once, and everything in the list below signs in through it, without a secret to copy.'}
                        </p>
                        {noPlace && (
                            <div className="mt-4">
                                <RefusedMachines hosts={hosts} linked />
                            </div>
                        )}
                        {!noPlace && (
                            <Button
                                id="set-up-authentik"
                                type="button"
                                icon="sso"
                                className="mt-4"
                                onClick={() => setSettingUp(true)}
                            >
                                Set up Authentik
                            </Button>
                        )}
                    </EmptyState>
                    <SetupDialog
                        hosts={hosts}
                        proxies={proxies}
                        admin={admin}
                        open={settingUp}
                        onClose={() => setSettingUp(false)}
                    />
                </>
            )}
            {providers.map((provider) => (
                <SetupCard
                    key={provider.uuid}
                    provider={provider}
                    admin={admin}
                    nextStep={next_steps?.[provider.uuid]}
                    passwordsOff={passwords_off}
                />
            ))}

            <section className="space-y-3" aria-labelledby="connections">
                <div className="space-y-1">
                    <h2 id="connections" className="text-base font-medium">
                        Connections
                    </h2>
                    <p className="max-w-prose text-sm text-fg-muted" role="status">
                        {wiring_runs
                            ? `${moving.length > 0 ? `${moving.length} left to connect` : 'About to connect everything'}, one after the other. It goes on when you leave this page.`
                            : ready
                              ? whoGetsIn(connections)
                              : 'These are connected once Authentik’s setup is ready.'}
                    </p>
                </div>
                <ConnectionList connections={connections} />
            </section>
            <Outposts outposts={outposts} />
        </AppLayout>
    );
}
