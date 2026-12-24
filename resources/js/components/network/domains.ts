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

/** A link to the hosts list with one column filtered. A comma separates choices, so one in a name is escaped. */
export const hostsWhere = (column: 'proxy' | 'domain', value: string) =>
    `/hosts?hosts.f.${column}=${encodeURIComponent(value.replaceAll(',', '%2C'))}`;
