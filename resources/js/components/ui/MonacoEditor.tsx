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

/** Builds a Monaco theme from the panel's live tokens, so it follows theme and accent. */
function defineTheme(): string {
    const root = document.documentElement;
    const token = (name: string) => getComputedStyle(root).getPropertyValue(name).trim();
    const accent = token('--accent');

    monaco.editor.defineTheme('rizzy', {
        base: root.dataset.theme === 'light' ? 'vs' : 'vs-dark',
        inherit: true,
        rules: [
            { token: 'type', foreground: accent.slice(1) },
            { token: 'keyword', foreground: accent.slice(1) },
        ],
        colors: {
            'editor.background': token('--bg'),
            'editor.foreground': token('--fg'),
            'editorLineNumber.foreground': token('--fg-subtle'),
            'editorLineNumber.activeForeground': token('--fg'),
            'editorCursor.foreground': accent,
            'editor.selectionBackground': `${accent}40`,
            'editor.lineHighlightBackground': token('--surface-2'),
            'editor.lineHighlightBorder': '#00000000',
            'editorIndentGuide.background1': token('--line'),
            'editorWidget.background': token('--surface'),
            'editorWidget.border': token('--line-strong'),
            focusBorder: accent,
        },
    });

    return 'rizzy';
}

export default function MonacoEditor({
    name,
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
    }, [defaultValue, language, readOnly, placeholder]);

    return (
        <div className="animate-fade overflow-hidden rounded-lg border border-line-strong focus-within:border-accent-ink">
            <div ref={host} style={{ height: rows * lineHeight + 16 }} />
            {name && <input type="hidden" name={name} value={value} />}
        </div>
    );
}
