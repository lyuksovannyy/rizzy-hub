import { Link } from '@inertiajs/react';

import Breakable from '@/components/ui/Breakable';
import type { Machine } from '@/types/inventories';

/** What the hub's own machine is called wherever a server's name would stand. */
export const THIS_MACHINE = 'This machine';

export const machineName = (server: Machine) => server?.name ?? THIS_MACHINE;

/** The machine something runs on, linked to its page when it has one. */
export default function MachineName({ server }: { server: Machine }) {
    return server ? (
        <Link href={`/servers/${server.uuid}`} className="hover:underline">
            <Breakable>{server.name}</Breakable>
        </Link>
    ) : (
        <span className="whitespace-nowrap">{THIS_MACHINE}</span>
    );
}
