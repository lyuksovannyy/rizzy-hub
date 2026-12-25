import * as monaco from 'monaco-editor/editor/editor.api';
import EditorWorker from 'monaco-editor/editor/editor.worker?worker';
import 'monaco-editor/languages/definitions/ini/register';
import 'monaco-editor/languages/definitions/shell/register';
import 'monaco-editor/languages/definitions/yaml/register';
import { useEffect, useRef, useState } from 'react';

import type { CodeEditorProps } from '@/components/ui/CodeEditor';
import { appearanceEvent } from '@/lib/appearance';

self.MonacoEnvironment = { getWorker: () => new EditorWorker() };

const lineHeight = 19;

const probe = document.createElement('canvas').getContext('2d', { willReadFrequently: true })!;

/** Monaco only parses hex, but the panel's tokens are color-mix() strings, so let the browser resolve them. */
function resolveColor(name: string): string {
    const element = document.createElement('span');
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

export default function MonacoEditor({
    name,
    label,
    defaultValue = '',
    language = 'plaintext',
    rows = 8,
    readOnly,
    placeholder,
}: CodeEditorProps) {
    const host = useRef<HTMLDivElement>(null);
    const [value, setValue] = useState(defaultValue);

    useEffect(() => {
        const editor = monaco.editor.create(host.current!, {
            value: defaultValue,
            ariaLabel: label,
            language,
            readOnly,
            placeholder,
            theme: defineTheme(),
            automaticLayout: true,
            minimap: { enabled: false },
            scrollBeyondLastLine: false,
            fontFamily: getComputedStyle(document.documentElement).getPropertyValue('--font-code'),
            fontSize: 12,
            lineHeight,
            tabSize: 2,
            insertSpaces: true,
            renderLineHighlight: 'line',
            padding: { top: 8, bottom: 8 },
            scrollbar: { alwaysConsumeMouseWheel: false },
        });
        const change = editor.onDidChangeModelContent(() => setValue(editor.getValue()));
        const retheme = () => monaco.editor.setTheme(defineTheme());
        window.addEventListener(appearanceEvent, retheme);

        return () => {
            window.removeEventListener(appearanceEvent, retheme);
            change.dispose();
            editor.getModel()?.dispose();
            editor.dispose();
        };
    }, [label, defaultValue, language, readOnly, placeholder]);

    return (
        <div className="animate-fade overflow-hidden rounded-lg border border-line-strong focus-within:border-accent-ink">
            <div ref={host} style={{ height: rows * lineHeight + 16 }} />
            {name && <input type="hidden" name={name} value={value} />}
        </div>
    );
}
