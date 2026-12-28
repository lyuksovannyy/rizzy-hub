import { useEffect, useId, useState } from 'react';
import type { ReactNode } from 'react';

import { cleaned, problemWith, suggest } from '@/components/network/hostnames';
import type { HostnameOptions, NamedService } from '@/components/network/hostnames';
import type { Protocol } from '@/components/network/hosts';
import { Autocomplete } from '@/components/ui/base/autocomplete';
import { inWords, useFieldError } from '@/lib/fieldErrors';
import { reachFor, reachSentence } from '@/lib/reach';
import type { Reach } from '@/lib/reach';
import { cn } from '@/lib/utils';

/** `text` as it was when it last stood still for a moment, or at once when nobody is typing. */
function useSettled(text: string, isTyping: boolean): string {
    const [settled, setSettled] = useState(text);
    useEffect(() => {
        const wait = setTimeout(() => setSettled(text), isTyping ? 600 : 0);
        return () => clearTimeout(wait);
    }, [text, isTyping]);

    return settled;
}

/** Which proxy serves the names of one reach. */
type Serving = NonNullable<HostnameOptions['serving']>[Reach];

/**
 * The host name of something a proxy serves. It offers what the hub can serve, and says under itself
 * who can open the name, or why the hub will refuse it. The form asks for `options` (`useHostnames`).
 */
export default function HostnameField({
    name = 'hostname',
    label = 'Hostname',
    placeholder = 'web.example.com',
    service,
    options,
    failed,
    value,
    onChange,
    protocol = 'http',
    internal = true,
    anyDomain = false,
    servedBy,
    trailing,
    note,
    noteId,
    error: given,
}: {
    name?: string;
    label?: string;
    placeholder?: string;
    /** What the name is for. */
    service: NamedService;
    /** Null until the hub has answered. */
    options: HostnameOptions | null;
    /** The hub didn't answer. */
    failed: boolean;
    value: string;
    onChange: (hostname: string) => void;
    protocol?: Protocol;
    /** Whether .internal names can be chosen. */
    internal?: boolean;
    /** Outside routes may use a domain whose DNS is kept elsewhere. */
    anyDomain?: boolean;
    /** What the chosen proxy does with names of each reach, where the hub doesn't choose one. */
    servedBy?: Record<Reach, Serving>;
    /** Stands in the row, right after the field: the Cloudflare mark. */
    trailing?: ReactNode;
    /** A second line, about what stands there. */
    note?: ReactNode;
    noteId?: string;
    error?: string;
}) {
    const id = useId();
    const [open, setOpen] = useState(false);
    const [typing, setTyping] = useState(false);
    const [error, changed] = useFieldError(given);
    const rules = { protocol, internal, anyDomain };
    const settled = options && problemWith(value, options, service, { ...rules, finished: true });
    const refusal = open ? options && problemWith(value, options, service, rules) : settled;
    // "web.in" may become "web.internal", so while it is typed it is neither refused nor promised to anybody.
    const isBegun = Boolean(settled && !refusal);
    // A finished name is not a search for itself: opened again, the list shows everything...
    const isFinished = reachFor(value) !== null && !settled;
    const found = options ? suggest(isFinished && !typing ? '' : value, options, service, rules) : [];
    // ...and once it is typed to its end, the list has nothing to add and gets out of the way.
    const suggestions = typing && found.length === 1 && found[0].hostname === value && !found[0].taken ? [] : found;
    const onInternet = suggestions.filter(({ reach }) => reach === 'public').length;

    const reach = isBegun ? null : reachFor(value);
    const serving = (of: Reach): Serving | undefined => (servedBy ?? options?.serving)?.[of];
    const sentence = (of: Reach) => reachSentence(of, serving(of)?.on_lan ?? options?.local_dns ?? true);
    const everywhere = options?.serving && Object.values(options.serving).map(({ problem }) => problem);
    const problem = options
        ? (refusal ??
          (reach && serving(reach)?.problem) ??
          // With no proxy at all no name will do, so that comes before anybody thinks of one.
          (everywhere?.every((one) => one && one === everywhere[0]) && everywhere[0]))
        : null;
    const server = reach && serving(reach)?.server;
    // Left as it is the hub would refuse it, so the field says so too, not only the line under it.
    const isRefused = !open && Boolean(refusal);
    const said = useSettled(
        problem || (reach && options ? `${sentence(reach)}.${server ? ` Served by the proxy on ${server}.` : ''}` : ''),
        open,
    );

    return (
        <div>
            <label htmlFor={id} className="label">
                {label}
            </label>
            <div className="flex items-start gap-2">
                <Autocomplete
                    className="min-w-0 flex-1"
                    id={id}
                    name={name}
                    inputMode="url"
                    placeholder={placeholder}
                    aria-invalid={error || isRefused ? true : undefined}
                    aria-describedby={`${error ? `${id}-error ` : ''}${id}-reach`}
                    value={value}
                    onChange={(typed) => {
                        changed();
                        setTyping(true);
                        onChange(typed);
                    }}
                    onOpenChange={(next) => {
                        setOpen(next);
                        setTyping(false);
                    }}
                    listLabel="Host names"
                    notice={problem}
                    empty={!options && !failed && 'Reading your domains…'}
                    groups={[
                        { label: 'Your domains', count: onInternet },
                        { label: 'Local', count: suggestions.length - onInternet },
                    ]}
                    options={suggestions.map(({ hostname, reach: of, holder, own, taken }) => ({
                        key: hostname,
                        disabled: taken,
                        content: <span className="font-mono wrap-anywhere">{hostname}</span>,
                        hint: holder
                            ? `Used by ${holder}`
                            : own
                              ? 'Already on this service'
                              : serving(of)?.problem
                                ? 'Not reachable yet'
                                : sentence(of),
                    }))}
                />
                {trailing}
            </div>
            {error && (
                <p id={`${id}-error`} role="alert" className="error">
                    {inWords(error, label, 'Type', placeholder)}
                </p>
            )}
            {/* Read out once typing pauses, or a name would be refused aloud with every letter of it. */}
            <p role="status" className="sr-only">
                {said}
            </p>
            <div id={`${id}-reach`} className="mt-1.5 space-y-1 text-xs text-fg-muted">
                {error && problem ? null : problem ? (
                    // Said quietly while the name is still being typed.
                    <p className={cn('wrap-anywhere', !open && 'text-danger')}>{problem}</p>
                ) : reach && options ? (
                    <>
                        <p>
                            {sentence(reach)}.{server && ` Served by the proxy on ${server}.`}
                        </p>
                        {reach !== 'public' && !options.local_dns && (
                            <p className="text-warning">No DNS server of the hub is on, so devices will not find it.</p>
                        )}
                    </>
                ) : failed ? (
                    <p>Could not read your domains: the hub did not answer. It still checks the name you type.</p>
                ) : (
                    <p>
                        {cleaned(value)
                            ? 'Pick an ending from the list, or type it.'
                            : 'The ending decides who can open it.'}
                    </p>
                )}
                {note && !problem && <p id={noteId}>{note}</p>}
            </div>
        </div>
    );
}
