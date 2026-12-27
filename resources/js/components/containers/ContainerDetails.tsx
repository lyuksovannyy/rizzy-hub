import type { ReactNode } from 'react';

import { Link } from '@inertiajs/react';
import Time from '@/components/ui/Time';
import { volumePath } from '@/lib/volumeFiles';
import type { Container, Machine } from '@/types/containers';

/** Quotes an argument the way a person would type it. */
const word = (text: string) => (/^[\w@%+=:,./-]+$/.test(text) ? text : `'${text.replaceAll("'", `'\\''`)}'`);

const policies: Record<string, string> = {
    no: 'Never',
    always: 'Always',
    'unless-stopped': 'Unless stopped',
    'on-failure': 'After a failure',
};

function Line({ label, children }: { label: string; children: ReactNode }) {
    return (
        <div className="grid gap-x-4 gap-y-0.5 sm:grid-cols-[7rem_minmax(0,1fr)]">
            <dt className="text-fg-muted">{label}</dt>
            <dd className="min-w-0 wrap-anywhere">{children}</dd>
        </div>
    );
}

/** What `inspect` knows that helps to run it, under a container's row. */
export default function ContainerDetails({ container, machine }: { container: Container; machine: Machine }) {
    const { mounts, networks, env, ports } = container;

    return (
        <dl className="space-y-2 text-sm md:pl-11">
            {container.error && (
                <Line label="Error">
                    <span className="text-danger">{container.error}</span>
                </Line>
            )}
            {container.health && (
                <Line label="Health check">
                    <span className="capitalize">{container.health}</span>
                    {container.health_output && (
                        <span className="block font-mono text-xs/5 whitespace-pre-wrap text-fg-muted">
                            {container.health_output}
                        </span>
                    )}
                </Line>
            )}
            {container.started && (
                <Line label="Started">
                    <Time value={container.started} />
                </Line>
            )}
            {container.finished && !['running', 'starting', 'unhealthy'].includes(container.status) && (
                <Line label="Ended">
                    <Time value={container.finished} />, exit code {container.exit_code}
                </Line>
            )}
            <Line label="Restarts">
                {policies[container.restart_policy] ?? container.restart_policy}
                {container.restarts > 0 && `, ${container.restarts} so far`}
            </Line>
            {container.command.length > 0 && (
                <Line label="Command">
                    <code className="font-mono text-xs/5">{container.command.map(word).join(' ')}</code>
                </Line>
            )}
            {ports.length > 0 && (
                <Line label="Ports">
                    <ul className="font-mono text-xs/5">
                        {ports.map((port) => (
                            <li key={port}>{port}</li>
                        ))}
                    </ul>
                </Line>
            )}
            {networks.length > 0 && (
                <Line label="Networks">
                    <ul className="font-mono text-xs/5">
                        {networks.map((network) => (
                            <li key={network.name}>
                                {network.name}
                                {network.address && <span className="text-fg-muted"> {network.address}</span>}
                            </li>
                        ))}
                    </ul>
                </Line>
            )}
            {mounts.length > 0 && (
                <Line label="Mounts">
                    <ul className="font-mono text-xs/5">
                        {mounts.map((mount) => (
                            <li key={mount.target}>
                                {mount.kind === 'volume' ? (
                                    <Link
                                        href={
                                            // The hub's own volumes are listed, never opened.
                                            container.owner?.kind === 'hub'
                                                ? `/volumes?volumes.q=${encodeURIComponent(mount.source)}`
                                                : `${volumePath(machine, mount.source)}/files`
                                        }
                                        className="hover:underline"
                                    >
                                        {mount.source}
                                    </Link>
                                ) : (
                                    mount.source || mount.kind
                                )}{' '}
                                <span className="text-fg-muted">
                                    on {mount.target}
                                    {mount.read_only && ', read only'}
                                </span>
                            </li>
                        ))}
                    </ul>
                </Line>
            )}
            {env.length > 0 && (
                <Line label="Environment">
                    <span className="font-mono text-xs/5">{env.join(', ')}</span>
                    <span className="block text-xs/5 text-fg-muted">Names only. The values stay on the machine.</span>
                </Line>
            )}
            <Line label="Image ID">
                <span className="font-mono text-xs/5">{container.image_id.slice(0, 12)}</span>
            </Line>
        </dl>
    );
}
