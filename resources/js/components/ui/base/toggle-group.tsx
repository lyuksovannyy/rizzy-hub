import { Toggle as TogglePrimitive } from '@base-ui/react/toggle';
import { ToggleGroup as ToggleGroupPrimitive } from '@base-ui/react/toggle-group';

import { cn } from '@/lib/utils';

/** A tinted track of options; the pressed one is lifted like Headless UI's selected tab. */
function ToggleGroup({ className, ...props }: ToggleGroupPrimitive.Props) {
    return (
        <ToggleGroupPrimitive
            data-slot="toggle-group"
            className={cn(
                'inline-flex flex-wrap gap-1 rounded-lg bg-surface p-1 ring-1 ring-line ring-inset',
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
                'inline-flex items-center gap-2 rounded-md px-3 py-1 text-sm/6 font-semibold text-fg-muted transition-colors duration-(--motion-fast) hover:bg-surface hover:text-fg data-pressed:bg-surface-2 data-pressed:text-fg data-pressed:shadow-inner',
                className,
            )}
            {...props}
        />
    );
}

export { ToggleGroup, ToggleGroupItem };
