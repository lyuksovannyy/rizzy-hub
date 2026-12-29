import { useId, useState } from 'react';

import type { Protocol } from '@/components/network/hosts';
import PortFindingLine, { FindingText } from '@/components/network/PortFindingLine';
import { continuing, offeredPorts, settlePort } from '@/components/network/ports';
import { Autocomplete } from '@/components/ui/base/autocomplete';
import { inWords, useFieldError } from '@/lib/fieldErrors';
import type { PortFinding } from '@/types/ports';

/** The port of a service, as a pair like in a Compose file. Leaving it fills in the half that wasn't typed. */
export default function PortField({
    value,
    onChange,
    ports,
    isRead,
    protocol,
    finding,
    error: given,
}: {
    value: string;
    onChange: (port: string) => void;
    /** What the service publishes. */
    ports: string[];
    /** Whether the hub has said what that is; until then an empty list means nothing. */
    isRead: boolean;
    protocol: Protocol;
    /** What the hub has against the port as it is typed. */
    finding: PortFinding | null;
    error?: string;
}) {
    const id = useId();
    const lineId = `${id}-line`;
    const [error, changed] = useFieldError(given);
    const refusal = error && inWords(error, 'Service port', 'Type', '8080:80');
    const [typing, setTyping] = useState(false);
    /** The list was opened by typing, so it offers only what goes on from that. */
    const [searching, setSearching] = useState(false);
    const settled = settlePort(value, ports, protocol);
    const offered = offeredPorts(ports, protocol);
    const suggested = searching ? continuing(value, offered) : offered;
    const contradiction = settled?.contradicts;
    const lacking =
        settled?.elsewhere != null
            ? `publishes ${settled.pair.split(':')[0]} on ${settled.elsewhere} only, where the proxy can’t reach it`
            : settled && isRead && !settled.isPublished
              ? `doesn’t publish ${settled.pair.split(':')[0]} yet`
              : null;
    const advice = contradiction
        ? `The Compose file publishes ${contradiction}.`
        : lacking &&
          `The Compose file ${lacking}. Add "${settled?.pair}${protocol === 'udp' ? '/udp' : ''}" under ports and deploy.`;

    // Not while a digit is still to come: 80 is on the way to 8080.
    const isTaken = finding?.severity === 'error' && !contradiction && !typing;

    return (
        <div>
            <label htmlFor={id} className="label">
                Service port
            </label>
            <Autocomplete
                id={id}
                name="port"
                inputMode="text"
                placeholder="8080:80"
                aria-invalid={error || isTaken ? true : undefined}
                aria-describedby={lineId}
                value={value}
                onChange={(typed) => {
                    changed();
                    setTyping(true);
                    setSearching(true);
                    onChange(typed);
                }}
                onBlur={() => {
                    setTyping(false);
                    if (settled && settled.pair !== value) onChange(settled.pair);
                }}
                onOpenChange={() => setSearching(false)}
                listLabel="Published ports"
                notice={refusal || (finding && !contradiction ? <FindingText finding={finding} /> : advice)}
                toggle={offered.length > 0}
                options={suggested.map((pair) => ({
                    key: pair,
                    content: <span className="font-mono">{pair}</span>,
                }))}
            />
            {error ? (
                <p id={lineId} role="alert" className="error">
                    {refusal}
                </p>
            ) : finding && !contradiction ? (
                <PortFindingLine id={lineId} finding={finding} />
            ) : (
                <p id={lineId} className="mt-1.5 text-xs text-fg-muted">
                    {advice || 'The port on its machine, then the one in the container. One number means both.'}
                </p>
            )}
            {/* Always there, or its first words would not be read. A refusal is read out by itself. */}
            <p role="status" className="sr-only">
                {error || contradiction ? '' : finding?.message}
            </p>
        </div>
    );
}
