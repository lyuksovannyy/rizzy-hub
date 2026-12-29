import type { ReactElement, ReactNode } from 'react';

/*
 * Runs one component or hook with its state but without a browser, so a test can press what it draws. In the
 * test file: `vi.mock('react', async (original) => ({ ...(await original<object>()), ...(await import('@/test/stage')).hooks }))`.
 * Only what the component itself returns is there; the components it uses are elements with props.
 */
interface Cell {
    value?: unknown;
    deps?: readonly unknown[];
    /** What an effect gave back, called before it runs again. */
    clean?: (() => void) | void;
}

let cells: Cell[] = [];
let at = 0;
let changed = false;
let effects: (() => void)[] = [];

type Effect = () => (() => void) | void;

const next = () => (cells[at++] ??= {});
const isNew = (cell: Cell, deps?: readonly unknown[]) => {
    const before = cell.deps;
    cell.deps = deps ?? [];
    return !before || !deps || deps.some((dep, index) => !Object.is(dep, before[index]));
};
const useState = (first: unknown) => {
    const cell = next();
    if (!('value' in cell)) cell.value = typeof first === 'function' ? (first as () => unknown)() : first;
    const set = (to: unknown) => {
        const value = typeof to === 'function' ? (to as (before: unknown) => unknown)(cell.value) : to;
        if (Object.is(value, cell.value)) return;
        cell.value = value;
        changed = true;
    };
    return [cell.value, set];
};
const useRef = (current: unknown) => (next().value ??= { current });
const useEffect = (effect: Effect, deps?: readonly unknown[]) => {
    const cell = next();
    if (!isNew(cell, deps)) return;
    effects.push(() => {
        cell.clean?.();
        cell.clean = effect();
    });
};
const useMemo = (make: () => unknown, deps?: readonly unknown[]) => {
    const cell = next();
    if (isNew(cell, deps)) cell.value = make();
    return cell.value;
};

export const hooks = {
    useState,
    useRef,
    useEffect,
    useLayoutEffect: useEffect,
    useMemo,
    useCallback: (callback: unknown, deps?: readonly unknown[]) => useMemo(() => callback, deps),
    useId: () => 'id',
    useSyncExternalStore: (_: unknown, read: () => unknown) => read(),
    use: (context: { _currentValue: unknown }) => context._currentValue,
};

/** Draws `render` as it stands now, each time it is called; what was typed and ticked stays. */
export function stage<T>(render: () => T): () => T {
    cells = [];
    return () => {
        for (;;) {
            at = 0;
            changed = false;
            effects = [];
            const drawn = render();
            effects.forEach((effect) => effect());
            if (!changed) return drawn;
        }
    };
}

// oxlint-disable-next-line typescript/no-explicit-any
type Drawn = ReactElement<any>;

/** Every element in what was drawn, outermost first. */
export function elementsIn(node: ReactNode): Drawn[] {
    if (Array.isArray(node)) return node.flatMap(elementsIn);
    if (typeof node !== 'object' || node === null || !('props' in node)) return [];
    const element = node as Drawn;
    return [element, ...elementsIn(element.props.children as ReactNode)];
}
