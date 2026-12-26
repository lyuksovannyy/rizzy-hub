import { Toggle as TogglePrimitive } from '@base-ui/react/toggle';
import { ToggleGroup as ToggleGroupPrimitive } from '@base-ui/react/toggle-group';

import { cn } from '@/lib/utils';

/** A tinted track of options; the pressed one is lifted like the selected tab. */
function ToggleGroup({ className, ...props }: ToggleGroupPrimitive.Props) {
    return (
        <ToggleGroupPrimitive
            data-slot="toggle-group"
            className={cn(
                'inline-flex flex-wrap gap-0.5 rounded-[calc(var(--radius)*1.25)] border border-line bg-surface p-1',
                className,
            )}
            {...props}
        />
    );
}

function ToggleGroupItem({ className, ...props }: TogglePrimitive.Props) {
    return (
        <TogglePrimitive
            data-slot="toggle-group-item"
            className={cn(
                'inline-flex items-center gap-2 rounded-md px-3 py-1 text-[0.8125rem]/6 font-medium text-fg-muted hover:text-fg active:bg-surface-2 active:duration-(--motion-exit) data-pressed:bg-surface-2 data-pressed:text-fg data-pressed:shadow-inner',
                className,
            )}
            {...props}
        />
    );
}

export { ToggleGroup, ToggleGroupItem };
