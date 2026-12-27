import { usePage } from '@inertiajs/react';

import EntityName from '@/components/ui/EntityName';
import type { Machine, ThisMachine } from '@/types/inventories';

/** What the hub's own machine is called wherever a server's name would stand. */
export const THIS_MACHINE = 'This machine';

export const machineName = (server: Machine) => server?.name ?? THIS_MACHINE;

/**
 * The machine something runs on, as its owner made it look, linked to its page when it has one. The
 * hub's own keeps the name that lists filter and group by, in the look the page sent as `this_machine`.
 */
export default function MachineName({ server }: { server: Machine }) {
    const { this_machine } = usePage<{ this_machine?: ThisMachine }>().props;

    return server ? (
        <EntityName name={server.name} look={server} fallback="servers" href={`/servers/${server.uuid}`} />
    ) : (
        <span title={this_machine?.name}>
            <EntityName name={THIS_MACHINE} look={this_machine} fallback="servers" />
        </span>
    );
}
