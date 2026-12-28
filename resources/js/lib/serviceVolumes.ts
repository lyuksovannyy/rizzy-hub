import type { ServiceContainer, Volume, VolumeKind } from '@/types';
import type { Display } from '@/types/look';

/** A volume once, whatever number of containers mount it. */
export interface ServiceVolume {
    /** The engine's name for it, or the path on the machine. */
    source: string;
    /** What the Compose file calls it. */
    name: string;
    /** `unnamed`: made by the engine for one container, and gone with it. */
    kind: VolumeKind | 'unnamed';
    /** Whether the saved Compose file has it. A container may still run from an older one. */
    declared: boolean;
    users: VolumeUser[];
}

export interface VolumeUser {
    /** The Compose service. */
    service: string;
    display: Display;
    target: string;
    /** The raw name of its container. */
    container: string;
    /** Whether its machine has that container. */
    found: boolean;
}

/** The volumes of the saved file, and those its containers hold besides, each with who uses it. */
export function volumesOf(
    appName: string,
    declared: Volume[],
    displays: Record<string, Display>,
    containers: ServiceContainer[],
): ServiceVolume[] {
    const volumes = new Map<string, ServiceVolume>();
    const nameOf = (source: string) => (source.startsWith(`${appName}_`) ? source.slice(appName.length + 1) : source);
    const add = (source: string, volume: Pick<ServiceVolume, 'kind' | 'declared'>, user: VolumeUser) => {
        const known = volumes.get(source) ?? { source, name: nameOf(source), ...volume, users: [] };
        const listed = known.users.some(({ service, target }) => service === user.service && target === user.target);
        volumes.set(source, listed ? known : { ...known, users: [...known.users, user] });
    };

    for (const { service, kind, source, target } of declared) {
        const promised = `${appName}-${service}`;
        const named = (wanted: string) => containers.find(({ name }) => name === wanted);
        // The hub lists a deploy's new container only when it alone serves, whatever is left of the old one.
        const live = named(`next.${promised}`) ?? named(promised);
        const container = live?.name ?? promised;
        const display = displays[service] ?? { name: null, icon: null };
        add(source, { kind, declared: true }, { service, display, target, container, found: live !== undefined });
    }
    for (const container of containers) {
        for (const { name, target, unnamed } of container.volumes) {
            const kind = unnamed ? 'unnamed' : name.startsWith(`${appName}_`) ? 'named' : 'external';
            const { display } = container;
            const service = container.service ?? container.name;
            add(name, { kind, declared: false }, { service, display, target, container: container.name, found: true });
        }
    }

    return [...volumes.values()];
}
