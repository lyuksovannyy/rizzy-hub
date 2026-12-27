import { useState } from 'react';

/** The last value that was there, so a dialog keeps its title and form while it fades out. */
export function useLast<T>(value: T | null): T | null {
    const [last, setLast] = useState(value);
    if (value !== null && value !== last) setLast(value);

    return value ?? last;
}

/** Counts how often something opened: as a `key` it gives a dialog fresh fields each time, and none while it closes. */
export function useOpenings(open: boolean): number {
    const [state, setState] = useState({ open, count: 0 });
    if (open !== state.open) setState({ open, count: state.count + (open ? 1 : 0) });

    return state.count;
}
