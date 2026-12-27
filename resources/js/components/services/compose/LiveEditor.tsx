import { useEffect, useRef, useState } from 'react';

import CodeEditor from '@/components/ui/CodeEditor';
import type { CodeEditorProps, EditorHandle } from '@/components/ui/CodeEditor';

/**
 * A code editor for a text its page holds. A change from elsewhere goes in as an edit that undo takes
 * back. Only `revision` tells one: the text alone comes back a few letters late while somebody types fast.
 */
export default function LiveEditor({
    text,
    revision,
    onChange,
    ...props
}: Omit<CodeEditorProps, 'defaultValue' | 'handle' | 'name' | 'onChange'> & {
    text: string;
    /** Goes up whenever `text` was changed by anything but this editor. */
    revision: number;
    onChange: (text: string) => void;
}) {
    const handle = useRef<EditorHandle>(null);
    const [first] = useState(text);
    const shown = useRef(revision);

    useEffect(() => {
        if (revision !== shown.current) handle.current?.replace(text);
        shown.current = revision;
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [revision]);

    return <CodeEditor {...props} defaultValue={first} handle={handle} onChange={onChange} />;
}
