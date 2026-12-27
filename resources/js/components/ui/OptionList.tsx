import type { ReactNode } from 'react';

import type { OptionParts } from '@/lib/useOptions';
import { cn } from '@/lib/utils';

export interface Option {
    key: string;
    content: ReactNode;
    /** Can be highlighted but not picked; `hint` says why. */
    disabled?: boolean;
    /** A quieter second line. */
    hint?: ReactNode;
}

/**
 * The options under a field that searches or suggests, driven by `useOptions`. It is only the list: the
 * field's owner decides whether it stands in a `.popover` or in the page, and gives a long one its height.
 */
export default function OptionList({
    options,
    parts,
    label,
    groups,
    empty,
    className,
}: {
    options: Option[];
    parts: OptionParts;
    /** What the list holds, for screen readers. */
    label: string;
    /** Headings, in order, each over the next `count` options. */
    groups?: { label: string; count: number }[];
    /** Shown when there are no options. */
    empty?: ReactNode;
    className?: string;
}) {
    const draw = (from: number, to: number) =>
        options.slice(from, to).map(({ key, content, disabled, hint }, offset) => {
            const index = from + offset;
            return (
                <div
                    key={key}
                    {...parts.optionProps(index)}
                    className={cn(
                        'flex min-h-9 cursor-pointer flex-col justify-center rounded-lg px-2.5 py-1 text-sm',
                        index === parts.active && 'bg-hover',
                        disabled && 'cursor-not-allowed',
                    )}
                >
                    <div className={cn('flex min-w-0 items-center gap-3', disabled && 'text-fg-muted')}>{content}</div>
                    {hint && <div className="text-xs/5 wrap-anywhere text-fg-muted">{hint}</div>}
                </div>
            );
        });
    let start = 0;

    return (
        <div className={className}>
            <div {...parts.listProps} aria-label={label}>
                {groups
                    ? groups.map((group) => {
                          const from = start;
                          start += group.count;
                          return (
                              <div key={group.label} role="group" aria-label={group.label}>
                                  <div aria-hidden className="px-2.5 pt-1.5 pb-1 text-xs text-fg-muted">
                                      {group.label}
                                  </div>
                                  {draw(from, start)}
                              </div>
                          );
                      })
                    : draw(0, options.length)}
            </div>
            {options.length === 0 && empty && <div className="px-2.5 py-2 text-sm text-fg-muted">{empty}</div>}
        </div>
    );
}
