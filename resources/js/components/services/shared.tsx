import Icon, { BrandIcon } from '@/components/ui/Icon';
import Menu, { MenuItem } from '@/components/ui/Menu';
import type { EngineChoice } from '@/lib/engines';
import type { Volume } from '@/types';
import type { Display } from '@/types/look';

/** Asked wherever a service can be stopped. */
export const stopQuestion = (name: string) =>
    `Stop ${name}? Its containers are kept, and it answers nobody until you deploy it again.`;

/** Why a service without a Compose file isn't deployed: `deploys::BLANK` on the hub. */
export const BLANK = 'Add a Compose file or a repository first.';

export interface StackInfo {
    volumes: Volume[];
    warnings: string[];
    error: string | null;
    /** Compose services that aren't databases: where a connection URL can go. */
    apps: string[];
    /** How each Compose service is shown. */
    displays: Record<string, Display>;
}

export interface DraftAnswer {
    compose: string;
    env: string;
    service: string;
    url_variable: string | null;
    engine: string;
    /** Whether the environment got a new password. One that was set stays. */
    generated: boolean;
    /** Said when the version is not the newest release. */
    note: string | null;
    error: string | null;
}

export type Draft = DraftAnswer & { revision: number };

export function AddDatabaseMenu({
    engines,
    git,
    busy,
    apps,
    wireInto,
    onWireInto,
    onPick,
}: {
    engines: EngineChoice[];
    git: boolean;
    busy: string | null;
    apps: string[];
    wireInto: string;
    onWireInto: (app: string) => void;
    onPick: (engine: string) => void;
}) {
    if (git) {
        return (
            <span className="text-xs text-fg-subtle" title="The file comes from the repository">
                Add databases in the repository&apos;s Compose file
            </span>
        );
    }

    return (
        <div className="flex flex-wrap items-center gap-2">
            {apps.length > 1 && (
                <label className="flex items-center gap-2 text-xs text-fg-muted">
                    Connect to
                    <select
                        className="input w-auto py-1 text-xs"
                        value={wireInto}
                        onChange={(e) => onWireInto(e.target.value)}
                    >
                        {apps.map((app) => (
                            <option key={app} value={app}>
                                {app}
                            </option>
                        ))}
                    </select>
                </label>
            )}
            <Menu
                label="Add a database"
                trigger={
                    <span className="flex items-center gap-2 text-sm">
                        <Icon name="add" />
                        {busy ? 'Adding…' : 'Add database'}
                        <Icon name="chevron" size={14} />
                    </span>
                }
            >
                {(close) =>
                    engines
                        .filter(({ offered }) => offered)
                        .map((engine) => (
                            <MenuItem
                                key={engine.key}
                                onSelect={() => {
                                    close();
                                    onPick(engine.key);
                                }}
                            >
                                <BrandIcon name={engine.brand} fallback="databases" />
                                {engine.label}
                            </MenuItem>
                        ))
                }
            </Menu>
        </div>
    );
}
