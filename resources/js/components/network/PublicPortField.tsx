import { useEffect, useId, useState } from 'react';

import PortFindingLine from '@/components/network/PortFindingLine';
import { answersItself, inWords, useFieldError } from '@/lib/fieldErrors';
import type { PortFinding } from '@/types/ports';

const LABEL = 'Public port (optional)';
const PLACEHOLDER = 'same as the service port';

/** The port the proxy opens for a TCP or UDP name. Left empty it is the service port. */
export default function PublicPortField({
    value,
    onChange,
    finding,
    asked,
    error: given,
}: {
    value: string;
    onChange: (port: string) => void;
    /** What the hub has against it as it is typed. */
    finding: PortFinding | null;
    /** Changes with the service port, the type and the host name, which an empty one is judged by. */
    asked?: string;
    error?: string;
}) {
    const id = useId();
    const [error, changed] = useFieldError(given);
    const [typing, setTyping] = useState(false);
    // Left empty it is the service port, so a refusal is answered in the fields that decide it.
    useEffect(() => {
        if (!value) changed();
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [asked]);
    const isTaken = finding?.severity === 'error' && !typing;

    return (
        <div>
            <label htmlFor={id} className="label">
                {LABEL}
            </label>
            <input
                id={id}
                ref={answersItself}
                className="input"
                name="public_port"
                type="number"
                min={1}
                max={65535}
                placeholder={PLACEHOLDER}
                aria-invalid={error || isTaken ? true : undefined}
                aria-describedby={error || finding ? `${id}-line` : undefined}
                value={value}
                onChange={(event) => {
                    changed();
                    setTyping(true);
                    onChange(event.target.value);
                }}
                onBlur={() => setTyping(false)}
            />
            {error ? (
                <p id={`${id}-line`} role="alert" className="error">
                    {inWords(error, LABEL, 'Type', PLACEHOLDER)}
                </p>
            ) : (
                finding && <PortFindingLine id={`${id}-line`} finding={finding} />
            )}
            <p role="status" className="sr-only">
                {error ? '' : finding?.message}
            </p>
        </div>
    );
}
