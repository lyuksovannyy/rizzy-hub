import { useId } from 'react';

import type { Protocol } from '@/components/network/hosts';
import { offeredPorts, settlePort } from '@/components/network/ports';
import { Autocomplete } from '@/components/ui/base/autocomplete';
import { inWords, useFieldError } from '@/lib/fieldErrors';

/** The port of a service, as a pair like in a Compose file. Leaving it fills in the half that wasn't typed. */
export default function PortField({
    value,
    onChange,
    ports,
    protocol,
    error: given,
}: {
    value: string;
    onChange: (port: string) => void;
    /** What the service publishes. */
    ports: string[];
    protocol: Protocol;
    error?: string;
}) {
    const id = useId();
    const [error, changed] = useFieldError(given);
    const settled = settlePort(value, ports, protocol);
    const offered = offeredPorts(ports, protocol);
    const contradiction = settled?.contradicts;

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
                aria-invalid={error ? true : undefined}
                aria-describedby={`${error ? `${id}-error ` : ''}${id}-hint`}
                value={value}
                onChange={(typed) => {
                    changed();
                    onChange(typed);
                }}
                onBlur={() => settled && settled.pair !== value && onChange(settled.pair)}
                listLabel="Published ports"
                toggle={offered.length > 0}
                options={offered.map((pair) => ({
                    key: pair,
                    content: <span className="font-mono">{pair}</span>,
                }))}
            />
            {error && (
                <p id={`${id}-error`} role="alert" className="error">
                    {inWords(error, 'Service port', 'Type', '8080:80')}
                </p>
            )}
            {!(error && contradiction) && (
                <p id={`${id}-hint`} className="mt-1.5 text-xs text-fg-muted">
                    {contradiction
                        ? `The Compose file publishes ${contradiction}.`
                        : settled && ports.length > 0 && !settled.isPublished
                          ? `The Compose file doesn’t publish ${value.trim().split(':')[0]} yet. Add "${settled.pair}${protocol === 'udp' ? '/udp' : ''}" under ports and deploy.`
                          : 'The port on its machine, then the one in the container. One number means both.'}
                </p>
            )}
        </div>
    );
}
