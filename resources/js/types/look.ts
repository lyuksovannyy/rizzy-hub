/** The hues a person can choose: `src/support/looks.rs`, `--hue-*` in app.css. */
export const entityColors = ['slate', 'lime', 'green', 'teal', 'blue', 'violet', 'pink'] as const;

export type EntityColor = (typeof entityColors)[number];

/** What a person chose for a project, a service or a server. */
export interface Look {
    icon: string | null;
    color: EntityColor | null;
}

/** What stands in place of a container's raw name. */
export interface Display {
    name: string | null;
    icon: string | null;
    /** The logo of what it runs, for an `icon` that can't be drawn. */
    logo?: `brand:${string}`;
}
