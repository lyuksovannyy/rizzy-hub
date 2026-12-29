import { useEffect, useId, useState } from 'react';

import PortFindingLine, { spoken } from '@/components/network/PortFindingLine';
import type { PublicPortPlace } from '@/components/network/usePortCheck';
import { answersItself, inWords, useFieldError } from '@/lib/fieldErrors';
import type { PortFinding } from '@/types/ports';

const LABEL = 'Public port (optional)';

/** The port the proxy opens for a TCP or UDP name. Left empty it is the port it leads to. */
export default function PublicPortField({
    value,
    onChange,
    finding,
    about: { place, leads_to },
    placeholder = 'same as the service port',
    error: given,
}: {
    value: string;
    onChange: (port: string) => void;
    /** What the hub has against it as it is typed. */
    finding: PortFinding | null;
    about: PublicPortPlace;
    placeholder?: string;
    error?: string;
}) {
    const id = useId();
    const [error, changed] = useFieldError(given);
    const [typing, setTyping] = useState(false);
    const lineId = `${id}-line`;
    // A refusal is answered in every field that decides it: who opens the port, and where it is left empty the
    // port it leads to.
    useEffect(() => {
        changed();
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [place]);
    useEffect(() => {
        if (!value) changed();
        // eslint-disable-next-line react-hooks/exhaustive-deps
    }, [leads_to]);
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
                // A number field keeps "1e" to itself, and the hub would take it for an empty one.
                inputMode="numeric"
                autoComplete="off"
                placeholder={placeholder}
                aria-invalid={error || isTaken ? true : undefined}
                aria-describedby={lineId}
                value={value}
                onChange={(event) => {
                    changed();
                    setTyping(true);
                    onChange(event.target.value);
                }}
                onBlur={() => setTyping(false)}
            />
            {error ? (
                <p id={lineId} role="alert" className="error">
                    {inWords(error, LABEL, 'Type', placeholder)}
                </p>
            ) : finding ? (
                <PortFindingLine id={lineId} finding={finding} />
            ) : (
                <p id={lineId} className="mt-1.5 text-xs text-fg-muted">
                    The port the proxy opens.
                </p>
            )}
            <p role="status" className="sr-only">
                {error || !finding ? '' : spoken(finding)}
            </p>
        </div>
    );
}
