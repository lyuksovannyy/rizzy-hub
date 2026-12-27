import type { Display } from '@/types/look';

/** What a container goes by: the name its Compose file gives it, else its raw one. */
export const shownName = (name: string, display?: Display | null) => display?.name || name;

/** `docker.io/library/alpine:3` says no more than `alpine:3`. */
export const shortImage = (image: string) => image.replace(/^docker\.io\/(library\/)?/, '').replace(/@sha256:.*$/, '');

/** What people look for in `0.0.0.0:8080->80/tcp`: the port on the machine, each once. */
export const portNumbers = (ports: string[]) => [
    ...new Set(ports.map((port) => port.replace(/^.*?:(\S+)->.*$/, '$1'))),
];

/**
 * A container in a sentence that has to say which one it means: two services may both have a "Web".
 * The twin of `called` in `src/support/displays.rs`.
 */
export const calledName = (name: string, display?: Display | null) => {
    const shown = shownName(name, display);
    return shown === name ? name : `${shown} (${name})`;
};
