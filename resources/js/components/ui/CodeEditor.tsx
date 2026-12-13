import { lazy, Suspense } from 'react';

export type CodeLanguage = 'yaml' | 'ini' | 'shell' | 'plaintext';

export interface CodeEditorProps {
    /** Form field name; the editor keeps a hidden input of that name in sync. */
    name?: string;
    defaultValue?: string;
    language?: CodeLanguage;
    /** Visible lines, like a textarea's rows. */
    rows?: number;
    readOnly?: boolean;
    placeholder?: string;
}

const Monaco = lazy(() => import('@/components/ui/MonacoEditor'));

/**
 * A code field. Monaco is several megabytes, so it loads only on pages that render one, and
 * until it arrives a plain textarea with the same name keeps the form usable.
 */
export default function CodeEditor(props: CodeEditorProps) {
    return (
        <Suspense fallback={<PlainEditor {...props} />}>
            <Monaco {...props} />
        </Suspense>
    );
}

export function PlainEditor({ name, defaultValue, rows = 8, readOnly, placeholder }: CodeEditorProps) {
    return (
        <textarea
            name={name}
            rows={rows}
            defaultValue={defaultValue}
            readOnly={readOnly}
            placeholder={placeholder}
            spellCheck={false}
            className="input font-mono text-xs"
        />
    );
}
