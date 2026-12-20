import { Menu } from '@base-ui/react/menu';
import { Fragment, useId, useState } from 'react';

import Icon from '@/components/ui/Icon';
import type { IconName } from '@/components/ui/Icon';
import { cn } from '@/lib/utils';

export type MenuEntry =
    | { type: 'note'; label: string }
    | { type: 'separator' }
    | {
          type: 'item';
          label: string;
          icon: IconName;
          hint?: string;
          danger?: boolean;
          disabled?: boolean;
          onSelect: () => void;
      }
    | {
          type: 'check';
          label: string;
          icon: IconName;
          checked: boolean;
          disabled?: boolean;
          onChange: (checked: boolean) => void;
      }
    | {
          type: 'choice';
          label: string;
          value: string;
          options: { value: string; label: string; icon: MenuIcon }[];
          onChange: (value: string) => void;
      };

/** A glyph from the icon set, or a picture that falls back to a glyph when it can't be loaded. */
export type MenuIcon = IconName | { src: string; fallback: IconName };

/** Where the menu opens: the pointer for a right-click, or an element for the keyboard and buttons. */
export type MenuAnchor = { x: number; y: number } | HTMLElement;

const row =
    'group flex h-8 w-full cursor-default items-center gap-2.5 rounded-lg px-2.5 text-left outline-none select-none data-disabled:opacity-50 data-highlighted:bg-hover';

/** The customize menu: a widget's options on right-click, or the widgets to add on an empty spot. */
export default function WidgetMenu({
    anchor,
    title,
    about,
    entries: given,
    onClose,
}: {
    anchor: MenuAnchor | null;
    title: string;
    /** One line under the title on what the menu's subject is for. */
    about?: string;
    entries: MenuEntry[];
    onClose: () => void;
}) {
    const aboutId = useId();
    // A group that came out empty leaves its separator behind; none may lead, trail or double up.
    const entries = given.filter(
        (entry, index) =>
            entry.type !== 'separator' ||
            (index > 0 &&
                given[index - 1].type !== 'separator' &&
                given.slice(index + 1).some((later) => later.type !== 'separator')),
    );
    const virtual =
        anchor && !(anchor instanceof HTMLElement)
            ? { getBoundingClientRect: () => DOMRect.fromRect({ x: anchor.x, y: anchor.y, width: 0, height: 0 }) }
            : anchor;

    return (
        <Menu.Root open={anchor !== null} onOpenChange={(open) => !open && onClose()} modal={false}>
            <Menu.Portal>
                <Menu.Positioner
                    anchor={virtual}
                    side="bottom"
                    align="start"
                    sideOffset={4}
                    collisionPadding={8}
                    className="z-50 outline-none"
                >
                    <Menu.Popup
                        aria-label={title}
                        aria-describedby={about ? aboutId : undefined}
                        className="popover max-h-[min(40rem,var(--available-height))] w-56 overflow-y-auto overscroll-contain rounded-xl p-1 text-[13px]/6 outline-none transition-[opacity,scale] duration-100 ease-out data-ending-style:scale-95 data-ending-style:opacity-0 data-starting-style:scale-95 data-starting-style:opacity-0"
                    >
                        <div className={cn('truncate px-2.5 pt-1.5 font-semibold', !about && 'pb-1')}>{title}</div>
                        {about && (
                            <p id={aboutId} className="px-2.5 pb-1.5 text-xs/[1.35] text-fg-muted">
                                {about}
                            </p>
                        )}
                        {entries.map((entry, index) => (
                            <Fragment key={index}>{render(entry)}</Fragment>
                        ))}
                    </Menu.Popup>
                </Menu.Positioner>
            </Menu.Portal>
        </Menu.Root>
    );
}

const labelClass = 'px-2.5 pt-1.5 pb-0.5 text-[11px] font-medium tracking-wider text-fg-muted uppercase';

function Label({ children }: { children: string }) {
    return <div className={labelClass}>{children}</div>;
}

function OptionIcon({ icon }: { icon: MenuIcon }) {
    const [broken, setBroken] = useState(false);
    if (typeof icon === 'string' || broken) {
        const name = typeof icon === 'string' ? icon : icon.fallback;
        return <Icon name={name} size={14} className="shrink-0 opacity-70" />;
    }
    return (
        <img
            src={icon.src}
            alt=""
            width={14}
            height={14}
            loading="lazy"
            decoding="async"
            className="size-3.5 shrink-0 rounded-[3px] object-contain"
            onError={() => setBroken(true)}
        />
    );
}

function Tick() {
    return <Icon name="check" size={14} className="ml-auto shrink-0" />;
}

function render(entry: MenuEntry) {
    switch (entry.type) {
        case 'note':
            return <Label>{entry.label}</Label>;
        case 'separator':
            return <Menu.Separator className="-mx-1 my-1 h-px bg-line" />;
        case 'item':
            return (
                <Menu.Item
                    disabled={entry.disabled}
                    onClick={entry.onSelect}
                    className={cn(row, entry.danger ? 'text-danger data-highlighted:bg-danger/10' : 'text-fg')}
                >
                    <Icon name={entry.icon} size={14} className="shrink-0 opacity-70" />
                    <span className="min-w-0 truncate">{entry.label}</span>
                    {entry.hint && <span className="ml-auto shrink-0 text-[11px] text-fg-muted">{entry.hint}</span>}
                </Menu.Item>
            );
        case 'check':
            return (
                <Menu.CheckboxItem
                    checked={entry.checked}
                    disabled={entry.disabled}
                    onCheckedChange={entry.onChange}
                    className={cn(row, 'text-fg')}
                >
                    <Icon name={entry.icon} size={14} className="shrink-0 opacity-70" />
                    <span className="min-w-0 truncate">{entry.label}</span>
                    <Menu.CheckboxItemIndicator className="ml-auto">
                        <Tick />
                    </Menu.CheckboxItemIndicator>
                </Menu.CheckboxItem>
            );
        case 'choice':
            return (
                <Menu.Group>
                    <Menu.GroupLabel className={labelClass}>{entry.label}</Menu.GroupLabel>
                    <Menu.RadioGroup value={entry.value} onValueChange={(value) => entry.onChange(value as string)}>
                        {entry.options.map((option) => (
                            <Menu.RadioItem key={option.value} value={option.value} className={cn(row, 'text-fg')}>
                                <OptionIcon icon={option.icon} />
                                <span className="min-w-0 truncate">{option.label}</span>
                                <Menu.RadioItemIndicator className="ml-auto">
                                    <Tick />
                                </Menu.RadioItemIndicator>
                            </Menu.RadioItem>
                        ))}
                    </Menu.RadioGroup>
                </Menu.Group>
            );
    }
}
