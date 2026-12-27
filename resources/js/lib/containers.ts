import type { Display } from '@/types/look';

/** What a container goes by: the name its Compose file gives it, else its raw one. */
export const shownName = (name: string, display?: Display | null) => display?.name || name;

/**
 * A container in a sentence that has to say which one it means: two services may both have a "Web".
 * The twin of `called` in `src/support/displays.rs`.
 */
export const calledName = (name: string, display?: Display | null) => {
    const shown = shownName(name, display);
    return shown === name ? name : `${shown} (${name})`;
};
