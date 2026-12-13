import { usePage } from '@inertiajs/react';

import type { SharedProps } from '@/types';

export default function PanelName() {
    const { panelName } = usePage<SharedProps>().props.appearance;

    if (panelName) {
        return (
            <span className="block truncate" title={panelName}>
                {panelName}
            </span>
        );
    }

    return (
        <span>
            rizzy<span className="text-accent-ink">hub</span>
        </span>
    );
}
