/** A database engine as the hub names it, in the prop `engines`. No page keeps a list of its own. */
export interface EngineChoice {
    key: string;
    label: string;
    /** Its logo, for `BrandIcon`. */
    brand: string;
    /** Whether it can be added to a Compose file. The others are only recognised. */
    offered: boolean;
}

/** An engine this hub doesn't know goes by its key. */
export const engineLabel = (engines: EngineChoice[], key: string) =>
    engines.find((engine) => engine.key === key)?.label ?? key;

export const engineOptions = (engines: EngineChoice[]) => engines.map(({ key, label }) => ({ value: key, label }));
