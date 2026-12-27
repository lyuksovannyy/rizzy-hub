import { useEffect, useRef, useState } from 'react';
import type { RefObject } from 'react';

import { same, takeOver } from '@/lib/savedText';

/**
 * Keeps the editor of the form field `name` in step with the hub's `text`, which deploys change
 * too. Give the editor `opened.text` and a key with `opened.revision`. `version` marks that state
 * of the text, and `reset` is anything whose change puts the opened text back.
 */
export function useSavedText(
    form: RefObject<HTMLElement | null>,
    name: string,
    text: string,
    version: string,
    reset: unknown,
) {
    const [opened, setOpened] = useState({ text, version, revision: 0 });
    const sent = useRef(text);
    const shown = () => form.current?.querySelector<HTMLInputElement | HTMLTextAreaElement>(`[name="${name}"]`)?.value;

    useEffect(() => {
        const now = shown();
        setOpened((current) => takeOver(current, now, current.text, { text, version }));
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [text, version, reset]);

    return {
        opened,
        /** Whether the editor holds something that is not saved. */
        edited: () => !same(shown() ?? opened.text, opened.text),
        /** The form is being sent. */
        sending: () => {
            sent.current = shown() ?? text;
        },
        /** It was accepted, and the hub now has `result`. */
        saved: (result: { text: string; version: string }) => {
            const now = shown();
            setOpened((current) => takeOver(current, now, sent.current, result));
        },
    };
}
