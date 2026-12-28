import { usePage } from '@inertiajs/react';

import EntityName from '@/components/ui/EntityName';
import type { Machine, ThisMachine } from '@/types/inventories';
import type { Look } from '@/types/look';

/** The hub's own machine before it has a name, and what lists filter and group it by. */
export const THIS_MACHINE = 'This machine';

export const machineName = (server: Machine) => server?.name ?? THIS_MACHINE;

/** The hub's own machine, by the name it got once it was added as a server. */
export function OwnMachine({ name, look, href }: { name?: string; look?: Look | null; href?: string | null }) {
    const own = <EntityName name={name ?? THIS_MACHINE} look={look} fallback="servers" href={href} />;

    return name && name !== THIS_MACHINE ? (
        <span className="inline-flex max-w-full flex-wrap gap-x-1.5">
            {own}
            <span className="text-fg-muted">(this machine)</span>
        </span>
    ) : (
        own
    );
}

/**
 * The machine something runs on, as its owner made it look, linked to its page when it has one. The
 * page sends the name and look of the hub's own as `this_machine`.
 */
export default function MachineName({
    server,
    linked = true,
}: {
    server: Machine;
    /** Off where it stands inside a button, such as a group's header. */
    linked?: boolean;
}) {
    const { this_machine } = usePage<{ this_machine?: ThisMachine }>().props;

    return server ? (
        <EntityName
            name={server.name}
            look={server}
            fallback="servers"
            href={linked ? `/servers/${server.uuid}` : null}
        />
    ) : (
        <OwnMachine name={this_machine?.name} look={this_machine} />
    );
}
