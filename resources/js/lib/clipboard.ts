import { useEffect, useRef, useState } from 'react';

/** Copies text, and says so for a moment. */
export function useCopy(): [copied: boolean, copy: (text: string) => void] {
    const [copied, setCopied] = useState(false);
    const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
    useEffect(() => () => clearTimeout(timer.current), []);

    const done = () => {
        setCopied(true);
        clearTimeout(timer.current);
        timer.current = setTimeout(() => setCopied(false), 1500);
    };

    const copy = (text: string) => {
        // navigator.clipboard only exists on HTTPS or localhost; a hub opened over plain LAN HTTP falls back.
        if (navigator.clipboard) {
            void navigator.clipboard.writeText(text).then(done);
            return;
        }
        const back = document.activeElement;
        const area = document.createElement('textarea');
        area.value = text;
        document.body.append(area);
        area.select();
        document.execCommand('copy');
        area.remove();
        if (back instanceof HTMLElement) back.focus();
        done();
    };

    return [copied, copy];
}
