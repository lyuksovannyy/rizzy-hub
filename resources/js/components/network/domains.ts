/** The endings the hub answers for itself; every other name is on the internet. */
const localSuffixes = ['.lan', '.home', '.internal'];

/** What names outside every known zone are listed under. */
export const OTHER = 'Other';

/**
 * The domain a hostname is listed under: the longest DNS zone it belongs to, or its local ending.
 * Never guessed from its last labels, which would file example.co.uk under co.uk.
 */
export function domainOf(hostname: string, zones: readonly string[] = []): string {
    const name = hostname.toLowerCase();
    const suffix = localSuffixes.find((ending) => name.endsWith(ending));
    if (suffix) return suffix;

    const longest = zones
        .filter((zone) => name === zone || name.endsWith(`.${zone}`))
        .reduce((found, zone) => (zone.length > found.length ? zone : found), '');
    return longest || OTHER;
}

/**
 * A record's name without its zone, as people say it: `web`, or `@` for the zone itself. One that
 * holds the zone twice (`www.example.com.example.com`, a common slip) stays whole: the short form
 * would read as another name, to people and to the hub.
 */
export function relativeName(name: string, zone: string): string {
    if (name === zone) return '@';
    if (!name.endsWith(`.${zone}`)) return name;
    const short = name.slice(0, -(zone.length + 1));
    return fullName(short, zone) === name ? short : name;
}

/** The name a record gets in a zone, the way the hub completes what was typed. */
export function fullName(typed: string, zone: string): string {
    const name = typed.trim().replace(/\.+$/, '').toLowerCase();
    if (name === '' || name === '@' || name === zone) return zone;
    return name.endsWith(`.${zone}`) ? name : `${name}.${zone}`;
}

/** A link to the hosts list with one column filtered; a proxy goes by its server's UUID, a middleware by its value. A comma separates choices, so one in a name is escaped. */
export const hostsWhere = (column: 'proxy' | 'domain' | 'middlewares', value: string) =>
    `/hosts?hosts.f.${column}=${encodeURIComponent(value.replaceAll(',', '%2C'))}`;
