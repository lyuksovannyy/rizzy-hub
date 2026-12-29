import Icon from '@/components/ui/Icon';
import { useCopy } from '@/lib/clipboard';

/** A command or key to paste elsewhere, with a copy button. */
export default function CopyBlock({
    text,
    exact,
    className = '',
}: {
    text: string;
    /** Copies the space around it too, where an indent means something. */
    exact?: boolean;
    className?: string;
}) {
    const [copied, copy] = useCopy();

    return (
        <div className={`relative ${className}`}>
            <pre className="overflow-x-auto rounded-lg border border-line bg-code p-3 pr-12 font-mono text-xs break-all whitespace-pre-wrap text-fg">
                {text}
            </pre>
            <button
                type="button"
                onClick={() => copy(exact ? text : text.trim())}
                aria-label={copied ? 'Copied' : 'Copy'}
                title={copied ? 'Copied' : 'Copy'}
                className="tap absolute top-1.5 right-1.5 justify-center p-2 text-fg-muted hover:bg-surface-2 hover:text-fg"
            >
                <Icon name={copied ? 'check' : 'copy'} />
            </button>
        </div>
    );
}
