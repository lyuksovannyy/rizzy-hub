import { Tabs as TabsPrimitive } from '@base-ui/react/tabs';

import { cn } from '@/lib/utils';

function Tabs({ className, ...props }: TabsPrimitive.Root.Props) {
    return <TabsPrimitive.Root data-slot="tabs" className={cn('flex flex-col gap-6', className)} {...props} />;
}

/** Headless UI's tab list: a row of pills, the open one tinted. */
const tabListClass =
    'flex gap-1 overflow-x-auto max-sm:[mask-image:linear-gradient(to_right,#000_calc(100%-1.5rem),transparent)]';

const tabClass =
    'flex shrink-0 items-center gap-2 rounded-full px-3 py-1 text-sm/6 font-semibold text-fg-muted transition-colors duration-(--motion-fast) hover:bg-surface hover:text-fg';

const tabActiveClass = 'bg-surface-2 text-fg hover:bg-surface-2';

function TabsList({ className, ...props }: TabsPrimitive.List.Props) {
    return <TabsPrimitive.List data-slot="tabs-list" className={cn(tabListClass, className)} {...props} />;
}

function TabsTrigger({ className, ...props }: TabsPrimitive.Tab.Props) {
    return (
        <TabsPrimitive.Tab
            data-slot="tabs-trigger"
            className={cn(tabClass, 'data-active:bg-surface-2 data-active:text-fg', className)}
            {...props}
        />
    );
}

function TabsContent({ className, ...props }: TabsPrimitive.Panel.Props) {
    return <TabsPrimitive.Panel data-slot="tabs-content" className={cn('outline-none', className)} {...props} />;
}

export { Tabs, TabsList, TabsTrigger, TabsContent, tabListClass, tabClass, tabActiveClass };
