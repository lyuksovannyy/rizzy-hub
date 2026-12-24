import { useLayoutEffect, useRef, useState } from 'react';

import Icon from '@/components/ui/Icon';
import { useCopy } from '@/lib/clipboard';
import { cn } from '@/lib/utils';

const wrapKey = 'rizzy:log-wrap';

/** Closer to the end than this, in pixels, and new lines keep the end in view. */
const NEAR_END = 24;

/**
 * Output of a command or a container: monospace, in its own scrolling box, with a wrap switch and
 * a copy button. Whether lines wrap is remembered for every log in this browser.
 */
export default function LogView({
    text,
    label,
    follow = false,
    empty = 'No output yet',
    className,
}: {
    text: string;
    /** What this is the log of, shown above it. */
    label: string;
    /** Starts at the end and stays there while it grows, unless the reader scrolled up. */
    follow?: boolean;
    empty?: string;
    /** For the box itself, e.g. another `max-h-*`. */
    className?: string;
}) {
    const box = useRef<HTMLPreElement>(null);
    const atEnd = useRef(follow);
    const [copied, copy] = useCopy();
    const [wrap, setWrap] = useState(() => {
        try {
            return window.localStorage.getItem(wrapKey) !== 'off';
        } catch {
            return true;
        }
    });

    useLayoutEffect(() => {
        if (follow && atEnd.current && box.current) box.current.scrollTop = box.current.scrollHeight;
    }, [follow, text, wrap]);

    const toggleWrap = () => {
        setWrap(!wrap);
        try {
            window.localStorage.setItem(wrapKey, wrap ? 'off' : 'on');
        } catch {
            // Private windows and full storage: the choice lasts for this visit.
        }
    };
    const button = 'tap gap-1.5 px-2 py-1 text-xs font-medium text-fg-muted hover:bg-hover hover:text-fg';

    return (
        <div className="overflow-hidden rounded-lg border border-line bg-code">
            <div className="flex items-center gap-1 border-b border-line py-1 pr-1 pl-3">
                <span className="min-w-0 flex-1 text-xs font-medium text-fg-muted">{label}</span>
                <button
                    type="button"
                    aria-pressed={wrap}
                    onClick={toggleWrap}
                    className={cn(button, wrap && 'bg-surface-2 text-fg')}
                >
                    Wrap
                </button>
                <button type="button" onClick={() => copy(text)} disabled={text === ''} className={button}>
                    <Icon name={copied ? 'check' : 'copy'} size={14} />
                    <span aria-live="polite">{copied ? 'Copied' : 'Copy'}</span>
                </button>
            </div>
            <pre
                ref={box}
                // Reachable by keyboard, because it scrolls.
                tabIndex={0}
                role="region"
                aria-label={label}
                onScroll={(event) => {
                    const { scrollHeight, scrollTop, clientHeight } = event.currentTarget;
                    atEnd.current = scrollHeight - scrollTop - clientHeight < NEAR_END;
                }}
                className={cn(
                    'max-h-96 overflow-auto overscroll-contain p-3 font-mono text-xs/5 text-fg -outline-offset-2',
                    wrap ? 'wrap-anywhere whitespace-pre-wrap' : 'whitespace-pre',
                    className,
                )}
            >
                {text === '' ? <span className="text-fg-muted">{empty}</span> : text}
            </pre>
        </div>
    );
}
