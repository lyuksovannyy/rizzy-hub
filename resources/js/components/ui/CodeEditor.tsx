import { usePage } from '@inertiajs/react';
import { lazy, Suspense, useImperativeHandle, useRef, useState } from 'react';
import type { Ref, RefObject } from 'react';

import ResizeHandle from '@/components/ui/ResizeHandle';
import {
    clampLines,
    codeSize,
    plainBreaks,
    readLines,
    showOnPage,
    startOfLine,
    textInField,
    wholeLine,
} from '@/lib/editorLines';
import type { SharedProps } from '@/types';

export type CodeLanguage = 'yaml' | 'ini' | 'shell' | 'plaintext';

export interface EditorHandle {
    /** The text as it stands in the editor. */
    text(): string;
    /** Puts another text in. The cursor, the scroll position and undo survive, and `onChange` hears of it. */
    replace(text: string): void;
    /** Puts the cursor on a line, from 1, and shows it. A line past the end means the last one. */
    reveal(line: number): void;
    /** Puts the keyboard into it, where the cursor is. */
    focus(): void;
}

/** A line to mark: something under the editor says what is wrong with it. */
export interface LineMark {
    line: number;
    severity: 'error' | 'warning';
}

export interface CodeEditorProps {
    /** Form field name; the editor keeps a hidden input of that name in sync. */
    name?: string;
    /**
     * What screen readers call it. Never wrap an editor in a <label>: a click in it would then focus
     * a read-only text area inside Monaco, and typing would do nothing.
     */
    label: string;
    /** The text to open with. Another one starts the editor again, so never give the live text back here. */
    defaultValue?: string;
    language?: CodeLanguage;
    /** Visible lines until somebody drags the bottom edge. */
    rows?: number;
    readOnly?: boolean;
    placeholder?: string;
    /** Every change of the text, by hand or by `replace`. */
    onChange?: (text: string) => void;
    /** Remembers the height in this browser, per account, under this name. */
    sizeKey?: string;
    handle?: Ref<EditorHandle>;
    /** They move with the text until others are given. The plain field shows none. */
    marks?: LineMark[];
}

/** What both forms of the field draw: its size, and the text it has now. */
export interface EditorBodyProps extends Omit<CodeEditorProps, 'rows' | 'sizeKey'> {
    lines: number;
    fontSize: number;
    lineHeight: number;
    /** The field that stands in until Monaco has loaded. */
    plain: RefObject<HTMLTextAreaElement | null>;
    /** How many lines the whole text takes, wrapped ones counted. Monaco puts it in. */
    whole: RefObject<(() => number) | null>;
}

const Monaco = lazy(() => import('@/components/ui/MonacoEditor'));

/**
 * A code field whose height is always a whole number of lines, changed by dragging its bottom edge.
 * Monaco is several megabytes, so it loads only on pages that render one, and until it arrives a
 * plain textarea of the same size and name keeps the form usable.
 */
export default function CodeEditor({ rows = 8, sizeKey, ...props }: CodeEditorProps) {
    const plain = useRef<HTMLTextAreaElement>(null);
    const whole = useRef<() => number>(null);
    const [{ fontSize, lineHeight }] = useState(() => codeSize(rootFontSize()));
    const [lines, resize, reset] = useLines(rows, sizeKey);
    const body = { ...props, lines, fontSize, lineHeight, plain, whole };

    const toggle = () => {
        const all = clampLines(whole.current?.() ?? plainBreaks(plain.current?.value ?? '').split('\n').length);
        if (lines === all) reset();
        else resize(all);
    };

    return (
        <div className="relative rounded-lg border border-line-strong bg-bg pt-2 not-has-[[role=separator]:focus]:focus-within:border-accent-ink">
            <Suspense fallback={<PlainEditor {...body} />}>
                <Monaco {...body} />
            </Suspense>
            <ResizeHandle
                label={props.label}
                lines={lines}
                lineHeight={lineHeight}
                onResize={resize}
                onReset={reset}
                onToggle={toggle}
            />
        </div>
    );
}

function PlainEditor({
    name,
    label,
    defaultValue = '',
    readOnly,
    placeholder,
    onChange,
    handle,
    lines,
    fontSize,
    lineHeight,
    plain,
}: EditorBodyProps) {
    useImperativeHandle(
        handle,
        () => ({
            text: () => textInField(defaultValue, plain.current?.value ?? ''),
            replace: (text) => {
                if (plain.current) plain.current.value = text;
                onChange?.(text);
            },
            focus: () => plain.current?.focus(),
            reveal: (line) => {
                const field = plain.current;
                if (!field) return;
                const { offset, lineNumber } = startOfLine(field.value, line);
                field.setSelectionRange(offset, offset);
                field.focus();
                field.scrollTo({ top: Math.max(0, lineNumber - Math.ceil(lines / 2)) * lineHeight, left: 0 });
                showOnPage(field, (lineNumber - 1) * lineHeight - field.scrollTop, lineHeight);
            },
        }),
        [defaultValue, onChange, plain, lines, lineHeight],
    );

    return (
        <textarea
            ref={plain}
            name={name}
            aria-label={label}
            defaultValue={defaultValue}
            readOnly={readOnly}
            placeholder={placeholder}
            spellCheck={false}
            wrap="off"
            onChange={(event) => onChange?.(textInField(defaultValue, event.target.value))}
            onScrollEnd={({ currentTarget }) => {
                currentTarget.scrollTop = wholeLine(currentTarget.scrollTop, lineHeight);
            }}
            style={{
                height: lines * lineHeight,
                fontSize,
                lineHeight: `${lineHeight}px`,
                // Where Monaco begins its text, beside the line numbers.
                paddingLeft: 'calc(5ch + 26px)',
            }}
            // Without scrollbars: one along the bottom would cover half of the last line.
            className="block w-full resize-none border-none [scrollbar-width:none] bg-transparent py-0 pr-3 font-mono text-fg outline-none placeholder:text-fg-subtle"
        />
    );
}

const rootFontSize = () =>
    typeof document === 'undefined' ? 16 : parseFloat(getComputedStyle(document.documentElement).fontSize) || 16;

/** The height in lines, and how to change it or go back to `usual`. */
function useLines(usual: number, sizeKey?: string): [number, (lines: number) => void, () => void] {
    const { auth } = usePage<SharedProps>().props;
    const key = sizeKey && `rizzy:editor:v1:${auth?.id ?? 'guest'}:${sizeKey}`;
    const [lines, setLines] = useState(() => readLines(key ? stored(key) : null) ?? clampLines(usual));

    const change = (next: number | null) => {
        setLines(next ?? clampLines(usual));
        if (!key) return;
        try {
            if (next === null) window.localStorage.removeItem(key);
            else window.localStorage.setItem(key, String(next));
        } catch {
            // Without storage the height lasts as long as the page.
        }
    };

    return [lines, change, () => change(null)];
}

function stored(key: string): string | null {
    try {
        return window.localStorage.getItem(key);
    } catch {
        return null;
    }
}
