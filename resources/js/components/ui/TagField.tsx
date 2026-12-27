import { useId, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import { TagBadge } from '@/components/ui/Badge';
import Icon from '@/components/ui/Icon';
import OptionList from '@/components/ui/OptionList';
import { inWords, useFieldError } from '@/lib/fieldErrors';
import { finishedTags, hasTag, matchingTags, withTags } from '@/lib/tags';
import { useOptions } from '@/lib/useOptions';
import type { KnownTag } from '@/types/inventories';

/**
 * Tags as chips in one field. Enter, a space or a comma adds what is typed, Backspace in the empty box takes
 * the last chip, and Enter in the empty box sends the form. The list under it holds every tag in use; one the
 * field has already is ticked, and picking it again takes it out.
 */
export default function TagField({
    label,
    name,
    value,
    onChange,
    known,
    max = 8,
    longest = 24,
    help,
    error: given,
}: {
    label: string;
    /** Sent as one text with commas between the tags. */
    name: string;
    value: string[];
    onChange: (tags: string[]) => void;
    known: KnownTag[];
    max?: number;
    longest?: number;
    help?: ReactNode;
    error?: string;
}) {
    const id = useId();
    const field = useRef<HTMLInputElement>(null);
    const [typed, setTyped] = useState('');
    const [open, setOpen] = useState(false);
    /** What a screen reader hears, because a chip appears without the focus moving. */
    const [said, setSaid] = useState('');
    const [error, changed] = useFieldError(given);

    const text = typed.trim();
    const found = matchingTags(known, typed);
    const isNew = text !== '' && !hasTag(value, text) && !found.some(({ tag }) => hasTag([tag], text));
    const isFull = value.length >= max;
    const count = found.length + (isNew ? 1 : 0);
    const isShown = open && count > 0;

    const change = (tags: string[]) => {
        changed();
        onChange(tags);
    };
    const add = (added: string[]) => {
        const tags = withTags(value, added, { known, max, longest });
        const fresh = tags.slice(value.length);
        if (fresh.length > 0) {
            change(tags);
            setSaid(`Added ${fresh.join(', ')}`);
        }
        return tags;
    };
    const remove = (tag: string) => {
        change(value.filter((other) => !hasTag([other], tag)));
        setSaid(`Removed ${tag}`);
        field.current?.focus();
    };
    /** Takes what is typed, unless there is no room for it. */
    const finish = () => {
        if (hasTag(add([typed]), text)) setTyped('');
        parts.setActive(-1);
    };
    const parts = useOptions({
        count: isShown ? count : 0,
        isDisabled: (index) => isFull && !(found[index] && hasTag(value, found[index].tag)),
        onPick: (index) => {
            const tag = found[index]?.tag;
            if (tag === undefined) return finish();
            if (hasTag(value, tag)) remove(tag);
            else add([tag]);
            setTyped('');
            // The whole list is back, in which this place holds something else.
            if (typed !== '') parts.setActive(-1);
        },
    });

    return (
        <div
            onBlur={(event) => {
                if (event.currentTarget.contains(event.relatedTarget)) return;
                setOpen(false);
                if (text) finish();
            }}
        >
            <label htmlFor={id} className="label">
                {label}
            </label>
            <div className="relative">
                <div
                    className="input flex cursor-text flex-wrap items-center gap-1.5 has-[input:focus]:ring-2 has-[input:focus]:ring-focus"
                    // The room between the chips belongs to the box as well.
                    onMouseDown={(event) => {
                        if (event.target !== event.currentTarget) return;
                        event.preventDefault();
                        field.current?.focus();
                        setOpen(true);
                    }}
                >
                    {value.map((tag) => (
                        <TagBadge key={tag} name={tag} onRemove={() => remove(tag)} />
                    ))}
                    <input
                        {...parts.inputProps}
                        ref={field}
                        id={id}
                        value={typed}
                        maxLength={longest}
                        aria-invalid={error ? true : undefined}
                        aria-describedby={
                            [error && `${id}-error`, help && `${id}-help`].filter(Boolean).join(' ') || undefined
                        }
                        autoCapitalize="none"
                        spellCheck={false}
                        enterKeyHint="done"
                        className="min-w-20 flex-1 bg-transparent outline-none pointer-coarse:text-base"
                        onFocus={() => setOpen(true)}
                        onClick={() => setOpen(true)}
                        onPaste={(event) => {
                            const pasted = event.clipboardData.getData('text');
                            if (!/[,\n]/.test(pasted)) return;
                            event.preventDefault();
                            add(pasted.split(/[,\n]/));
                        }}
                        onChange={(event) => {
                            const { tags, rest } = finishedTags(event.target.value);
                            setOpen(true);
                            parts.setActive(-1);
                            if (tags.length === 0) return setTyped(rest);
                            const all = add(tags);
                            // One there was no room for stays in the box.
                            setTyped(
                                tags.every((tag) => !tag.trim() || hasTag(all, tag.trim()))
                                    ? rest
                                    : event.target.value.trim(),
                            );
                        }}
                        onKeyDown={(event) => {
                            if (event.key === 'Escape' && isShown) {
                                // Closes the list, not the dialog around it.
                                event.preventDefault();
                                event.stopPropagation();
                                setOpen(false);
                                return;
                            }
                            if (!isShown && (event.key === 'ArrowDown' || event.key === 'ArrowUp')) {
                                event.preventDefault();
                                setOpen(true);
                                return;
                            }
                            // Held down to clear the box, it stops at the chips.
                            if (event.key === 'Backspace' && typed === '' && !event.repeat && value.length > 0) {
                                remove(value[value.length - 1]);
                                return;
                            }
                            parts.inputProps.onKeyDown(event);
                            if (
                                event.key === 'Enter' &&
                                text &&
                                !event.defaultPrevented &&
                                !event.nativeEvent.isComposing
                            ) {
                                event.preventDefault();
                                finish();
                            }
                        }}
                    />
                </div>
                {isShown && (
                    <OptionList
                        className="popover absolute inset-x-0 top-full z-10 mt-1 max-h-52 animate-fade overflow-y-auto overscroll-contain rounded-2xl p-1.5"
                        label="Tags in use"
                        parts={parts}
                        options={[
                            ...found.map(({ tag, count }) => ({
                                key: tag,
                                disabled: isFull && !hasTag(value, tag),
                                content: (
                                    <>
                                        <TagBadge name={tag} />
                                        <span className="ml-auto shrink-0 text-xs text-fg-muted tabular-nums">
                                            {count} {count === 1 ? 'project' : 'projects'}
                                        </span>
                                        <span className="flex w-4 shrink-0">
                                            {hasTag(value, tag) && (
                                                <>
                                                    <Icon name="check" size={14} />
                                                    <span className="sr-only">, chosen</span>
                                                </>
                                            )}
                                        </span>
                                    </>
                                ),
                            })),
                            ...(isNew
                                ? [{ key: ' new', disabled: isFull, content: <span>Add &quot;{text}&quot;</span> }]
                                : []),
                        ]}
                    />
                )}
            </div>
            <input type="hidden" name={name} value={value.join(',')} />
            {error && (
                <p id={`${id}-error`} role="alert" className="error">
                    {inWords(error, label, 'Type')}
                </p>
            )}
            <p id={`${id}-help`} className="mt-1.5 text-xs text-fg-muted">
                {isFull ? `That is all ${max}. Remove one to add another.` : help}
            </p>
            <p role="status" className="sr-only">
                {said}
            </p>
        </div>
    );
}
