import * as monaco from 'monaco-editor/editor/editor.api';
import EditorWorker from 'monaco-editor/editor/editor.worker?worker';
import 'monaco-editor/features/placeholderText/register';
import 'monaco-editor/languages/definitions/ini/register';
import 'monaco-editor/languages/definitions/shell/register';
import 'monaco-editor/languages/definitions/yaml/register';
import { useEffect, useImperativeHandle, useLayoutEffect, useRef, useState } from 'react';

import type { EditorBodyProps, LineMark } from '@/components/ui/CodeEditor';
import { appearanceEvent } from '@/lib/appearance';
import { changedSpan, placeAt, showOnPage, textInField, wholeLine } from '@/lib/editorLines';

self.MonacoEnvironment = { getWorker: () => new EditorWorker() };

const probe = document.createElement('canvas').getContext('2d', { willReadFrequently: true })!;

/** Monaco only parses hex, but the panel's tokens are color-mix() strings, so let the browser resolve them. */
function resolveColor(name: string): string {
    const element = document.createElement('span');
    // A system with its own colours would answer the same one for every token, and hide the text.
    element.style.forcedColorAdjust = 'none';
    element.style.color = `var(${name})`;
    document.documentElement.append(element);
    const color = getComputedStyle(element).color;
    element.remove();

    probe.clearRect(0, 0, 1, 1);
    probe.fillStyle = color;
    probe.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = probe.getImageData(0, 0, 1, 1).data;

    return `#${[r, g, b, a].map((part) => part.toString(16).padStart(2, '0')).join('')}`;
}

/** Builds a Monaco theme from the panel's live tokens, so it follows theme and accent. */
function defineTheme(): string {
    const root = document.documentElement;
    const token = resolveColor;
    const accent = token('--accent');
    const ink = token('--accent-ink').slice(0, 7);

    monaco.editor.defineTheme('rizzy', {
        base: root.dataset.theme === 'light' ? 'vs' : 'vs-dark',
        inherit: true,
        rules: [
            { token: 'type', foreground: ink.slice(1) },
            { token: 'keyword', foreground: ink.slice(1) },
        ],
        colors: {
            'editor.background': token('--bg'),
            'editor.foreground': token('--fg'),
            'editorLineNumber.foreground': token('--fg-subtle'),
            'editorLineNumber.activeForeground': token('--fg'),
            'editorCursor.foreground': ink,
            'editor.selectionBackground': `${accent.slice(0, 7)}40`,
            'editor.lineHighlightBackground': token('--surface-2'),
            'editor.lineHighlightBorder': '#00000000',
            'editorIndentGuide.background1': token('--line'),
            'editorWidget.background': token('--surface'),
            'editorWidget.border': token('--line-strong'),
            focusBorder: ink,
        },
    });

    return 'rizzy';
}

/** Puts `text` into the editor by replacing only what differs, as an edit that undo takes back. */
function replaceText(editor: monaco.editor.IStandaloneCodeEditor, text: string) {
    const model = editor.getModel()!;
    const span = changedSpan(model.getValue(), text.replace(/\r?\n/g, model.getEOL()));
    if (span.start === span.end && !span.text) return;

    const range = monaco.Range.fromPositions(model.getPositionAt(span.start), model.getPositionAt(span.end));
    editor.pushUndoStop();
    // A read-only editor takes no edits, not even from the page.
    if (!editor.executeEdits('replace', [{ range, text: span.text, forceMoveMarkers: true }])) model.setValue(text);
    editor.pushUndoStop();
}

/** Colours each marked line, once: an error goes before a warning. */
const decorationsFor = (marks: LineMark[]): monaco.editor.IModelDeltaDecoration[] =>
    [...new Set(marks.map(({ line }) => line))].map((line) => {
        const isError = marks.some((mark) => mark.line === line && mark.severity === 'error');
        const name = isError ? 'line-mark-error' : 'line-mark-warning';

        return {
            range: new monaco.Range(line, 1, line, 1),
            options: {
                isWholeLine: true,
                className: name,
                linesDecorationsClassName: `${name} line-mark-edge`,
                // A line broken off before it takes no part of the mark.
                stickiness: monaco.editor.TrackedRangeStickiness.NeverGrowsWhenTypingAtEdges,
            },
        };
    });

/** Puts the cursor on a line and the line in the middle, at once. A line past the end means the last one. */
function revealLine(editor: monaco.editor.IStandaloneCodeEditor, line: number, lineHeight: number) {
    const model = editor.getModel()!;
    const lineNumber = Math.min(Math.max(line, 1), model.getLineCount());
    const top = editor.getTopForLineNumber(lineNumber);
    const seen = editor.getScrollTop();
    const height = editor.getLayoutInfo().height;
    if (top < seen || top + lineHeight > seen + height) {
        editor.setScrollTop(wholeLine(Math.max(0, top - height / 2), lineHeight), monaco.editor.ScrollType.Immediate);
    }
    editor.setScrollLeft(0, monaco.editor.ScrollType.Immediate);
    editor.setPosition({ lineNumber, column: model.getLineFirstNonWhitespaceColumn(lineNumber) || 1 });
    editor.focus();
    showOnPage(editor.getContainerDomNode(), top - editor.getScrollTop(), lineHeight);
}

/**
 * Moves the text to a whole line once scrolling has ended, so neither the first nor the last line
 * is cut. Not while a button is down: the scrollbar or a growing selection still holds it.
 */
function settleOnLines(editor: monaco.editor.IStandaloneCodeEditor, host: HTMLElement, lineHeight: number) {
    let timer: ReturnType<typeof setTimeout>;
    let held = false;
    const settle = () => {
        if (held || editor.hasPendingScrollAnimation()) return;
        const target = wholeLine(editor.getScrollTop(), lineHeight);
        const settled = Math.abs(target - editor.getScrollTop()) < 0.5;
        // Only this short way is animated, keys and the wheel move the text at once. Turning it off
        // ends an animation, so that waits for the settling that follows this one's own scrolling.
        const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
        editor.updateOptions({ smoothScrolling: !settled && !still });
        if (!settled) editor.setScrollTop(target, monaco.editor.ScrollType.Smooth);
    };
    const soon = () => {
        clearTimeout(timer);
        timer = setTimeout(settle, 100);
    };
    const hold = () => {
        held = true;
    };
    const release = () => {
        if (!held) return;
        held = false;
        soon();
    };
    const scrolled = editor.onDidScrollChange((event) => event.scrollTopChanged && soon());
    host.addEventListener('pointerdown', hold, true);
    window.addEventListener('pointerup', release, true);
    window.addEventListener('pointercancel', release, true);

    return () => {
        clearTimeout(timer);
        scrolled.dispose();
        host.removeEventListener('pointerdown', hold, true);
        window.removeEventListener('pointerup', release, true);
        window.removeEventListener('pointercancel', release, true);
    };
}

/** Tab indents, so Escape lets the next Tab leave the editor. A dialog around it hears only a second Escape. */
function letTabLeaveAfterEscape(editor: monaco.editor.IStandaloneCodeEditor) {
    let leaving = false;
    const set = (next: boolean) => {
        if (leaving !== next) editor.updateOptions({ tabFocusMode: (leaving = next) });
    };
    editor.onKeyDown((event) => {
        const { keyCode } = event;
        if (keyCode === monaco.KeyCode.Escape) {
            if (!leaving) event.stopPropagation();
            set(true);
        } else if (keyCode !== monaco.KeyCode.Tab && keyCode !== monaco.KeyCode.Shift) {
            set(false);
        }
    });
    editor.onDidBlurEditorWidget(() => set(false));
}

export default function MonacoEditor({
    name,
    label,
    defaultValue = '',
    language = 'plaintext',
    readOnly,
    placeholder,
    onChange,
    handle,
    marks,
    lines,
    fontSize,
    lineHeight,
    plain,
    whole,
}: EditorBodyProps) {
    const host = useRef<HTMLDivElement>(null);
    const editorRef = useRef<monaco.editor.IStandaloneCodeEditor>(null);
    // What was typed while this file was loading, and where; the plain field is still there now.
    const [before] = useState(() => {
        const field = plain.current;

        return {
            text: field ? textInField(defaultValue, field.value) : defaultValue,
            caret: field && document.activeElement === field ? placeAt(field.value, field.selectionStart) : null,
        };
    });
    const [value, setValue] = useState(before.text);
    /** The live text and the one it began from, for an editor that starts again for another reason. */
    const live = useRef({ from: defaultValue, text: before.text });
    /** The horizontal scrollbar while it shows lies below the last line, never over it. */
    const [scrollbar, setScrollbar] = useState({ height: 0, left: 0 });
    const change = useRef(onChange);
    const marked = useRef(marks);
    useLayoutEffect(() => {
        change.current = onChange;
        marked.current = marks;
    });
    const decorations = useRef<monaco.editor.IEditorDecorationsCollection>(null);

    useImperativeHandle(
        handle,
        () => ({
            text: () => live.current.text,
            replace: (text) => editorRef.current && replaceText(editorRef.current, text),
            focus: () => editorRef.current?.focus(),
            reveal: (line) => editorRef.current && revealLine(editorRef.current, line, lineHeight),
        }),
        [lineHeight],
    );

    useLayoutEffect(() => {
        if (live.current.from !== defaultValue) live.current = { from: defaultValue, text: defaultValue };
        setValue(live.current.text);

        const editor = monaco.editor.create(host.current!, {
            value: live.current.text,
            ariaLabel: `${label}. Press Escape, then Tab to leave the editor.`,
            language,
            readOnly,
            placeholder,
            theme: defineTheme(),
            automaticLayout: true,
            minimap: { enabled: false },
            scrollBeyondLastLine: false,
            stickyScroll: { enabled: false },
            // Values run long there, and no line's meaning hangs on its indentation.
            wordWrap: language === 'ini' ? 'on' : 'off',
            fontFamily: getComputedStyle(document.documentElement).getPropertyValue('--font-code'),
            fontSize,
            lineHeight,
            tabSize: 2,
            insertSpaces: true,
            renderLineHighlight: 'line',
            // Monaco's padding scrolls with the text and shows a piece of the next line; the frame has it.
            padding: { top: 0, bottom: 0 },
            scrollbar: { alwaysConsumeMouseWheel: false, horizontal: 'visible' },
        });
        editorRef.current = editor;
        decorations.current = editor.createDecorationsCollection(decorationsFor(marked.current ?? []));
        whole.current = () => Math.round(editor.getContentHeight() / lineHeight);
        // Without a line to go by, Monaco ends new ones the way of the reader's system.
        if (editor.getModel()!.getLineCount() === 1) editor.getModel()!.setEOL(monaco.editor.EndOfLineSequence.LF);
        const measure = () => {
            const { contentWidth, contentLeft, horizontalScrollbarHeight } = editor.getLayoutInfo();
            const height = editor.getScrollWidth() > contentWidth ? horizontalScrollbarHeight : 0;
            setScrollbar((now) =>
                now.height === height && now.left === contentLeft ? now : { height, left: contentLeft },
            );
        };
        measure();
        editor.onDidScrollChange((event) => event.scrollWidthChanged && measure());
        editor.onDidLayoutChange(measure);
        editor.onDidChangeModelContent(() => {
            live.current.text = editor.getValue();
            setValue(live.current.text);
            change.current?.(live.current.text);
        });
        letTabLeaveAfterEscape(editor);
        const stopSettling = settleOnLines(editor, host.current!, lineHeight);
        const retheme = () => monaco.editor.setTheme(defineTheme());
        window.addEventListener(appearanceEvent, retheme);

        if (before.caret !== null) {
            editor.setPosition(before.caret);
            editor.focus();
            before.caret = null;
        }

        return () => {
            window.removeEventListener(appearanceEvent, retheme);
            stopSettling();
            editorRef.current = null;
            decorations.current = null;
            whole.current = null;
            editor.getModel()?.dispose();
            editor.dispose();
        };
    }, [label, defaultValue, language, readOnly, placeholder, fontSize, lineHeight, before, whole]);

    useEffect(() => {
        decorations.current?.set(decorationsFor(marks ?? []));
    }, [marks]);

    return (
        <>
            {/* Monaco draws a piece of the next line behind that scrollbar and on both sides of it: all covered. */}
            <div className="relative">
                <div
                    ref={host}
                    style={{ height: lines * lineHeight + scrollbar.height }}
                    className="[&_.editorPlaceholder]:whitespace-pre! [&_.scrollbar.horizontal]:bg-bg! [&_.scrollbar.horizontal]:shadow-[1rem_0_var(--bg)]"
                />
                <div
                    aria-hidden="true"
                    style={{ height: scrollbar.height, width: scrollbar.left }}
                    className="absolute bottom-0 left-0 bg-bg"
                />
            </div>
            {name && <input type="hidden" name={name} value={value} />}
        </>
    );
}
