import { Tabs as TabsPrimitive } from '@base-ui/react/tabs';

import { cn } from '@/lib/utils';

function Tabs({ className, ...props }: TabsPrimitive.Root.Props) {
    return <TabsPrimitive.Root data-slot="tabs" className={cn('flex flex-col gap-6', className)} {...props} />;
}

/** A pill track of tabs, the open one lifted, as in the Dokploy panel. */
const tabListClass =
    'flex w-fit max-w-full gap-0.5 overflow-x-auto rounded-full border border-line bg-surface p-1 tab-strip';

/** `data-loading` is a pressed link whose page has not answered yet: it looks chosen at once, and the open one steps back. */
const tabClass =
    'flex shrink-0 items-center gap-2 rounded-full px-3.5 py-1 text-[0.8125rem]/6 font-medium text-fg-muted hover:text-fg active:bg-surface-2 active:duration-(--motion-exit) data-loading:bg-surface-2 data-loading:text-fg pointer-coarse:min-h-11';

const tabActiveClass =
    'bg-surface-2 text-fg shadow-inner in-[nav:has([data-loading])]:not-data-loading:bg-transparent in-[nav:has([data-loading])]:not-data-loading:text-fg-muted in-[nav:has([data-loading])]:not-data-loading:shadow-none';

function TabsList({ className, ...props }: TabsPrimitive.List.Props) {
    return <TabsPrimitive.List data-slot="tabs-list" className={cn(tabListClass, className)} {...props} />;
}

function TabsTrigger({ className, ...props }: TabsPrimitive.Tab.Props) {
    return (
        <TabsPrimitive.Tab
            data-slot="tabs-trigger"
            className={cn(tabClass, 'data-active:bg-surface-2 data-active:text-fg data-active:shadow-inner', className)}
            {...props}
        />
    );
}

function TabsContent({ className, ...props }: TabsPrimitive.Panel.Props) {
    return (
        <TabsPrimitive.Panel
            data-slot="tabs-content"
            className={cn('rounded-2xl outline-offset-4', className)}
            {...props}
        />
    );
}

export { Tabs, TabsList, TabsTrigger, TabsContent, tabListClass, tabClass, tabActiveClass };
