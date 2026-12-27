import { Link } from '@inertiajs/react';

import Breakable from '@/components/ui/Breakable';
import EntityIcon from '@/components/ui/EntityIcon';
import type { IconFallback } from '@/components/ui/EntityIcon';
import type { Display } from '@/types/look';

/** A container by the name its Compose file gives it, with the raw one the logs and the engine use. */
export default function ContainerName({
    name,
    display,
    href,
    lines = 'two',
    fallback = 'containers',
}: {
    /** The raw name. */
    name: string;
    display?: Display | null;
    href?: string | null;
    /** `one` leaves the raw name to the hover text, where it is told elsewhere too. */
    lines?: 'two' | 'one';
    /** For a container without an icon: the brand of its engine or app, if there is one. */
    fallback?: IconFallback;
}) {
    const shown = display?.name || name;
    const renamed = shown !== name;
    const title = <Breakable>{shown}</Breakable>;

    return (
        <span className="inline-flex max-w-full min-w-0 gap-1.5" title={renamed && lines === 'one' ? name : undefined}>
            <span className="flex h-lh shrink-0 items-center">
                <EntityIcon icon={display?.icon} fallback={fallback} />
            </span>
            <span className="min-w-0 self-baseline">
                <span className={renamed ? undefined : 'font-mono'}>
                    {href ? (
                        <Link
                            href={href}
                            className="relative z-1 decoration-fg-subtle underline-offset-4 hover:underline"
                        >
                            {title}
                        </Link>
                    ) : (
                        title
                    )}
                </span>
                {renamed && lines === 'two' && (
                    <span className="block font-mono text-xs font-normal text-fg-muted">
                        <Breakable>{name}</Breakable>
                    </span>
                )}
            </span>
        </span>
    );
}
