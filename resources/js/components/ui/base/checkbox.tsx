import { Checkbox as CheckboxPrimitive } from '@base-ui/react/checkbox';

import Icon from '@/components/ui/Icon';
import { cn } from '@/lib/utils';

/** Headless UI's checkbox: a tinted square with an inset ring that fills with the inverted text colour when ticked, like shadcn's. `indeterminate`, for some of several, fills it with a dash. */
function Checkbox({ className, ...props }: CheckboxPrimitive.Root.Props) {
    return (
        <CheckboxPrimitive.Root
            data-slot="checkbox"
            className={cn(
                'relative inline-flex size-5 shrink-0 items-center justify-center rounded-md bg-surface-2 align-[-0.3em] ring-1 ring-control-edge ring-inset transition-[color,background-color] duration-(--motion-fast) data-checked:bg-inverse data-checked:text-inverse-fg data-checked:ring-transparent data-indeterminate:bg-inverse data-indeterminate:text-inverse-fg data-indeterminate:ring-transparent data-disabled:cursor-not-allowed data-disabled:opacity-50 pointer-coarse:size-6',
                className,
            )}
            {...props}
        >
            <CheckboxPrimitive.Indicator data-slot="checkbox-indicator" className="group flex">
                <Icon name="check" size={14} className="group-data-indeterminate:hidden" />
                <span className="hidden h-0.5 w-2.5 rounded-full bg-current group-data-indeterminate:block" />
            </CheckboxPrimitive.Indicator>
        </CheckboxPrimitive.Root>
    );
}

export { Checkbox };
