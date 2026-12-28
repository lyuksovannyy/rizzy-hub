import { useId, useRef, useState } from 'react';
import type { ReactNode } from 'react';

import { TagBadge } from '@/components/ui/Badge';
import Icon from '@/components/ui/Icon';
import { Suggestions } from '@/components/ui/base/autocomplete';
import OptionList from '@/components/ui/OptionList';
import type { Option } from '@/components/ui/OptionList';
import { inWords, useFieldError } from '@/lib/fieldErrors';
import { hasTag, matchingTags, pastedInto, typeTags } from '@/lib/tags';
import { useOptions } from '@/lib/useOptions';
import type { KnownTag } from '@/types/inventories';

/**
 * Tags as chips in one field. Enter, a space or a comma adds what is typed, Backspace in the empty box takes
 * the last chip, and Enter in the empty box sends the form. The list under it holds every tag in use; one the
 * field has already is ticked, and picking it again takes it out. Typing, a click and the arrow keys open it;
 * focus alone doesn't.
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
    const box = useRef<HTMLDivElement>(null);
    const field = useRef<HTMLInputElement>(null);
    const [typed, setTyped] = useState('');
    const [open, setOpen] = useState(false);
    /** What a screen reader hears, because a chip appears without the focus moving. */
    const [said, setSaid] = useState('');
    /** Something was typed or pasted that there is no room for. */
    const [refused, setRefused] = useState(false);
    const [error, changed] = useFieldError(given);

    const text = typed.trim();
    const found = matchingTags(known, typed);
    const isNew = text !== '' && !hasTag(value, text) && !found.some(({ tag }) => hasTag([tag], text));
    const isFull = value.length >= max;
    const count = found.length + (isNew ? 1 : 0);
    const isShown = open && count > 0;

    const change = (tags: string[]) => {
        changed();
        setRefused(false);
        onChange(tags);
    };
    /** The box reads `text` now: takes the tags it ends, and keeps the rest. */
    const type = (text: string) => {
        const next = typeTags(value, text, { known, max, longest });
        const fresh = next.tags.slice(value.length);
        if (fresh.length > 0) {
            change(next.tags);
            setSaid(`Added ${fresh.join(', ')}`);
        }
        setTyped(next.typed);
        if (next.refused) {
            // Said until a tag goes, not only until the next key, and not under the open list.
            setRefused(true);
            setOpen(false);
        }
        parts.setActive(-1);
    };
    const remove = (tag: string) => {
        change(value.filter((other) => !hasTag([other], tag)));
        setSaid(`Removed ${tag}`);
        field.current?.focus();
    };
    const finish = () => type(`${typed},`);
    const options: Option[] = found.map(({ tag, count }) => ({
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
    }));
    if (isNew) options.unshift({ key: ' new', disabled: isFull, content: <span>Add &quot;{text}&quot;</span> });
    const parts = useOptions({
        count: isShown ? count : 0,
        isDisabled: (index) => Boolean(options[index]?.disabled),
        onPick: (index) => {
            // The new one stands first, or a long list would hide that it can be made.
            const tag = found[isNew ? index - 1 : index]?.tag;
            if (tag === undefined) return finish();
            if (!hasTag(value, tag)) return type(`${tag},`);
            remove(tag);
            setTyped('');
            parts.setActive(-1);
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
            <div ref={box}>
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
                        aria-invalid={error || refused ? true : undefined}
                        aria-describedby={
                            [error && `${id}-error`, (help || isFull) && `${id}-help`].filter(Boolean).join(' ') ||
                            undefined
                        }
                        autoCapitalize="none"
                        spellCheck={false}
                        enterKeyHint="done"
                        className="min-w-20 flex-1 bg-transparent outline-none pointer-coarse:text-base"
                        onClick={() => setOpen(true)}
                        onPaste={(event) => {
                            const pasted = event.clipboardData.getData('text');
                            if (!/[,\n]/.test(pasted)) return;
                            event.preventDefault();
                            const { selectionStart, selectionEnd } = event.currentTarget;
                            type(`${pastedInto(typed, pasted, selectionStart, selectionEnd)},`);
                        }}
                        onChange={(event) => {
                            setOpen(!isFull);
                            type(event.target.value);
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
                            // Enter alone adds what is typed, so the first way down is to a tag in use.
                            if (event.key === 'ArrowDown' && isNew && found.length > 0 && parts.active < 0) {
                                event.preventDefault();
                                parts.setActive(1);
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
                <Suggestions
                    box={box}
                    open={isShown}
                    onClose={() => setOpen(false)}
                    // Six whole rows.
                    className="[--row:2.25rem] max-h-[min(calc(6*var(--row)+0.75rem),calc(var(--available-height)-2px))] pointer-coarse:[--row:2.75rem]"
                >
                    <OptionList label="Tags in use" parts={parts} options={options} />
                </Suggestions>
            </div>
            <input type="hidden" name={name} value={value.join(',')} />
            {error && (
                <p id={`${id}-error`} role="alert" className="error">
                    {inWords(error, label, 'Type')}
                </p>
            )}
            <p
                id={`${id}-help`}
                role={refused ? 'alert' : undefined}
                className={refused ? 'error' : 'mt-1.5 text-xs text-fg-muted'}
            >
                {isFull ? `That is all ${max}. Remove one to add another.` : help}
            </p>
            <p role="status" className="sr-only">
                {said}
            </p>
        </div>
    );
}
