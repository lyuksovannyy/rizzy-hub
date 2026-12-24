import { useCallback, useState } from 'react';

/**
 * Rows something is being done to, by id. Several can run at once, so each visit is `async`:
 * a plain second one would cancel the answer to the first.
 */
export function usePending() {
    const [pending, setPending] = useState<Readonly<Record<string, string>>>({});
    const during = useCallback(
        (id: string, status: string) => ({
            preserveScroll: true,
            async: true,
            onStart: () => setPending((current) => ({ ...current, [id]: status })),
            onFinish: () =>
                setPending((current) => Object.fromEntries(Object.entries(current).filter(([other]) => other !== id))),
        }),
        [],
    );

    return [pending, during] as const;
}
