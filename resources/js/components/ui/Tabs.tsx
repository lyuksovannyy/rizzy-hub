import { useCallback, useEffect, useState } from 'react';
import type { KeyboardEvent, ReactNode } from 'react';

import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';

export interface TabItem<K extends string> {
    key: K;
    label: string;
    icon?: IconName;
    /** A small number after the label, such as how many domains there are. */
    count?: number;
}

/**
 * The open tab, kept in `?tab=` so a reload or a shared link lands on it. Changing it rewrites
 * the URL in place; it is not a page visit.
 */
export function useTab<K extends string>(keys: readonly K[], fallback: K): [K, (key: K) => void] {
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

    const change = (key: K) => {
        const url = new URL(window.location.href);
        if (key === fallback) url.searchParams.delete('tab');
        else url.searchParams.set('tab', key);
        window.history.replaceState(window.history.state, '', url);
        setTab(key);
    };

    return [tab, change];
}

/** A row of tabs; arrow keys move between them, as the ARIA tabs pattern expects. */
export default function Tabs<K extends string>({
    label,
    tabs,
    value,
    onChange,
}: {
    label: string;
    tabs: TabItem<K>[];
    value: K;
    onChange: (key: K) => void;
}) {
    const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
        const index = tabs.findIndex((tab) => tab.key === value);
        const step = event.key === 'ArrowRight' ? 1 : event.key === 'ArrowLeft' ? -1 : 0;
        if (step === 0) return;
        event.preventDefault();
        const next = tabs[(index + step + tabs.length) % tabs.length];
        onChange(next.key);
        event.currentTarget.querySelector<HTMLElement>(`[data-tab="${next.key}"]`)?.focus();
    };

    return (
        <div
            role="tablist"
            aria-label={label}
            onKeyDown={onKeyDown}
            ref={(row) =>
                row?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
            }
            className="flex gap-1 overflow-x-auto border-b border-line max-sm:[mask-image:linear-gradient(to_right,#000_calc(100%-1.5rem),transparent)]"
        >
            {tabs.map((tab) => {
                const active = tab.key === value;
                return (
                    <button
                        key={tab.key}
                        type="button"
                        role="tab"
                        data-tab={tab.key}
                        id={`tab-${tab.key}`}
                        aria-selected={active}
                        aria-controls={`panel-${tab.key}`}
                        tabIndex={active ? 0 : -1}
                        onClick={() => onChange(tab.key)}
                        className={`-mb-px flex shrink-0 items-center gap-2 border-b-2 px-3 py-2.5 text-sm focus-visible:outline-offset-[-2px] transition-colors duration-[var(--motion-fast)] ${
                            active
                                ? 'border-accent-ink font-medium text-fg'
                                : 'border-transparent text-fg-muted hover:text-fg'
                        }`}
                    >
                        {tab.icon && <Icon name={tab.icon} size={14} />}
                        {tab.label}
                        {tab.count !== undefined && tab.count > 0 && (
                            <span className="rounded-full bg-surface-2 px-1.5 text-xs text-fg-muted tabular-nums">
                                {tab.count}
                            </span>
                        )}
                    </button>
                );
            })}
        </div>
    );
}

/** The panel of the open tab. Switching tabs is frequent, so the new panel only fades in. */
export function TabPanel({ tab, hidden, children }: { tab: string; hidden?: boolean; children: ReactNode }) {
    return (
        <div
            key={tab}
            role="tabpanel"
            id={`panel-${tab}`}
            aria-labelledby={`tab-${tab}`}
            hidden={hidden}
            className="animate-fade space-y-6"
        >
            {children}
        </div>
    );
}
