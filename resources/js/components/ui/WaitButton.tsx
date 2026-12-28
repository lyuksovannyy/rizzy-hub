import { useEffect, useState } from 'react';

import Button from '@/components/ui/Button';

/**
 * The button of a decision that can destroy data against the hub's advice. It can be pressed only after
 * `seconds` on screen, so what it warns of is read first: time in another tab doesn't count, and a
 * changed `resetKey` (another backup, another warning) starts over.
 */
export default function WaitButton({
    seconds,
    resetKey,
    describedBy,
    disabled,
    onClick,
    children,
}: {
    seconds: number;
    resetKey: string | number;
    /** The id of what it warns of. */
    describedBy?: string;
    /** Keeps it shut after the wait too, such as while its request is under way. */
    disabled?: boolean;
    onClick: () => void;
    /** What it does, in words: they are read out with the wait. */
    children: string;
}) {
    // Another key is another button, which starts at the full wait at once.
    return (
        <Waiting key={resetKey} seconds={seconds} describedBy={describedBy} disabled={disabled} onClick={onClick}>
            {children}
        </Waiting>
    );
}

function Waiting({
    seconds,
    describedBy,
    disabled = false,
    onClick,
    children,
}: {
    seconds: number;
    describedBy?: string;
    disabled?: boolean;
    onClick: () => void;
    children: string;
}) {
    const [left, setLeft] = useState(seconds);
    const waiting = left > 0;

    useEffect(() => {
        if (!waiting) return;
        const timer = setInterval(() => {
            if (!document.hidden) setLeft((current) => current - 1);
        }, 1000);
        return () => clearInterval(timer);
    }, [waiting]);

    return (
        <>
            <Button
                type="button"
                variant="danger"
                aria-describedby={describedBy}
                disabled={waiting || disabled}
                onClick={onClick}
            >
                {/* As wide as with the longest count, so nothing moves while it runs down. */}
                <span className="grid tabular-nums">
                    <span className="col-start-1 row-start-1">
                        {children}
                        {waiting && <span aria-hidden> ({left})</span>}
                    </span>
                    <span aria-hidden className="invisible col-start-1 row-start-1 h-0">
                        {children} ({seconds})
                    </span>
                </span>
            </Button>
            <span role="status" className="sr-only">
                {waiting
                    ? `${children} can be pressed in ${seconds} seconds.`
                    : !disabled && `${children} can be pressed now.`}
            </span>
        </>
    );
}
