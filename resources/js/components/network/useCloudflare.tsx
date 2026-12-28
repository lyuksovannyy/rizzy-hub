import { useId, useState } from 'react';

import CloudflareMark from '@/components/network/CloudflareMark';
import { beyondCertificate, cloudflareFor } from '@/components/network/hostnames';
import type { HostnameOptions } from '@/components/network/hostnames';
import type { Host, Protocol } from '@/components/network/hosts';

/**
 * The Cloudflare mark of a form and the line about it, for `HostnameField`. Of a `host` that exists
 * nothing changes while the mark can't be pressed or isn't there; a new name starts without Cloudflare.
 * `proxied` is what the form will send.
 */
export function useCloudflare({
    hostname,
    protocol,
    options,
    host,
    error,
}: {
    hostname: string;
    protocol: Protocol;
    options: HostnameOptions | null;
    host?: Host;
    error?: string;
}) {
    const noteId = useId();
    const state = cloudflareFor(hostname, protocol, options, host);
    const isReady = state?.state === 'ready';
    const [chosen, setChosen] = useState(host?.proxied ?? false);
    // Another name or type that can't have it switches it off, and it stays off for the next one.
    if (!host && chosen && !isReady) setChosen(false);
    const proxied = chosen && (isReady || Boolean(host));
    const deep = proxied && options && beyondCertificate(hostname, options.domains);

    const note = error ? (
        <span className="text-danger">{error}</span>
    ) : state?.state === 'blocked' ? (
        state.reason
    ) : proxied && state ? (
        <>
            Through Cloudflare, which hides your server&apos;s address: set SSL to Full (strict) there.
            {deep && ` Its free certificate covers ${deep} and one level below it, not this name.`}
        </>
    ) : isReady ? (
        // Where there is a pointer to hover with, the cloud's own tooltip says it.
        <span className="hidden pointer-coarse:inline">Cloud off: the name leads straight to your server.</span>
    ) : null;

    return {
        proxied,
        note,
        noteId,
        mark: state ? (
            <CloudflareMark
                state={state}
                checked={proxied}
                onChange={setChosen}
                describedBy={note ? noteId : undefined}
            />
        ) : (
            proxied && <input type="hidden" name="proxied" value="1" />
        ),
    };
}
