import { useCallback, useEffect, useState } from 'react';
import type { ReactNode } from 'react';

import { Tabs as BaseTabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/base/tabs';
import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import { useTabStrip } from '@/lib/useTabStrip';

export interface TabItem<K extends string> {
    key: K;
    label: string;
    icon?: IconName;
    /** A small number after the label, such as how many domains there are. */
    count?: number;
    /** A word after the label, such as that something in there is not saved. */
    note?: string;
}

/**
 * The open tab, kept in `?tab=` so a reload or a shared link lands on it. Changing it rewrites
 * the URL in place; it is not a page visit. A link in the page that leads to a tab passes `push`,
 * so that Back returns to where it was.
 */
export function useTab<K extends string>(
    keys: readonly K[],
    fallback: K,
): [K, (key: K, options?: { push?: boolean }) => void] {
    const read = useCallback((): K => {
        const wanted = new URLSearchParams(window.location.search).get('tab');
        return keys.includes(wanted as K) ? (wanted as K) : fallback;
    }, [keys, fallback]);
    const [tab, setTab] = useState<K>(read);

    useEffect(() => {
        const onPop = () => setTab(read());
        window.addEventListener('popstate', onPop);
        return () => window.removeEventListener('popstate', onPop);
    }, [read]);

    const change = (key: K, { push = false } = {}) => {
        const url = new URL(window.location.href);
        if (key === fallback) url.searchParams.delete('tab');
        else url.searchParams.set('tab', key);
        if (push) window.history.pushState(window.history.state, '', url);
        else window.history.replaceState(window.history.state, '', url);
        setTab(key);
    };

    return [tab, change];
}

/** Tabs and their panels; arrow keys move between tabs, as the ARIA tabs pattern expects. */
export default function Tabs<K extends string>({
    label,
    tabs,
    value,
    onChange,
    children,
}: {
    label: string;
    tabs: TabItem<K>[];
    value: K;
    onChange: (key: K) => void;
    children: ReactNode;
}) {
    // The panel a page opens with is just there; only a switch fades.
    const [switched, setSwitched] = useState(false);
    const row = useTabStrip<HTMLDivElement>(value);

    return (
        <BaseTabs
            value={value}
            data-switched={switched || undefined}
            onValueChange={(key) => {
                setSwitched(true);
                onChange(key as K);
            }}
        >
            <TabsList aria-label={label} ref={row}>
                {tabs.map((tab) => (
                    <TabsTrigger key={tab.key} value={tab.key}>
                        {tab.icon && <Icon name={tab.icon} size={14} />}
                        {tab.label}
                        {tab.count !== undefined && tab.count > 0 && (
                            <span className="rounded-full bg-surface-2 px-1.5 text-xs/5 font-medium text-fg-muted in-data-active:text-fg tabular-nums">
                                {tab.count}
                            </span>
                        )}
                        {tab.note && (
                            // Opaque on the open tab: a third tint on two others would leave the accent too little contrast.
                            <span className="rounded-full bg-surface-2 px-2 text-xs/5 font-medium text-accent-ink in-data-active:bg-panel">
                                {tab.note}
                            </span>
                        )}
                    </TabsTrigger>
                ))}
            </TabsList>
            {children}
        </BaseTabs>
    );
}

/** The panel of one tab. Switching tabs is frequent, so the new panel only fades in. */
export function TabPanel({
    tab,
    keepMounted,
    children,
}: {
    tab: string;
    /** Keeps the panel (and any unsaved edits in it) while another tab is open. */
    keepMounted?: boolean;
    children: ReactNode;
}) {
    return (
        <TabsContent value={tab} keepMounted={keepMounted} className="in-data-switched:animate-fade space-y-6">
            {children}
        </TabsContent>
    );
}
