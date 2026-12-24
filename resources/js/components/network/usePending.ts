import { useState } from 'react';

/**
 * What is being done to which row right now, for a list's `pending`, and the visit options that keep
 * it. The visits are `async`, or a second one would cancel the answer to the first.
 */
export function usePending() {
    const [pending, setPending] = useState<Readonly<Record<string, string>>>({});
    const during = (id: string, status: string) => ({
        preserveScroll: true,
        async: true,
        onStart: () => setPending((current) => ({ ...current, [id]: status })),
        onFinish: () =>
            setPending((current) => Object.fromEntries(Object.entries(current).filter(([row]) => row !== id))),
    });

    return [(id: string) => pending[id] ?? null, during] as const;
}
