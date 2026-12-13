import { useState } from 'react';

import Icon from '@/components/ui/Icon';

/** A command or key to paste elsewhere, with a copy button. */
export default function CopyBlock({ text, className = '' }: { text: string; className?: string }) {
    const [copied, setCopied] = useState(false);

    const done = () => {
        setCopied(true);
        window.setTimeout(() => setCopied(false), 1500);
    };

    // navigator.clipboard only exists on HTTPS or localhost; a hub opened over plain LAN HTTP falls back.
    const copy = () => {
        if (navigator.clipboard) {
            void navigator.clipboard.writeText(text.trim()).then(done);

            return;
        }
        const area = document.createElement('textarea');
        area.value = text.trim();
        document.body.append(area);
        area.select();
        document.execCommand('copy');
        area.remove();
        done();
    };

    return (
        <div className={`relative ${className}`}>
            <pre className="overflow-x-auto rounded-lg border border-line bg-code p-3 pr-12 font-mono text-xs break-all whitespace-pre-wrap text-fg">
                {text}
            </pre>
            <button
                type="button"
                onClick={copy}
                aria-label={copied ? 'Copied' : 'Copy'}
                title={copied ? 'Copied' : 'Copy'}
                className="tap absolute top-1.5 right-1.5 justify-center p-2 text-fg-muted hover:bg-surface-2 hover:text-fg"
            >
                <Icon name={copied ? 'check' : 'copy'} />
            </button>
        </div>
    );
}
