import { Checkbox as CheckboxPrimitive } from '@base-ui/react/checkbox';

import Icon from '@/components/ui/Icon';
import { cn } from '@/lib/utils';

/** Headless UI's checkbox: a tinted square with an inset ring that fills with the inverted text colour when ticked, like shadcn's. */
function Checkbox({ className, ...props }: CheckboxPrimitive.Root.Props) {
    return (
        <CheckboxPrimitive.Root
            data-slot="checkbox"
            className={cn(
                'relative inline-flex size-5 shrink-0 items-center justify-center rounded-md bg-surface-2 align-[-0.3em] ring-1 ring-line-strong ring-inset transition-colors duration-(--motion-fast) data-checked:bg-inverse data-checked:text-inverse-fg data-checked:ring-transparent data-disabled:cursor-not-allowed data-disabled:opacity-50 pointer-coarse:size-6',
                className,
            )}
            {...props}
        >
            <CheckboxPrimitive.Indicator data-slot="checkbox-indicator" className="flex">
                <Icon name="check" size={14} />
            </CheckboxPrimitive.Indicator>
        </CheckboxPrimitive.Root>
    );
}

export { Checkbox };
