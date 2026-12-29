import Icon from '@/components/ui/Icon';
import { useCopy } from '@/lib/clipboard';
import { cn } from '@/lib/utils';

/** A command or key to paste elsewhere, with a copy button. */
export default function CopyBlock({
    text,
    exact,
    className = '',
}: {
    text: string;
    /** Where an indent means something: copies the space around it too, and scrolls instead of breaking a line. */
    exact?: boolean;
    className?: string;
}) {
    const [copied, copy] = useCopy();

    return (
        // The frame keeps room for the button, so a line that scrolls ends before it.
        <div className={cn('relative rounded-lg border border-line bg-code pr-11', className)}>
            <pre
                // One that scrolls is reached with the keyboard too.
                tabIndex={exact ? 0 : undefined}
                className={cn(
                    'overflow-x-auto rounded-lg py-3 pl-3 font-mono text-xs text-fg',
                    exact ? 'whitespace-pre' : 'break-all whitespace-pre-wrap',
                )}
            >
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
