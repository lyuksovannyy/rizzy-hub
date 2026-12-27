import { useEffect, useState } from 'react';
import type { ReactNode } from 'react';

import Button from '@/components/ui/Button';

/**
 * The button of a decision that can destroy data against the hub's advice. It can be pressed only after
 * `seconds` on screen, so what it warns of is read first: time in another tab doesn't count, and a
 * changed `resetKey` (another backup, another warning) starts over.
 */
export default function WaitButton({
    seconds,
    resetKey,
    disabled,
    onClick,
    children,
}: {
    seconds: number;
    resetKey: string | number;
    /** Keeps it shut after the wait too, such as while its request is under way. */
    disabled?: boolean;
    onClick: () => void;
    children: ReactNode;
}) {
    // Another key is another button, which starts at the full wait at once.
    return (
        <Waiting key={resetKey} seconds={seconds} disabled={disabled} onClick={onClick}>
            {children}
        </Waiting>
    );
}

function Waiting({
    seconds,
    disabled = false,
    onClick,
    children,
}: {
    seconds: number;
    disabled?: boolean;
    onClick: () => void;
    children: ReactNode;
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
            <Button type="button" variant="danger" disabled={waiting || disabled} onClick={onClick}>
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
                {waiting ? `This can be confirmed in ${seconds} seconds.` : 'It can be confirmed now.'}
            </span>
        </>
    );
}
